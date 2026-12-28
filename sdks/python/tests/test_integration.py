"""Exhaustive integration suite for the GENERATED Python SDK against a live
litegen-core binary, and what the hand-written `LiteGenClient` does beyond asking
a route: whom a request is for, sending it again, waiting for it.

Every generated endpoint function (`litegen._generated.api.<group>.<endpoint>`)
is called, and `test_every_generated_endpoint_answers_with_a_success` holds each to
a success, but for the few `ONLY_REFUSED` names with the reason. Nothing is recorded
by hand: every `sync_detailed` is wrapped to note the status it got (`ANSWERED`).

Auth modes (provided by conftest fixtures):
  - master_client  : platform-admin master key (public + platform-admin ops)
  - owner.session  : org-owner session cookie + CSRF (org/app/admin-of-own-org)
  - owner.bearer   : org API key (generate/read on images/videos/generations)
  - owner.http     : raw httpx escape hatch (used only for setup, never asserted)

DESTRUCTIVE endpoints always operate on throwaway resources created inside the
test, never on the shared `owner` fixture's primary org/app/key/session.

A few calls can only be refused here (`ONLY_REFUSED`, at the end, says why). They
are held to the status they are refused with.
"""
from __future__ import annotations

import base64
import functools
import hashlib
import importlib
import io
import json
import pkgutil
import struct
import uuid
import zlib
from pathlib import Path
from types import ModuleType
from urllib.parse import parse_qs, parse_qsl, urlsplit

import httpx
import pytest

import litegen._generated.api as api_pkg
from litegen import LiteGenAPIError, LiteGenClient, LiteGenValidationError
from litegen._generated.client import AuthenticatedClient, Client
from litegen._generated.models import (
    AcceptInvitationRequest,
    AddMemberRequest,
    CancelGenerationBody,
    CreateApiKeyRequest,
    CreateAppRequest,
    CreateOrgRequest,
    CreateProviderCredentialRequest,
    ImageGenerationRequest,
    ImageSegmentationRequest,
    InviteRequest,
    LoginRequest,
    Model3DFormat,
    Model3DGenerationRequest,
    OrgTransferOwnerRequest,
    PasswordResetConfirmBody,
    PasswordResetRequestBody,
    PatchAccountRequest,
    PatchUserRequest,
    PutAppStorageRequest,
    PutAppAccessRequest,
    AccessMode,
    Role,
    SetAppModelAccessRequest,
    SetOrgAllowedModelsRequest,
    SignedLinks,
    SignupRequest,
    TransferOwnerRequest,
    UpdateApiKeyRequest,
    UpdateAppRequest,
    UpdateMemberRequest,
    UpdateOrgRequest,
    VideoGenerationRequest,
)

# ---- API groups -------------------------------------------------------------
from litegen._generated.api.utilities import (
    convert_model3d,
    list_model3d_convert_formats,
)
from litegen._generated.types import File
from litegen._generated.api.account import (
    get_account,
    list_sessions,
    patch_account,
    revoke_session,
)
from litegen._generated.api.admin import (
    clear_cache,
    create_api_key,
    get_api_key_handler,
    get_audit_entry,
    get_webhook_delivery,
    list_api_keys,
    list_audit,
    list_webhook_deliveries,
    patch_api_key_handler,
    redeliver_webhook_delivery,
    revoke_api_key,
    rotate_api_key,
    test_webhook,
)
from litegen._generated.api.applications import (
    create_app,
    delete_app,
    delete_app_storage,
    get_app,
    get_app_access,
    get_app_allowed_models,
    get_app_storage,
    list_apps,
    patch_app,
    put_app_access,
    revoke_app_links,
    put_app_allowed_models,
    put_app_storage,
)
from litegen._generated.api.auth import (
    auth_config,
    csrf_token,
    github_start,
    google_start,
    login,
    logout,
    me,
    oauth_redirect,
    password_reset_confirm,
    password_reset_request,
    signup,
    who_am_i,
)
from litegen._generated.api.dashboard import (
    get_log_artifact,
    get_logs_filtered,
    get_stats,
)
from litegen._generated.api.generations import (
    cancel_generation,
    delete_generation,
    get_generation,
    get_generation_asset,
    get_signed_generation_asset,
    list_generation_assets,
    list_generations,
    revoke_generation_links,
)
from litegen._generated.api.uploads import create_upload, put_upload
from litegen._generated.api.images import estimate_image_cost, generate_image, get_image_status, segment_image
from litegen._generated.api.models import get_model_schema, list_models
from litegen._generated.api.models_3d import (
    estimate_3d_cost,
    generate_3d,
    get_3d_status,
)
from litegen._generated.api.organizations import (
    check_org_provider_credential,
    create_org,
    create_org_provider_credential,
    delete_org,
    delete_org_provider_credential,
    get_org,
    get_org_allowed_models,
    invite_member,
    list_invitations,
    list_members,
    list_org_provider_credentials,
    list_orgs,
    patch_member,
    patch_org,
    put_org_allowed_models,
    remove_member,
    revoke_invitation,
    transfer_org_owner as org_transfer_owner,
)
from litegen._generated.api.providers import list_providers
from litegen._generated.api.system import health_check, liveness, readiness
from litegen._generated.api.users import (
    accept_invitation,
    delete_user,
    get_invitation,
    invite_user,
    issue_password_reset,
    list_users,
    patch_user,
    transfer_owner as global_transfer_owner,
)
from litegen._generated.api.videos import (
    estimate_video_cost,
    generate_video,
    get_video_status,
)

from .conftest import FILE_KEY, MASTER_KEY, PASSWORD, an_address, new_owner, unique_email

# Models served by the mock provider (see repo models/mock.yaml).
IMG_MODEL = "mock/image-gen"
VIDEO_MODEL = "mock/video-gen"
MESH_MODEL = "mock/mesh-3d"

# The statuses each generated endpoint answered, by its name ("users.transfer_owner").
ANSWERED: dict[str, set[int]] = {}


def _generated_endpoints() -> dict[str, ModuleType]:
    """Every endpoint module of `litegen._generated.api`, by group and name."""
    return {
        f"{group.name}.{endpoint.name}": importlib.import_module(f"{api_pkg.__name__}.{group.name}.{endpoint.name}")
        for group in pkgutil.iter_modules(api_pkg.__path__)
        if group.ispkg
        for endpoint in pkgutil.iter_modules([str(Path(api_pkg.__path__[0]) / group.name)])
    }


def _recording(name: str, call):
    @functools.wraps(call)
    def recorded(*args, **kwargs):
        response = call(*args, **kwargs)
        ANSWERED.setdefault(name, set()).add(int(response.status_code))
        return response

    return recorded


for _name, _module in _generated_endpoints().items():
    _module.sync_detailed = _recording(_name, _module.sync_detailed)


def _ok(resp, *expected, msg=""):
    """Assert a generated Response status is one of `expected`, with content on failure."""
    assert resp.status_code in expected, (
        f"got {resp.status_code}, expected {expected} {msg}\n{resp.content!r}"
    )
    return resp


# =============================================================================
# system  (public — master_client)
# =============================================================================
def test_system(master_client):
    _ok(health_check.sync_detailed(client=master_client), 200)
    _ok(liveness.sync_detailed(client=master_client), 200)
    _ok(readiness.sync_detailed(client=master_client), 200)


# =============================================================================
# models / providers  (public — master_client)
# =============================================================================
def test_models_and_providers(master_client):
    lm = _ok(list_models.sync_detailed(client=master_client), 200)

    # Pull a real model id for the schema lookup; fall back to the mock model.
    model_id = IMG_MODEL
    try:
        if lm.parsed and lm.parsed.data:
            model_id = lm.parsed.data[0].id
    except Exception:
        pass
    _ok(get_model_schema.sync_detailed(client=master_client, id=model_id), 200)

    _ok(list_providers.sync_detailed(client=master_client), 200)


# =============================================================================
# auth  (public/unauth flows — driven directly against base_url)
# =============================================================================
def test_auth_public_config(base_url, owner):
    # auth_config is public.
    pub = Client(base_url=base_url, headers=an_address())
    _ok(auth_config.sync_detailed(client=pub), 200)

    # csrf_token requires an established session (401 when unauthenticated), so
    # drive it through the owner's session client.
    _ok(csrf_token.sync_detailed(client=owner.session), 200)

    # A key is told who it is.
    assert _ok(who_am_i.sync_detailed(client=owner.bearer), 200).parsed.name == "it-key"


def test_auth_signup_login_me_logout(base_url):
    """Full happy-path session lifecycle through the generated SDK + raw cookies."""
    hc = httpx.Client(base_url=base_url, headers=an_address(), follow_redirects=False, timeout=30)
    sess = Client(base_url=base_url).set_httpx_client(hc)
    email = unique_email("authflow")

    # signup creates the session cookie
    _ok(
        signup.sync_detailed(
            client=sess,
            body=SignupRequest(email=email, password=PASSWORD, org_name="AuthFlow Org"),
        ),
        200,
    )

    # need a CSRF token for the state-changing logout below
    cr = _ok(csrf_token.sync_detailed(client=sess), 200)
    hc.headers["x-csrf-token"] = cr.parsed.csrf_token

    _ok(me.sync_detailed(client=sess), 200)

    # log out, then a fresh login proves credentials round-trip. Logout returns
    # 204 No Content (it just clears the session cookie).
    _ok(logout.sync_detailed(client=sess), 200, 204)

    # login is the session-establishing endpoint and needs no CSRF token (there
    # is no session to protect yet); it sets a fresh cookie on success.
    hc.headers.pop("x-csrf-token", None)
    _ok(login.sync_detailed(client=sess, body=LoginRequest(email=email, password=PASSWORD)), 200)

    hc.close()


def test_auth_password_reset(base_url, owner):
    pub = Client(base_url=base_url, headers=an_address())
    # Request always returns 200 (does not leak whether the account exists).
    _ok(
        password_reset_request.sync_detailed(
            client=pub, body=PasswordResetRequestBody(email=owner.email)
        ),
        200,
    )

    # A bogus token must be rejected: 400 invalid / 404 unknown token (by design).
    r = password_reset_confirm.sync_detailed(
        client=pub,
        body=PasswordResetConfirmBody(token="bogus-token", new_password="whatever-new-pw"),
    )
    assert r.status_code in (400, 401, 404), f"bogus reset token: {r.status_code} {r.content!r}"


def test_auth_oauth_unconfigured(base_url):
    """With no GitHub or Google app set up, a sign-in with one goes back to the
    dashboard's page, which says why; so does one that comes back without the
    cookies its start had set."""
    browser = Client(base_url=base_url, headers=an_address())
    for start in (github_start, google_start):
        assert _ok(start.sync_detailed(client=browser), 302).headers["location"] == "/login?error=oauth_not_configured"
    returned = _ok(oauth_redirect.sync_detailed(client=browser, code="x", state="y"), 302)
    assert returned.headers["location"] == "/login?error=sign_in_expired"


def test_connecting_a_provider_takes_a_session_and_a_provider(owner):
    """A person connects GitHub or Google to their account. Here neither is set
    up, and an API key belongs to an organization, not to somebody's sign-in."""
    from litegen._generated.api.account import connect_provider, disconnect_provider

    for call, code in ((connect_provider, "oauth_not_configured"), (disconnect_provider, "not_connected")):
        refused = _ok(call.sync_detailed(client=owner.session, provider="github"), 404)
        assert json.loads(refused.content)["error"]["code"] == code
        refused = _ok(call.sync_detailed(client=owner.bearer, provider="github"), 403)
        assert json.loads(refused.content)["error"]["code"] == "session_required"


def test_somebody_with_an_account_joins_signed_in(owner, base_url):
    """An invitation is accepted with the account one is signed in to, without
    a password, and by nobody else's account."""
    from litegen._generated.api.account import accept_invitation_signed_in

    with new_owner(base_url) as guest:
        invited = _ok(
            invite_member.sync_detailed(
                client=owner.session, id=owner.org_id, body=AddMemberRequest(email=guest.email, role=Role.MEMBER)
            ),
            200,
        )
        refused = _ok(accept_invitation_signed_in.sync_detailed(client=owner.session, token=invited.parsed.token), 403)
        assert json.loads(refused.content)["error"]["code"] == "email_mismatch"
        joined = _ok(accept_invitation_signed_in.sync_detailed(client=guest.session, token=invited.parsed.token), 200).parsed
        assert (joined.id, joined.role) == (owner.org_id, "member")
    assert guest.email in [m.email for m in _members(owner, owner.org_id).values()]


# =============================================================================
# images / videos / generations  (owner.bearer = API key)
# =============================================================================
def _png(w: int, h: int) -> bytes:
    """A black RGB PNG, from the standard library."""
    def chunk(kind: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    rows = b"".join(b"\x00" + b"\x00\x00\x00" * w for _ in range(h))
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(rows))
        + chunk(b"IEND", b"")
    )


def test_images(owner):
    body = ImageGenerationRequest(model=IMG_MODEL, prompt="a red cube")
    made = _ok(generate_image.sync_detailed(client=owner.bearer, body=body), 200).parsed
    state = _ok(get_image_status.sync_detailed(made.id, client=owner.bearer), 200).parsed
    assert (state.id, state.status.value, state.progress) == (made.id, "completed", 100)

    _ok(estimate_image_cost.sync_detailed(client=owner.bearer, body=body), 200)

    # The mock's mask for a box is the box itself.
    seg = ImageSegmentationRequest.from_dict({
        "model": "mock/segment-image",
        "image": base64.b64encode(_png(4, 4)).decode(),
        "prompts": [{"type": "box", "x": 0, "y": 0, "w": 1, "h": 1}],
    })
    masks = _ok(segment_image.sync_detailed(client=owner.bearer, body=seg), 200).parsed.masks
    assert [(m.box.x, m.box.y, m.box.w, m.box.h) for m in masks] == [(0, 0, 1, 1)]


def test_videos(owner):
    body = VideoGenerationRequest(model=VIDEO_MODEL, prompt="a waving flag")

    _ok(estimate_video_cost.sync_detailed(client=owner.bearer, body=body), 200)

    gen = _ok(generate_video.sync_detailed(client=owner.bearer, body=body), 200)
    video_id = gen.parsed.id
    assert video_id

    _ok(get_video_status.sync_detailed(client=owner.bearer, id=video_id), 200)


def test_uploads(owner, base_url):
    """A file from this machine, through a link of its own, as an image to edit."""
    png = base64.b64decode(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="
    )
    link = _ok(create_upload.sync_detailed(client=owner.bearer), 201).parsed
    query = {k: v[0] for k, v in parse_qs(urlsplit(link.upload_url).query).items()}

    # The link is the permission: a client with no credentials sends the file.
    def put():
        return put_upload.sync_detailed(
            link.id, client=Client(base_url=base_url, headers=an_address()), body=File(payload=io.BytesIO(png)), **query
        )

    sent = _ok(put(), 201).parsed
    assert (sent.kind.value, sent.width, sent.height, sent.reference.value) == ("image", 1, 1, link.id)
    assert put().status_code == 409, "a link takes one file"

    # The facade's one call, and the reference used as it stands.
    facade = LiteGenClient(api_key=owner.api_key, base_url=base_url)
    photo = facade.uploads.send(png)
    made = facade.images.generate(
        model="mock/base64-refs-image", prompt="make it blue", reference_images=[{**photo["reference"], "role": "init"}]
    )
    assert made["data"]


def test_generations(owner, base_url):
    # Produce a generation so list/get have something to return.
    gen = _ok(
        generate_video.sync_detailed(
            client=owner.bearer,
            body=VideoGenerationRequest(model=VIDEO_MODEL, prompt="for listing"),
        ),
        200,
    )
    gen_id = gen.parsed.id

    _ok(list_generations.sync_detailed(client=owner.bearer, page=1, per_page=20), 200)

    _ok(get_generation.sync_detailed(client=owner.bearer, id=gen_id), 200)

    # The kept files of a finished image: listed with hashes, streamed back.
    img = _ok(
        generate_image.sync_detailed(
            client=owner.bearer,
            body=ImageGenerationRequest.from_dict({"model": IMG_MODEL, "prompt": "for keeping", "response_format": "b64_json"}),
        ),
        200,
    )
    listed = _ok(list_generation_assets.sync_detailed(client=owner.bearer, id=img.parsed.id), 200)
    assert listed.parsed.generation_id == img.parsed.id
    assert listed.parsed.data and listed.parsed.data[0].kind == "image"
    streamed = get_generation_asset.sync_detailed(client=owner.bearer, id=img.parsed.id, index=0)
    assert streamed.status_code == 200, f"get_generation_asset: {streamed.status_code} {streamed.content!r}"
    assert hashlib.sha256(streamed.content).hexdigest() == listed.parsed.data[0].sha256

    # A link litegen signed opens the file with no credentials.
    def access(**settings):
        _ok(put_app_access.sync_detailed(client=owner.session, app_id=owner.app_id, body=PutAppAccessRequest(**settings)), 200)

    access(mode=AccessMode.SIGNED, signed_links=SignedLinks.LITEGEN)
    link = urlsplit(_ok(list_generation_assets.sync_detailed(client=owner.bearer, id=img.parsed.id), 200).parsed.data[0].url)
    signed = {k: v if k == "signature" else int(v) for k, v in parse_qsl(link.query)}
    opened = _ok(
        get_signed_generation_asset.sync_detailed(id=img.parsed.id, index=0, client=Client(base_url=base_url), **signed), 200
    )
    assert hashlib.sha256(opened.content).hexdigest() == listed.parsed.data[0].sha256
    access()

    # Its links can be revoked; a link litegen didn't sign opens nothing.
    revoked = _ok(revoke_generation_links.sync_detailed(client=owner.bearer, id=img.parsed.id), 200)
    assert revoked.parsed.revoked_at
    forged = get_signed_generation_asset.sync_detailed(
        id=img.parsed.id, index=0, client=owner.bearer, expires=4_102_444_800, issued=0, signature="00" * 32
    )
    assert forged.status_code == 403, f"get_signed_generation_asset: {forged.status_code} {forged.content!r}"
    # Deleting it takes its files and request; the record stays.
    deleted = _ok(delete_generation.sync_detailed(client=owner.bearer, id=img.parsed.id), 200)
    assert deleted.parsed.files_deleted_at

    # A job that is still running is cancelled, and refunded.
    held = _ok(
        generate_video.sync_detailed(client=owner.bearer, body=VideoGenerationRequest(model="mock/held-video", prompt="to cancel")),
        200,
    )
    cancelled = _ok(
        cancel_generation.sync_detailed(client=owner.bearer, id=held.parsed.id, body=CancelGenerationBody(status="cancelled")), 200
    )
    assert (cancelled.parsed.status.value, cancelled.parsed.cost_usd) == ("cancelled", 0)


# =============================================================================
# models3d  (owner.bearer = API key)
# =============================================================================
def test_models3d(owner):
    body = Model3DGenerationRequest(model=MESH_MODEL, prompt="a small cube")

    _ok(estimate_3d_cost.sync_detailed(client=owner.bearer, body=body), 200)

    gen = _ok(generate_3d.sync_detailed(client=owner.bearer, body=body), 200)
    gen_id = gen.parsed.id
    assert gen_id

    _ok(get_3d_status.sync_detailed(client=owner.bearer, id=gen_id), 200)


def test_handwritten_client_models3d(base_url, owner):
    """The hand-written `LiteGenClient` facade, end to end on the mock mesh model.

    Authenticates with the owner's org API key, not the master key: in hosted
    mode the master key is a platform admin bound to no org, and
    GET /v1/models3d/{id} answers a caller without an org with 403 "no active
    organization", so a job submitted with it could never be polled.
    """
    with LiteGenClient(base_url=base_url, api_key=owner.api_key) as client:
        models = client.models.list(media_type="model3d")
        assert MESH_MODEL in {m["id"] for m in models}
        assert {m["media_type"] for m in models} == {"model3d"}, "filter leaked other media"

        est = client.models3d.estimate_cost(model=MESH_MODEL, prompt="a small cube")
        assert est["cost_source"] in ("dynamic", "estimated")
        assert est["total_cost_usd"] >= 0

        requested = ["glb", "obj"]
        job = client.models3d.generate(
            model=MESH_MODEL,
            prompt="a small cube",
            output_formats=requested,
            interval=0.25,
            timeout=120,
        )
        final = job.result()
        assert final["status"] == "completed", final
        assert final["id"] == job.id
        # The server's promise, and all this asserts: every requested container
        # is present as a mesh on a completed generation. Whether a format came
        # from the vendor or was derived server-side is not the SDK's business.
        meshes = {a["format"].lower() for a in final.get("assets", []) if a["kind"] == "mesh"}
        assert set(requested) <= meshes, final
        assert job.dropped_params == []

        # mock/mesh-3d has no `rig` param: strict mode rejects it on first use...
        strict = client.models3d.generate(model=MESH_MODEL, prompt="a small cube", rig=True)
        with pytest.raises(LiteGenValidationError):
            strict.submitted
        # ...and lax mode drops it and says so.
        lax = client.models3d.generate(
            model=MESH_MODEL, prompt="a small cube", strict=False, rig=True
        )
        assert lax.dropped_params == ["rig"]


def test_model3d_convert_utility(base_url, owner):
    """The standalone mesh converter (`/v1/utils/models3d/*`), end to end.

    The input is real: a GLB the mock mesh model just generated, downloaded from
    its absolute asset URL. Converted through the hand-written facade, then
    through the generated client, which this suite must also exercise.
    """
    with LiteGenClient(base_url=base_url, api_key=owner.api_key) as client:
        final = client.models3d.generate(
            model=MESH_MODEL, prompt="a cube to convert", interval=0.25, timeout=120
        ).result()
        assert final["status"] == "completed", final
        glb_url = next(
            a["url"] for a in final["assets"] if a["kind"] == "mesh" and a["format"] == "glb"
        )
        glb = httpx.get(glb_url).content
        assert glb[:4] == b"glTF"

        caps = client.models3d.convert_formats()
        assert {"glb", "stl"} <= set(caps["formats"]), caps
        assert caps["max_input_bytes"] >= len(glb)

        out = client.models3d.convert(glb, from_format="glb", to_format="stl")
        assert (out["format"], out["filename"], out["content_type"]) == ("stl", "model.stl", "model/stl")
        # Binary STL: 80-byte header, u32 triangle count, 50 bytes per triangle.
        triangles = int.from_bytes(out["content"][80:84], "little")
        assert triangles > 0 and len(out["content"]) == 84 + 50 * triangles
        assert isinstance(out["losses"], list)

        # A target the converter cannot write is refused before any work,
        # naming the side at fault. `blend` is outside the vocabulary entirely,
        # so this stays covered however many containers the converter learns
        # (the static type would rightly reject it, hence the ignore).
        with pytest.raises(LiteGenValidationError) as exc:
            client.models3d.convert(glb, from_format="glb", to_format="blend")  # type: ignore[arg-type]
        assert (exc.value.code, exc.value.param) == ("format_unsupported", "to")

    r = list_model3d_convert_formats.sync_detailed(client=owner.bearer)
    assert r.status_code == 200, r.content

    r = convert_model3d.sync_detailed(
        client=owner.bearer,
        body=File(payload=io.BytesIO(glb)),
        from_=Model3DFormat.GLB,
        to=Model3DFormat.OBJ,
    )
    assert r.status_code == 200, r.content


# =============================================================================
# dashboard  (owner.bearer)
# =============================================================================
def test_dashboard(owner):
    _ok(get_stats.sync_detailed(client=owner.bearer), 200)

    _ok(get_logs_filtered.sync_detailed(client=owner.bearer, page=1, per_page=10), 200)

    # What a request asked for and got, by its id.
    made = _ok(
        generate_image.sync_detailed(client=owner.bearer, body=ImageGenerationRequest(model=IMG_MODEL, prompt="for the log")), 200
    )
    kept = _ok(get_log_artifact.sync_detailed(client=owner.bearer, id=made.parsed.id), 200)
    assert (kept.parsed.request_id, kept.parsed.prompt) == (made.parsed.id, "for the log")
    _ok(get_log_artifact.sync_detailed(client=owner.bearer, id="does-not-exist"), 404)


def test_a_requests_log_row_is_read_by_its_id(owner):
    """A request's row by itself, as the list shows it; the facade's is the same."""
    from litegen._generated.api.dashboard import get_log

    made = _ok(
        generate_image.sync_detailed(client=owner.bearer, body=ImageGenerationRequest(model=IMG_MODEL, prompt="for its row")), 200
    )
    row = _ok(get_log.sync_detailed(client=owner.bearer, id=made.parsed.id), 200).parsed
    assert (row.id, row.model, row.status.value) == (made.parsed.id, IMG_MODEL, "completed")
    _ok(get_log.sync_detailed(client=owner.bearer, id="does-not-exist"), 404)


# =============================================================================
# account  (owner.session)
# =============================================================================
def test_account(owner):
    _ok(get_account.sync_detailed(client=owner.session), 200)

    _ok(list_sessions.sync_detailed(client=owner.session), 200)

    # patch_account requires an actual change (empty body -> 400 "no_changes"),
    # so perform a genuine password rotation: PASSWORD -> new, then back.
    new_pw = PASSWORD + "-rotated"
    _ok(
        patch_account.sync_detailed(
            client=owner.session,
            body=PatchAccountRequest(current_password=PASSWORD, new_password=new_pw),
        ),
        200,
    )
    # rotate back so the fixture's credentials remain consistent for the rest of run
    _ok(
        patch_account.sync_detailed(
            client=owner.session,
            body=PatchAccountRequest(current_password=new_pw, new_password=PASSWORD),
        ),
        200,
    )


def test_account_revoke_session_throwaway(base_url):
    """Revoke a session belonging to a THROWAWAY owner, never the shared fixture."""
    hc = httpx.Client(base_url=base_url, headers=an_address(), follow_redirects=False, timeout=30)
    sess = Client(base_url=base_url).set_httpx_client(hc)
    email = unique_email("revoke")
    _ok(signup.sync_detailed(client=sess, body=SignupRequest(email=email, password=PASSWORD, org_name="Revoke Org")), 200)
    cr = _ok(csrf_token.sync_detailed(client=sess), 200)
    hc.headers["x-csrf-token"] = cr.parsed.csrf_token

    sessions = _ok(list_sessions.sync_detailed(client=sess), 200)
    assert sessions.parsed, "expected at least one session"
    sid = sessions.parsed[0].id

    _ok(revoke_session.sync_detailed(client=sess, id=sid), 200, 204)
    hc.close()


# =============================================================================
# organizations  (owner.session)
# =============================================================================
def test_orgs_read_and_patch(owner):
    _ok(list_orgs.sync_detailed(client=owner.session), 200)

    _ok(get_org.sync_detailed(client=owner.session, id=owner.org_id), 200)

    _ok(patch_org.sync_detailed(client=owner.session, id=owner.org_id, body=UpdateOrgRequest(name="Renamed Org")), 200)


def test_org_create_and_delete_throwaway(owner):
    """create_org + delete_org on a throwaway org (never the shared fixture's org)."""
    created = _ok(create_org.sync_detailed(client=owner.session, body=CreateOrgRequest(name="Throwaway Org")), 200, 201)
    new_org_id = created.parsed.id

    # delete_organization cascades its child rows (default app, membership, keys,
    # generations, logs, creds, …) in one transaction, so this succeeds even for
    # an org with the auto-created default app + owner membership.
    r = delete_org.sync_detailed(client=owner.session, id=new_org_id)
    assert r.status_code in (200, 204), f"delete_org: {r.status_code} {r.content!r}"
    # Really gone: the owner's membership was cascade-deleted, so the org is no
    # longer accessible — require_member_perm returns 403 ("not a member"), or 404
    # if the row is gone before the membership check. Either confirms deletion.
    assert get_org.sync_detailed(client=owner.session, id=new_org_id).status_code in (403, 404)


def test_org_allowed_models(owner):
    _ok(
        put_org_allowed_models.sync_detailed(
            client=owner.session,
            id=owner.org_id,
            body=SetOrgAllowedModelsRequest(models=[IMG_MODEL, VIDEO_MODEL]),
        ),
        200,
    )

    _ok(get_org_allowed_models.sync_detailed(client=owner.session, id=owner.org_id), 200)


def test_org_provider_credentials(owner):
    """create → list → delete provider credential (secrets key is configured)."""
    _ok(
        create_org_provider_credential.sync_detailed(
            client=owner.session,
            org_id=owner.org_id,
            body=CreateProviderCredentialRequest(provider="mock", credentials={"api_key": "x"}),
        ),
        200,
        201,
    )

    _ok(list_org_provider_credentials.sync_detailed(client=owner.session, org_id=owner.org_id), 200)

    # The mock takes any key.
    said = _ok(check_org_provider_credential.sync_detailed(owner.org_id, "mock", client=owner.session), 200)
    assert said.parsed.vendor.verdict.value == "accepted"

    _ok(
        delete_org_provider_credential.sync_detailed(
            client=owner.session, org_id=owner.org_id, provider="mock"
        ),
        200,
        204,
    )


def _join(owner, base_url, org_id: str, role: Role = Role.MEMBER) -> tuple[str, str]:
    """Someone new in the org, through a real invitation: their user id and email."""
    email = unique_email("joins")
    invited = _ok(
        invite_member.sync_detailed(client=owner.session, id=org_id, body=AddMemberRequest(email=email, role=role)), 200
    )
    anyone = Client(base_url=base_url, headers=an_address())
    shown = _ok(get_invitation.sync_detailed(client=anyone, token=invited.parsed.token), 200)
    assert (shown.parsed.email, shown.parsed.role) == (email, role.value)
    _ok(
        accept_invitation.sync_detailed(
            client=anyone, token=invited.parsed.token, body=AcceptInvitationRequest(password=PASSWORD)
        ),
        200,
    )
    return next(user_id for user_id, member in _members(owner, org_id).items() if member.email == email), email


def _members(owner, org_id: str) -> dict:
    return {m.user_id: m for m in _ok(list_members.sync_detailed(client=owner.session, id=org_id), 200).parsed}


def test_org_members_invite_patch_remove(owner, base_url):
    """Somebody accepts an invitation, is made an Admin, and is removed."""
    user_id, _ = _join(owner, base_url, owner.org_id)
    assert _members(owner, owner.org_id)[user_id].role == "member"
    _ok(
        patch_member.sync_detailed(
            client=owner.session, id=owner.org_id, user_id=user_id, body=UpdateMemberRequest(role=Role.ADMIN)
        ),
        200,
    )
    assert _members(owner, owner.org_id)[user_id].role == "admin"
    _ok(remove_member.sync_detailed(client=owner.session, id=owner.org_id, user_id=user_id), 204)
    assert user_id not in _members(owner, owner.org_id)


def test_org_invitations_list_and_revoke(owner, base_url):
    """An invitation is listed, without its token, until it is revoked; revoking
    it again is a 404. The facade does the same with the master key; an org API
    key is refused, since these routes take a signed-in person or the master key."""
    invitee = unique_email("pending")
    inv = _ok(invite_member.sync_detailed(
        client=owner.session, id=owner.org_id, body=AddMemberRequest(email=invitee, role=Role.MEMBER),
    ), 200)
    assert inv.parsed.token and inv.parsed.org_id == owner.org_id
    listed = _ok(list_invitations.sync_detailed(owner.org_id, client=owner.session), 200)
    assert [i.email for i in listed.parsed] == [invitee]
    assert "token" not in listed.content.decode()
    _ok(revoke_invitation.sync_detailed(owner.org_id, inv.parsed.id, client=owner.session), 204)
    assert _ok(list_invitations.sync_detailed(owner.org_id, client=owner.session), 200).parsed == []
    _ok(revoke_invitation.sync_detailed(owner.org_id, inv.parsed.id, client=owner.session), 404)

    facade = LiteGenClient(api_key=MASTER_KEY, base_url=base_url)
    made = facade.orgs.members.invite(owner.org_id, email=unique_email("facade"), role="viewer")
    assert made["token"] and made["org_id"] == owner.org_id
    assert [i["id"] for i in facade.orgs.invitations.list(owner.org_id)] == [made["id"]]
    assert facade.orgs.invitations.revoke(owner.org_id, made["id"]) is None
    assert facade.orgs.invitations.list(owner.org_id) == []
    with pytest.raises(LiteGenAPIError) as exc:
        LiteGenClient(api_key=owner.api_key, base_url=base_url).orgs.invitations.list(owner.org_id)
    assert exc.value.status == 403


def test_org_transfer_owner_throwaway(owner, base_url):
    """A throwaway org gets a new Owner, one of its members, so the shared
    fixture's own org is untouched."""
    org_id = _ok(create_org.sync_detailed(client=owner.session, body=CreateOrgRequest(name="Xfer Org")), 200, 201).parsed.id
    user_id, _ = _join(owner, base_url, org_id, role=Role.ADMIN)
    _ok(
        org_transfer_owner.sync_detailed(
            client=owner.session, id=org_id, body=OrgTransferOwnerRequest(new_owner_user_id=user_id)
        ),
        204,
    )
    assert _members(owner, org_id)[user_id].role == "owner"


# =============================================================================
# applications  (owner.session)
# =============================================================================
def test_apps_read_and_patch(owner):
    _ok(list_apps.sync_detailed(client=owner.session, id=owner.org_id), 200)

    _ok(get_app.sync_detailed(client=owner.session, app_id=owner.app_id), 200)

    _ok(patch_app.sync_detailed(client=owner.session, app_id=owner.app_id, body=UpdateAppRequest(name="Renamed App")), 200)


def test_app_allowed_models(owner):
    _ok(
        put_app_allowed_models.sync_detailed(
            client=owner.session, app_id=owner.app_id,
            body=SetAppModelAccessRequest(mode="all"),
        ),
        200,
    )

    _ok(get_app_allowed_models.sync_detailed(client=owner.session, app_id=owner.app_id), 200)


def test_app_lifecycle_and_storage_throwaway(owner):
    """create_app + storage put/get/delete + delete_app on a throwaway app."""
    created = _ok(
        create_app.sync_detailed(client=owner.session, id=owner.org_id, body=CreateAppRequest(name="Throwaway App")),
        200, 201,
    )
    app_id = created.parsed.id

    _ok(
        put_app_storage.sync_detailed(
            client=owner.session, app_id=app_id,
            body=PutAppStorageRequest(
                bucket_name="it-bucket",
                backend="s3",
                region="us-east-1",
                endpoint_url="https://s3.example.com",
                access_key_id="AKIAIT",
                secret_access_key="secretit",
            ),
        ),
        200, 201,
    )

    _ok(get_app_storage.sync_detailed(client=owner.session, app_id=app_id), 200)

    _ok(delete_app_storage.sync_detailed(client=owner.session, app_id=app_id), 200, 204)

    # Who may open the app's stored files: its own mode overrides the gateway's.
    put = _ok(
        put_app_access.sync_detailed(
            client=owner.session, app_id=app_id,
            body=PutAppAccessRequest(mode=AccessMode.SIGNED, signed_url_ttl_seconds=900),
        ),
        200,
    )
    assert put.parsed.effective.mode == AccessMode.SIGNED
    assert put.parsed.effective.signed_url_ttl_seconds == 900
    got = _ok(get_app_access.sync_detailed(client=owner.session, app_id=app_id), 200)
    assert got.parsed.overrides.mode == AccessMode.SIGNED
    _ok(revoke_app_links.sync_detailed(client=owner.session, app_id=app_id), 200)

    _ok(delete_app.sync_detailed(client=owner.session, app_id=app_id), 200, 204)


# =============================================================================
# admin: API keys / cache / audit / webhooks  (owner.session)
# =============================================================================
def test_admin_api_keys_lifecycle(owner):
    _ok(list_api_keys.sync_detailed(client=owner.session), 200)

    created = _ok(
        create_api_key.sync_detailed(
            client=owner.session, body=CreateApiKeyRequest(name="it-throwaway-key", scopes="read")
        ),
        200, 201,
    )
    # Response carries both the secret and the key id.
    key_id = getattr(created.parsed, "id", None)
    assert key_id, f"no key id in create response: {created.parsed!r}"

    _ok(get_api_key_handler.sync_detailed(client=owner.session, id=key_id), 200)

    _ok(
        patch_api_key_handler.sync_detailed(
            client=owner.session, id=key_id, body=UpdateApiKeyRequest(name="it-renamed-key")
        ),
        200,
    )

    _ok(rotate_api_key.sync_detailed(client=owner.session, id=key_id), 200)

    _ok(revoke_api_key.sync_detailed(client=owner.session, id=key_id), 200, 204)


def test_admin_audit_cache(owner, master_client):
    # audit:read is an org-role permission -> use the owner session (master key
    # is a platform admin and is 403 here).
    entry = _ok(list_audit.sync_detailed(client=owner.session, page=1, per_page=20), 200).parsed.data[0]
    whole = _ok(get_audit_entry.sync_detailed(client=owner.session, id=entry.id), 200).parsed
    assert (whole.id, whole.action) == (entry.id, entry.action)

    # cache:clear is gated to the platform admin (master key); owner session 403s.
    _ok(clear_cache.sync_detailed(client=master_client), 200)


def test_admin_webhooks(owner, base_url):
    """Webhook test/deliveries/redeliver on a throwaway key configured with a webhook_url."""
    created = _ok(
        create_api_key.sync_detailed(
            client=owner.session,
            body=CreateApiKeyRequest(
                name="it-webhook-key", scopes="read", webhook_url="https://example.com/hook"
            ),
        ),
        200, 201,
    )
    key_id = created.parsed.id

    _ok(list_webhook_deliveries.sync_detailed(client=owner.session, id=key_id, page=1, per_page=10), 200)

    # The route answers 200 whatever the receiver does, and says how that went.
    sent = _ok(test_webhook.sync_detailed(client=owner.session, id=key_id), 200)
    assert sent.parsed.delivered or sent.parsed.status_code or sent.parsed.error

    # No delivery of this key has that id: a defined 404, which still drives the
    # generated call (a real ended delivery needs a job whose webhook finished).
    bogus = "whd-00000000-0000-4000-8000-000000000000"
    r = redeliver_webhook_delivery.sync_detailed(client=owner.session, id=key_id, delivery_id=bogus)
    assert r.status_code == 404, f"redeliver_webhook_delivery bogus: {r.status_code} {r.content!r}"
    r = get_webhook_delivery.sync_detailed(client=owner.session, id=key_id, attempt_id="wh-00000000-0000-4000-8000-000000000000")
    assert r.status_code == 404, f"get_webhook_delivery bogus: {r.status_code} {r.content!r}"

    # The facade, with the owner's admin-scope key.
    facade = LiteGenClient(api_key=owner.api_key, base_url=base_url)
    page = facade.keys.list_webhook_deliveries(str(key_id), per_page=10)
    assert page["per_page"] == 10 and isinstance(page["data"], list)
    with pytest.raises(LiteGenAPIError) as exc:
        facade.keys.redeliver_webhook_delivery(str(key_id), bogus)
    assert exc.value.status == 404
    plain = _ok(
        create_api_key.sync_detailed(client=owner.session, body=CreateApiKeyRequest(name="it-plain-key", scopes="read")),
        200, 201,
    ).parsed.id
    with pytest.raises(LiteGenAPIError) as exc:
        facade.keys.redeliver_webhook_delivery(str(plain), bogus)
    assert (exc.value.status, exc.value.code) == (400, "no_webhook_configured")

    # Cleanup the throwaway keys.
    revoke_api_key.sync_detailed(client=owner.session, id=plain)
    revoke_api_key.sync_detailed(client=owner.session, id=key_id)


def test_facade_key_patch_is_a_merge_patch(owner, base_url):
    """keys.patch sends None as null, which clears the field; what it leaves out stays."""
    made = owner.http.post("/v1/keys", json={
        "name": "it-merge", "scopes": "read", "rpm_limit": 60, "token_quota": 100.0,
        "webhook_url": "https://example.com/hook",
    })
    assert made.status_code in (200, 201), made.text
    kid = made.json()["id"]
    facade = LiteGenClient(api_key=owner.api_key, base_url=base_url)
    k = facade.keys.patch(kid, rpm_limit=None, webhook_url="")
    assert k.get("rpm_limit") is None and k.get("webhook_url") is None and k["token_quota"] == 100.0
    k = facade.keys.patch(kid, name="it-merged", expires_at=None)
    assert k["name"] == "it-merged" and k["token_quota"] == 100.0 and k.get("expires_at") is None
    k = facade.keys.patch(kid, token_quota=None)
    assert k.get("token_quota") is None and k["name"] == "it-merged"
    owner.http.delete(f"/v1/keys/{kid}")


# =============================================================================
# users  (platform admin — master_client)  +  invitations
# =============================================================================
def test_users_list_patch_delete_throwaway(master_client, owner, base_url):
    """The master key deactivates, reactivates and deletes somebody's account."""
    _ok(list_users.sync_detailed(client=master_client), 200)

    user_id, email = _join(owner, base_url, owner.org_id)
    assert email in [u.email for u in list_users.sync_detailed(client=master_client).parsed]
    off = _ok(patch_user.sync_detailed(client=master_client, id=user_id, body=PatchUserRequest(is_active=False)), 200)
    assert off.parsed.is_active is False
    on = _ok(patch_user.sync_detailed(client=master_client, id=user_id, body=PatchUserRequest(is_active=True)), 200)
    assert on.parsed.is_active is True
    _ok(delete_user.sync_detailed(client=master_client, id=user_id), 204)


def test_global_transfer_owner_is_refused_in_hosted_mode(master_client):
    """The deployment's transfer is for a single-tenant server; hosted, each org
    has its own Owner."""
    refused = _ok(
        global_transfer_owner.sync_detailed(
            client=master_client, body=TransferOwnerRequest(new_owner_id=str(uuid.uuid4()))
        ),
        400,
    )
    assert json.loads(refused.content)["error"]["code"] == "transfer_owner_per_org"


def test_password_reset_link(master_client, owner, base_url):
    """The master key issues a reset link for an account, shown once; its token
    sets the password, and the new one signs in. The facade does the same; an
    unknown account is a 404 and an org API key may not ask (403)."""
    user_id = _owner_user_id(owner)
    r = _ok(issue_password_reset.sync_detailed(user_id, client=master_client), 200)
    assert r.parsed.user_id == user_id and r.parsed.email == owner.email and r.parsed.token
    new_password = "reset-integration-pw-2"
    _ok(password_reset_confirm.sync_detailed(
        client=Client(base_url=base_url, headers=an_address()),
        body=PasswordResetConfirmBody(token=r.parsed.token, new_password=new_password),
    ), 200, 204)
    _ok(login.sync_detailed(client=Client(base_url=base_url, headers=an_address()), body=LoginRequest(email=owner.email, password=new_password)), 200)

    facade = LiteGenClient(api_key=MASTER_KEY, base_url=base_url)
    link = facade.users.password_reset_link(user_id)
    assert link["user_id"] == user_id and link["token"] and link["reset_url"] is None
    with pytest.raises(LiteGenAPIError) as exc:
        facade.users.password_reset_link("no-such-user")
    assert (exc.value.status, exc.value.code) == (404, "user_not_found")
    assert exc.value.body["error"]["code"] == "user_not_found"
    with pytest.raises(LiteGenAPIError) as exc:
        LiteGenClient(api_key=owner.api_key, base_url=base_url).users.password_reset_link(user_id)
    assert exc.value.status == 403


def test_invitations(owner, base_url):
    """An account invited through `POST /v1/users` accepts once, and signs in."""
    email = unique_email("invitee")
    invited = _ok(
        invite_user.sync_detailed(client=owner.session, body=InviteRequest(email=email, role=Role.MEMBER)), 200, 201
    )
    anyone = Client(base_url=base_url, headers=an_address())
    assert _ok(get_invitation.sync_detailed(client=anyone, token=invited.parsed.token), 200).parsed.email == email
    accept = functools.partial(
        accept_invitation.sync_detailed, client=anyone, token=invited.parsed.token, body=AcceptInvitationRequest(password=PASSWORD)
    )
    _ok(accept(), 200)
    _ok(accept(), 400)
    _ok(login.sync_detailed(client=Client(base_url=base_url, headers=an_address()), body=LoginRequest(email=email, password=PASSWORD)), 200)


# =============================================================================
# management: limits / budgets  (owner.bearer = admin-scope API key)
# =============================================================================
from litegen._generated.api import budgets as _budgets  # noqa: E402
from litegen._generated.api import end_users as _end_users  # noqa: E402
from litegen._generated.api import gateway as _gateway  # noqa: E402
from litegen._generated.api import spend as _spend  # noqa: E402
from litegen._generated.api.budgets import (  # noqa: E402
    block_key, delete_app_limits, delete_key_limits, delete_member_limits, delete_org_limits,
    get_app_limits, get_key_limits, get_member_limits, get_org_limits, list_limits, my_limits,
    put_app_limits, put_key_limits, put_member_limits, put_org_limits, reset_app_limits,
    reset_key_limits, reset_member_limits, reset_org_limits, unblock_key,
)
from litegen._generated.api.end_users import (  # noqa: E402
    block_end_user, create_end_user, delete_end_user, delete_end_user_limits, get_end_user,
    get_end_user_limits, list_end_users, put_end_user_limits, reset_end_user_limits,
    unblock_end_user, update_end_user,
)
from litegen._generated.api.gateway import (  # noqa: E402
    admin_check_provider, admin_create_model, admin_delete_model, admin_delete_provider, admin_delete_routes,
    admin_get_model, admin_get_provider, admin_get_routes, admin_get_settings,
    admin_import_provider_keys, admin_list_models,
    admin_list_providers, admin_patch_model, admin_patch_provider, admin_put_provider, admin_put_routes,
    admin_put_settings, admin_replace_model, admin_revoke_links, admin_test_alert,
    admin_delete_org_limits, admin_get_org_limits, admin_list_org_limits, admin_put_org_limits, admin_reset_org_limits,
    admin_resume_org, admin_suspend_org,
)
from litegen._generated.api.spend import spend_logs, spend_report  # noqa: E402
from litegen._generated.models import (  # noqa: E402
    CreateEndUserRequest, GatewaySettings, ImportProviderKeysRequest, LimitsInput, ModelSchema,
    PatchModelStateRequest,
    PatchProviderConfigRequest, PutProviderConfigRequest, RoutesDocument, SpendGroupBy, SuspendOrgRequest, UpdateEndUserRequest,
)


def _new_key(owner, scopes="generate,read") -> tuple[str, str]:
    r = owner.http.post("/v1/keys", json={"name": f"k-{uuid.uuid4().hex[:6]}", "scopes": scopes})
    assert r.status_code in (200, 201), r.text
    return r.json()["id"], r.json()["key"]


def _owner_user_id(owner) -> str:
    members = owner.http.get(f"/v1/orgs/{owner.org_id}/members").json()
    return next(m["user_id"] for m in members if m["email"] == owner.email)


def test_limits_keys_orgs_apps_members(owner):
    key_id, raw = _new_key(owner)
    budget = LimitsInput.from_dict({"max_budget_usd": 5.0, "budget_duration": "30d", "rpm_limit": 100})

    r = _ok(put_key_limits.sync_detailed(key_id, client=owner.bearer, body=budget), 200)
    assert r.parsed.max_budget_usd == 5.0 and r.parsed.budget_duration == "30d"
    _ok(get_key_limits.sync_detailed(key_id, client=owner.bearer), 200)
    _ok(reset_key_limits.sync_detailed(key_id, client=owner.bearer), 200)
    _ok(delete_key_limits.sync_detailed(key_id, client=owner.bearer), 200)

    r = _ok(block_key.sync_detailed(key_id, client=owner.bearer), 200)
    assert r.parsed.is_active is False
    assert httpx.post(f"{owner.http.base_url}/v1/images/cost", headers={"authorization": f"Bearer {raw}"},
                      json={"model": IMG_MODEL, "prompt": "x"}).status_code == 401
    r = _ok(unblock_key.sync_detailed(key_id, client=owner.bearer), 200)
    assert r.parsed.is_active is True

    _ok(put_org_limits.sync_detailed(owner.org_id, client=owner.bearer, body=budget), 200)
    _ok(get_org_limits.sync_detailed(owner.org_id, client=owner.bearer), 200)
    _ok(reset_org_limits.sync_detailed(owner.org_id, client=owner.bearer), 200)

    _ok(put_app_limits.sync_detailed(owner.app_id, client=owner.bearer, body=budget), 200)
    _ok(get_app_limits.sync_detailed(owner.app_id, client=owner.bearer), 200)
    _ok(reset_app_limits.sync_detailed(owner.app_id, client=owner.bearer), 200)

    uid = _owner_user_id(owner)
    _ok(put_member_limits.sync_detailed(owner.org_id, uid, client=owner.session, body=budget), 200)
    _ok(get_member_limits.sync_detailed(owner.org_id, uid, client=owner.session), 200)
    _ok(reset_member_limits.sync_detailed(owner.org_id, uid, client=owner.session), 200)

    r = _ok(list_limits.sync_detailed(client=owner.bearer), 200)
    assert {l.entity_type.value for l in r.parsed.data} == {"org", "app", "member"}
    r = _ok(list_limits.sync_detailed(client=owner.bearer, entity_type="app"), 200)
    assert len(r.parsed.data) == 1
    r = _ok(my_limits.sync_detailed(client=owner.bearer), 200)
    assert {l.entity_type.value for l in r.parsed.data} == {"org", "app", "member"}

    _ok(delete_member_limits.sync_detailed(owner.org_id, uid, client=owner.session), 200)
    _ok(delete_app_limits.sync_detailed(owner.app_id, client=owner.bearer), 200)
    _ok(delete_org_limits.sync_detailed(owner.org_id, client=owner.bearer), 200)
    _ok(get_org_limits.sync_detailed(owner.org_id, client=owner.bearer), 404)


def test_budget_is_enforced_through_the_facade(owner, base_url):
    _, raw = _new_key(owner)
    admin = LiteGenClient(api_key=owner.api_key, base_url=base_url)
    admin.limits.set_app(owner.app_id, {"max_budget_usd": 7.0})
    gen = LiteGenClient(api_key=raw, base_url=base_url)
    gen.images.generate(model="mock/expensive-image", prompt="one")
    from litegen import LiteGenAPIError
    with pytest.raises(LiteGenAPIError) as e:
        gen.images.generate(model="mock/expensive-image", prompt="two")
    assert e.value.status == 402
    assert admin.limits.get_app(owner.app_id)["spend_usd"] == 5.0
    assert [lim["entity_type"] for lim in gen.limits.me()] == ["app"]
    admin.limits.delete_app(owner.app_id)


def test_a_key_is_told_its_own_quota(owner, base_url):
    made = LiteGenClient(api_key=owner.api_key, base_url=base_url).keys.create("a quota alone", scopes=["generate"], token_quota=7.0, rpm_limit=30)
    key = LiteGenClient(api_key=made["key"], base_url=base_url)
    key.images.generate(model="mock/expensive-image", prompt="one")
    assert key.limits.me() == [], "it has no row"
    assert key.limits.mine().get("key") == {"token_quota": 7.0, "tokens_used": 5.0, "rpm_limit": 30}


def test_what_the_operator_lets_an_org_use(owner, master_client, base_url):
    org = owner.org_id
    r = _ok(admin_put_org_limits.sync_detailed(org, client=master_client, body=LimitsInput.from_dict({"max_budget_usd": 7.0})), 200)
    assert (r.parsed.entity_type.value, r.parsed.follows_default) == ("org_cap", False)
    _ok(admin_put_org_limits.sync_detailed(org, client=owner.bearer, body=LimitsInput.from_dict({"max_budget_usd": 700})), 403)
    LiteGenClient(api_key=owner.api_key, base_url=base_url).images.generate(model="mock/expensive-image", prompt="one")
    assert _ok(admin_get_org_limits.sync_detailed(org, client=master_client), 200).parsed.spend_usd == 5.0
    assert _ok(admin_reset_org_limits.sync_detailed(org, client=master_client), 200).parsed.spend_usd == 0
    r = _ok(admin_list_org_limits.sync_detailed(client=master_client, page=1, per_page=500), 200)
    assert next(o for o in r.parsed.data if o.org_id == org).limits.max_budget_usd == 7.0
    _ok(admin_delete_org_limits.sync_detailed(org, client=master_client), 200)
    _ok(admin_get_org_limits.sync_detailed(org, client=master_client), 404)

    # The facade covers the same routes, and the org's own people see the row.
    facade = LiteGenClient(api_key=MASTER_KEY, base_url=base_url)
    assert facade.admin.org_limits.set(org, {"rpm_limit": 600})["rpm_limit"] == 600
    assert facade.admin.org_limits.get(org)["entity_id"] == org
    assert any(o["org_id"] == org for o in facade.admin.org_limits.list_page(per_page=500)["data"])
    mine = LiteGenClient(api_key=owner.api_key, base_url=base_url).limits.me()
    assert [lim["rpm_limit"] for lim in mine if lim["entity_type"] == "org_cap"] == [600]
    facade.admin.org_limits.reset(org)
    facade.admin.org_limits.delete(org)


def test_an_org_is_suspended_and_goes_on(owner, master_client, base_url):
    ask = {"model": IMG_MODEL, "prompt": "a red cube"}
    why = SuspendOrgRequest(reason="an open invoice")
    r = _ok(admin_suspend_org.sync_detailed(owner.org_id, client=master_client, body=why), 200)
    assert r.parsed.status == "suspended"
    theirs = LiteGenClient(api_key=owner.api_key, base_url=base_url)
    with pytest.raises(LiteGenAPIError, match="an open invoice") as refused:
        theirs.images.generate(**ask)
    assert (refused.value.status, refused.value.code) == (403, "org_suspended")
    r = _ok(admin_resume_org.sync_detailed(owner.org_id, client=master_client), 200)
    assert r.parsed.status == "active"
    theirs.images.generate(**ask)

    facade = LiteGenClient(api_key=MASTER_KEY, base_url=base_url)
    assert facade.admin.orgs.suspend(owner.org_id)["status"] == "suspended"
    assert facade.admin.orgs.resume(owner.org_id)["status"] == "active"


# =============================================================================
# management: end users + spend
# =============================================================================
def test_end_users_and_spend(owner, base_url):
    eu = f"cust-{uuid.uuid4().hex[:6]}"
    r = _ok(create_end_user.sync_detailed(client=owner.bearer, body=CreateEndUserRequest.from_dict(
        {"id": eu, "alias": "Jane", "limits": {"max_budget_usd": 50}})), 201)
    assert r.parsed.alias == "Jane"
    _ok(get_end_user.sync_detailed(eu, client=owner.bearer), 200)
    r = _ok(update_end_user.sync_detailed(eu, client=owner.bearer, body=UpdateEndUserRequest.from_dict({"alias": "J"})), 200)
    assert r.parsed.alias == "J"
    r = _ok(list_end_users.sync_detailed(client=owner.bearer), 200)
    assert any(u.id == eu for u in r.parsed.data)
    _ok(block_end_user.sync_detailed(eu, client=owner.bearer), 200)
    blocked = httpx.post(f"{base_url}/v1/images/generations",
                         headers={"authorization": f"Bearer {owner.api_key}", "x-litegen-end-user": eu},
                         json={"model": IMG_MODEL, "prompt": "x"}, timeout=30)
    assert blocked.status_code == 403 and blocked.json()["error"]["code"] == "end_user_blocked"
    _ok(unblock_end_user.sync_detailed(eu, client=owner.bearer), 200)

    _ok(put_end_user_limits.sync_detailed(eu, client=owner.bearer, body=LimitsInput.from_dict({"max_budget_usd": 20})), 200)
    _ok(get_end_user_limits.sync_detailed(eu, client=owner.bearer), 200)
    _ok(reset_end_user_limits.sync_detailed(eu, client=owner.bearer), 200)

    # Attributed spend through the facade's raw request path.
    client = LiteGenClient(api_key=owner.api_key, base_url=base_url,
                           default_headers={"x-litegen-end-user": eu, "x-litegen-tags": "it,beta"})
    client.images.generate(model=IMG_MODEL, prompt="tracked")
    import time
    for _ in range(100):
        r = _ok(spend_logs.sync_detailed(client=owner.bearer, end_user=eu), 200)
        if r.parsed.total >= 1:
            break
        time.sleep(0.05)
    assert r.parsed.total == 1 and r.parsed.data[0].tags == ["beta", "it"]
    r = _ok(spend_report.sync_detailed(client=owner.bearer, group_by=SpendGroupBy.TAG, end_user=eu), 200)
    assert {row.group for row in r.parsed.data} == {"beta", "it"}
    facade = LiteGenClient(api_key=owner.api_key, base_url=base_url)
    assert facade.spend.report(group_by="end_user", end_user=eu)["total_requests"] == 1
    assert facade.spend.logs(end_user=eu, per_page=5)["total"] == 1

    _ok(delete_end_user_limits.sync_detailed(eu, client=owner.bearer), 200)
    _ok(delete_end_user.sync_detailed(eu, client=owner.bearer), 200)


# =============================================================================
# management: gateway admin  (master_client = platform admin)
# =============================================================================
def test_gateway_admin(master_client, owner, base_url):
    mid = f"mock/it-{uuid.uuid4().hex[:6]}"
    schema = {
        "id": mid, "provider": "mock", "media_type": "image", "display_name": "IT Runtime",
        "description": "made by the integration suite", "pricing": {"base_cost_usd": 0.0},
        "capabilities": {"text_to_image": True}, "prompt": {"required": True, "max_length": 500},
    }
    r = _ok(admin_create_model.sync_detailed(client=master_client, body=ModelSchema.from_dict(schema)), 201)
    assert r.parsed.source.value == "runtime"
    # A non-admin key is refused.
    _ok(admin_list_models.sync_detailed(client=owner.bearer), 403)
    r = _ok(admin_list_models.sync_detailed(client=master_client), 200)
    assert any(m.id == mid for m in r.parsed.data)
    _ok(admin_get_model.sync_detailed(mid, client=master_client), 200)
    schema["display_name"] = "IT Renamed"
    r = _ok(admin_replace_model.sync_detailed(mid, client=master_client, body=ModelSchema.from_dict(schema)), 200)
    LiteGenClient(api_key=owner.api_key, base_url=base_url).images.generate(model=mid, prompt="runtime model")
    r = _ok(admin_patch_model.sync_detailed(mid, client=master_client, body=PatchModelStateRequest(disabled=True)), 200)
    assert r.parsed.disabled is True
    _ok(admin_delete_model.sync_detailed(mid, client=master_client), 200)

    r = _ok(admin_list_providers.sync_detailed(client=master_client), 200)
    assert any(p.name == "mock" and p.active for p in r.parsed.data)
    secret = "sk-it-provider-secret-4321"
    r = _ok(admin_put_provider.sync_detailed("openai", client=master_client, body=PutProviderConfigRequest.from_dict(
        {"api_key": secret, "api_base": "https://example.invalid/v1"})), 200)
    assert r.parsed.key_hint == "…4321" and secret not in r.content.decode()
    # openai can't be reached at that api_base, so /health answers 503 with its
    # "degraded" report; the facade returns that report as it returns a 200's.
    r = _ok(health_check.sync_detailed(client=master_client), 503)
    assert r.parsed.status == "degraded"
    report = LiteGenClient(api_key=MASTER_KEY, base_url=base_url).health.check()
    assert report["status"] == "degraded"
    assert any(p["provider"] == "openai" and not p["healthy"] for p in report["providers"])
    # PATCH sets what it is sent and keeps the rest (the key stays); null clears.
    r = _ok(admin_patch_provider.sync_detailed("openai", client=master_client, body=PatchProviderConfigRequest(
        region="eu-west")), 200)
    assert r.parsed.region == "eu-west" and r.parsed.key_hint == "…4321"
    r = _ok(admin_patch_provider.sync_detailed("openai", client=master_client, body=PatchProviderConfigRequest(
        region=None)), 200)
    cleared = json.loads(r.content)  # an unset region may be left out, so read the wire answer
    assert cleared.get("region") is None and cleared["key_hint"] == "…4321"
    _ok(admin_get_provider.sync_detailed("openai", client=master_client), 200)
    # Nobody answers at that address, which says nothing about the key.
    r = _ok(admin_check_provider.sync_detailed("openai", client=master_client), 200)
    assert r.parsed.vendor.verdict.value == "unknown"
    checked = LiteGenClient(api_key=MASTER_KEY, base_url=base_url).admin.providers.check("openai")
    assert checked["vendor"]["verdict"] == "unknown"
    r = _ok(admin_delete_provider.sync_detailed("openai", client=master_client), 200)
    assert r.parsed.source == "none"

    # A key copied from the file the server is allowed to read: a dry run says
    # what it would do and stores nothing, and no answer ever holds the key.
    imports = LiteGenClient(api_key=MASTER_KEY, base_url=base_url).admin.providers
    planned = imports.import_keys(dry_run=True, check=False)
    assert planned["dry_run"] is True and planned["other_variables"] == 1
    assert [(p["provider"], p["status"]) for p in planned["data"]] == [("meshy", "imported")]
    r = _ok(admin_get_provider.sync_detailed("meshy", client=master_client), 200)
    assert r.parsed.source == "none"
    r = _ok(admin_import_provider_keys.sync_detailed(client=master_client, body=ImportProviderKeysRequest(check=False)), 200)
    assert FILE_KEY not in r.content.decode()
    meshy = r.parsed.data[0]
    assert (meshy.provider, meshy.variables, meshy.key_hint) == ("meshy", ["MESHY_API_KEY"], "…9876")
    stored = _ok(admin_get_provider.sync_detailed("meshy", client=master_client), 200)
    assert stored.parsed.source == "runtime" and stored.parsed.key_hint == "…9876"
    assert imports.import_keys(file="keys.env", providers=["meshy"], check=False)["data"][0]["status"] == "unchanged"
    _ok(admin_delete_provider.sync_detailed("meshy", client=master_client), 200)

    r = _ok(admin_put_routes.sync_detailed(client=master_client, body=RoutesDocument.from_dict(
        {"routes": [{"model": "mock/*", "deployments": [{"provider": "mock"}]}]})), 200)
    assert r.parsed.source == "runtime"
    _ok(admin_get_routes.sync_detailed(client=master_client), 200)
    r = _ok(admin_delete_routes.sync_detailed(client=master_client), 200)
    assert r.parsed.source == "config"

    r = _ok(admin_put_settings.sync_detailed(client=master_client, body=GatewaySettings.from_dict({"cost_markup_percent": 5.0})), 200)
    assert r.parsed.effective_cost_markup_percent == 5.0
    _ok(admin_get_settings.sync_detailed(client=master_client), 200)
    # Nobody has that address, and the answer says so.
    nowhere = GatewaySettings.from_dict({"alert_webhook_url": "https://example.invalid/alerts"})
    _ok(admin_put_settings.sync_detailed(client=master_client, body=nowhere), 200)
    assert _ok(admin_test_alert.sync_detailed(client=master_client), 200).parsed.delivered is False
    assert LiteGenClient(api_key=MASTER_KEY, base_url=base_url).admin.test_alert()["delivered"] is False
    _ok(admin_revoke_links.sync_detailed(client=master_client), 200)
    _ok(admin_put_settings.sync_detailed(client=master_client, body=GatewaySettings.from_dict({})), 200)

    # The facade covers the same surface.
    facade = LiteGenClient(api_key=MASTER_KEY, base_url=base_url)
    assert any(m["id"] == IMG_MODEL for m in facade.admin.models.list())
    assert facade.admin.routes.get()["source"] == "config"
    assert facade.admin.settings.get()["settings"]["cost_markup_percent"] is None
    assert any(p["name"] == "mock" for p in facade.admin.providers.list())
    assert facade.admin.providers.patch("openai", region="eu-west", model_mapping={"a": "b"})["region"] == "eu-west"
    kept = facade.admin.providers.patch("openai", region=None)
    assert kept.get("region") is None and kept["model_mapping"] == {"a": "b"}
    facade.admin.providers.reset("openai")


# =============================================================================
# oauth: the MCP consent page's API  (owner.session)
# =============================================================================

from litegen._generated.api.o_auth import (  # noqa: E402
    approve_request,
    deny_request,
    get_request,
    list_grants,
    revoke_grant,
)
from litegen._generated.models import ApproveOAuthRequest  # noqa: E402

OAUTH_VERIFIER = "an-integration-test-pkce-code-verifier-0123456789"
OAUTH_REDIRECT = "http://127.0.0.1:5555/callback"


def _oauth_request(base_url: str) -> tuple[str, str]:
    """Register an MCP client and start its sign-in; returns the pending request id and the client id."""
    with httpx.Client(base_url=base_url, headers=an_address(), follow_redirects=False, timeout=30) as hc:
        reg = hc.post("/oauth/register", json={"redirect_uris": ["http://127.0.0.1/callback"], "client_name": "IT client"})
        assert reg.status_code == 201, reg.text
        client_id = reg.json()["client_id"]
        challenge = base64.urlsafe_b64encode(hashlib.sha256(OAUTH_VERIFIER.encode()).digest()).rstrip(b"=").decode()
        r = hc.get(
            "/oauth/authorize",
            params={
                "response_type": "code",
                "client_id": client_id,
                "redirect_uri": OAUTH_REDIRECT,
                "code_challenge": challenge,
                "code_challenge_method": "S256",
                "state": "it",
                "scope": "ai:read",
            },
        )
    assert r.status_code == 302, r.text
    return parse_qs(urlsplit(r.headers["location"]).query)["request"][0], client_id


def test_oauth_consent(base_url, owner):
    request_id, client_id = _oauth_request(base_url)
    view = _ok(get_request.sync_detailed(id=request_id, client=owner.session), 200)
    assert view.parsed.surface == "ai"
    assert view.parsed.requested_scopes == ["ai:read"]

    approved = _ok(
        approve_request.sync_detailed(
            id=request_id, client=owner.session, body=ApproveOAuthRequest(org_id=owner.org_id, scopes=["ai:read"])
        ),
        200,
    )
    code = parse_qs(urlsplit(approved.parsed.redirect_to).query)["code"][0]

    # The code becomes a grant: a connected app, listed and revoked.
    tokens = httpx.post(
        f"{base_url}/oauth/token",
        data={"grant_type": "authorization_code", "code": code, "redirect_uri": OAUTH_REDIRECT, "client_id": client_id, "code_verifier": OAUTH_VERIFIER},
    )
    assert tokens.status_code == 200, tokens.text
    listed = _ok(list_grants.sync_detailed(client=owner.session), 200)
    assert [g.client_id for g in listed.parsed] == [client_id]
    revoked = _ok(revoke_grant.sync_detailed(id=listed.parsed[0].id, client=owner.session), 200)
    assert revoked.parsed.revoked is True
    assert _ok(list_grants.sync_detailed(client=owner.session), 200).parsed == []

    denied = _ok(deny_request.sync_detailed(id=_oauth_request(base_url)[0], client=owner.session), 200)
    assert parse_qs(urlsplit(denied.parsed.redirect_to).query)["error"] == ["access_denied"]


# =============================================================================
# The hand-written client: whom a request is for, sending again, waiting
# =============================================================================
def _client(owner, base_url: str, **options) -> LiteGenClient:
    return LiteGenClient(api_key=owner.api_key, base_url=f"{base_url}/v1", **options)


def test_a_request_counts_for_the_customer_it_names(owner, base_url):
    dear = {"model": "mock/expensive-image", "prompt": "a birthday card"}  # $5
    with _client(owner, base_url) as client:
        client.end_users.create("李雷", limits={"max_budget_usd": 6})
        image = client.images.generate(**dear, end_user="李雷", tags=["été", "cards"])
        with pytest.raises(LiteGenAPIError) as refused:
            client.images.generate(**dear, end_user="李雷")
        assert (refused.value.status, refused.value.code) == (402, "budget_exceeded")
        client.images.generate(**dear)  # for nobody in particular
        assert [row["id"] for row in client.generations.iterate(end_user="李雷")] == [image["id"]]
        assert [row["id"] for row in client.logs.iterate(tag="été")] == [image["id"]]
        spent = {row["group"]: row["cost_usd"] for row in client.spend.report(group_by="end_user")["data"]}
        assert spent["李雷"] == 5.0


def test_a_request_is_sent_again_and_made_once(owner, base_url):
    # The mock's vendor is busy the first time: for longer than the server waits by itself, and for less.
    model, answered = "mock/rate-limited-image", []
    with _client(owner, base_url, max_retries=3, on_response=lambda r: answered.append(r.status_code)) as client:
        image = client.images.generate(model=model, prompt=f"{uuid.uuid4()} wait=60000")
        assert answered == [429, 200]
        assert [row["id"] for row in client.generations.iterate(model=model, status="completed")] == [image["id"]]
        # Given up on in the middle, the second try gets what the first one made.
        late = client.images.generate(model=model, prompt=f"{uuid.uuid4()} wait=1500", request_timeout=0.6)
        assert [row["id"] for row in client.generations.iterate(model=model, status="completed")] == [late["id"], image["id"]]


def test_an_image_nobody_waited_for_is_there_in_the_end(owner, base_url):
    with _client(owner, base_url) as client:
        answer = client.images.submit(model="mock/visual-image-gen", prompt="a lighthouse job_ms=300")
        assert "data" not in answer
        image = client.images.wait_for_completion(answer["id"], interval=0.5)
        assert (image["id"], image["status"], image["progress"]) == (answer["id"], "completed", 100)
        whole = client.generations.download_asset(image["id"], 0)
        assert whole.startswith(b"\x89PNG") and 0 < len(client.generations.download_thumbnail(image["id"], 0)) < len(whole)


def test_a_failure_names_its_request_and_its_row(owner, base_url):
    with _client(owner, base_url) as client, pytest.raises(LiteGenAPIError) as failed:
        client.images.generate(
            model="mock/rate-limited-image", prompt=f"{uuid.uuid4()} wait=60000", extra_headers={"X-Request-Id": "mine-1"}
        )
    assert (failed.value.status, failed.value.retryable, failed.value.request_id) == (429, True, "mine-1")
    with _client(owner, base_url) as client:
        assert client.logs.get(failed.value.generation_id)["status"] == "failed"


def test_a_key_is_told_who_it_is(owner, base_url):
    with _client(owner, base_url) as client:
        me = client.keys.current()
    assert (me["name"], me["org"]["id"], me["app"]["id"], me["operator"]) == ("it-key", owner.org_id, owner.app_id, False)
    with LiteGenClient(api_key=MASTER_KEY, base_url=base_url) as operator:
        assert operator.keys.current()["operator"] is True


def test_a_model_is_found_by_what_it_can_do(owner, base_url):
    with _client(owner, base_url) as client:
        clear = client.models.list(provider="mock", supports="transparent_background")
        assert clear and all(m["capabilities"]["supports_transparent_background"] for m in clear)
        both = client.models.list(provider="mock", supports=["transparent_background", "text_to_image"])
        assert {m["id"] for m in both} <= {m["id"] for m in clear}
        riggers = client.models.list(provider="mock", task="rig")
        assert riggers and all(client.models.get(m["id"])["task"] == "rig" for m in riggers)


def test_a_key_is_made_with_its_budget(owner, base_url):
    with _client(owner, base_url) as client:
        made = client.keys.create("shop", scopes=["generate", "read"], limits={"max_budget_usd": 3, "budget_duration": "1mo"})
        assert client.limits.get_key(made["id"])["max_budget_usd"] == 3
        assert [key["id"] for key in client.keys.list(q="shop", status="active")] == [made["id"]]
    with LiteGenClient(api_key=made["key"], base_url=base_url) as shop:
        assert sorted(shop.keys.current()["scopes"]) == ["generate", "read"]
        with pytest.raises(LiteGenAPIError) as refused:
            shop.images.generate(model="mock/expensive-image", prompt="too dear")
    assert (refused.value.status, refused.value.code) == (402, "budget_exceeded")


def test_an_account_moves_to_another_address(owner, base_url):
    cookies = "; ".join(f"{cookie.name}={cookie.value}" for cookie in owner.http.cookies.jar)
    session = {"Cookie": cookies, "X-CSRF-Token": owner.http.headers["x-csrf-token"]}
    moved = unique_email("moved")
    with LiteGenClient(base_url=base_url, default_headers=session) as client:
        assert client.account.patch(current_password=PASSWORD, email=moved)["email"] == moved
        assert client.account.get()["email"] == moved


# =============================================================================
# COVERAGE GUARANTEE
# =============================================================================
# What can't succeed against this server, and why. The tests that call them pin the
# status they are refused with.
ONLY_REFUSED = {
    "account.connect_provider": "no GitHub or Google app is set up",
    "account.disconnect_provider": "so nobody is connected to one",
    "users.transfer_owner": "single-tenant only; hosted, organizations.transfer_org_owner is the call",
    "admin.get_webhook_delivery": "an attempt is recorded once a job's webhook was sent to a public receiver",
    "admin.redeliver_webhook_delivery": "takes a delivery that ended, so a public receiver",
}


def test_every_generated_endpoint_answers_with_a_success(base_url):
    """Each generated endpoint was called and answered with a 2xx or 3xx, but for
    `ONLY_REFUSED`, which must be called too, and refused: one that succeeds now
    comes off that list.

    Takes `base_url` only so it skips with the rest of the suite when the binary
    isn't built. It must run last, after every test that fills `ANSWERED`: pytest
    keeps the order of the file.
    """
    endpoints = set(_generated_endpoints())
    succeeded = {name for name, statuses in ANSWERED.items() if any(status < 400 for status in statuses)}
    assert sorted(endpoints - succeeded - set(ONLY_REFUSED)) == [], "never called, or only ever refused"
    assert sorted(set(ONLY_REFUSED) - (set(ANSWERED) - succeeded)) == [], "not called, or not refused any more"
    assert len(endpoints) >= 150, "the generated package was read"

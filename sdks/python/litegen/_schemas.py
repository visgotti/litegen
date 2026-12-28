"""Everything the API's document describes, as static types.

Generated from ``sdks/openapi.json`` by ``sdks/scripts/python-types.py``: run
the script, don't edit this file. Import the names from ``litegen.types``."""
from typing import Any

from typing_extensions import Literal, NotRequired, Required, TypedDict, final

__all__ = [
    "AcceptInvitationRequest",
    "AcceptedInvitation",
    "AccessMode",
    "AccessSettings",
    "AccountUser",
    "AddMemberRequest",
    "AdminModelListResponse",
    "AdminModelView",
    "AnimationPresetSpec",
    "AnimationRequest",
    "ApiKeyCreatedResponse",
    "ApiKeyDetail",
    "ApiKeyInfo",
    "ApiKeyListResponse",
    "ApiKeyOwner",
    "AppAccessOverrides",
    "AppAccessSettings",
    "AppModelAccess",
    "AppStorageInfo",
    "Application",
    "ApproveOAuthRequest",
    "AuditLogEntry",
    "AuditLogPage",
    "AuthConfigResponse",
    "AuthResponse",
    "BaseGenerationRequest",
    "CacheClearedResponse",
    "CacheStatus",
    "CancelGenerationBody",
    "CancelledGeneration",
    "CapabilityMediaType",
    "CapabilityModelPricing",
    "ConnectedApp",
    "ConnectionStart",
    "CostEstimate",
    "CostSource",
    "CreateApiKeyRequest",
    "CreateAppRequest",
    "CreateEndUserRequest",
    "CreateOrgRequest",
    "CreateProviderCredentialRequest",
    "CredentialFieldSpec",
    "CsrfResponse",
    "DeletedResponse",
    "DeploymentMode",
    "EffectiveBreaker",
    "EffectiveBudget",
    "EffectiveCache",
    "EffectiveRetries",
    "EndUser",
    "EndUserListResponse",
    "EndUserView",
    "EntityLimits",
    "EntityType",
    "ErrorDetail",
    "ErrorResponse",
    "Expand",
    "ExtendOutput",
    "FramesSetShape",
    "GatewaySettingLimits",
    "GatewaySettings",
    "GatewaySettingsView",
    "Generation",
    "GenerationAsset",
    "GenerationAssetList",
    "GenerationPage",
    "GenerationStatus",
    "HealthResponse",
    "ImageBackground",
    "ImageEditForm",
    "ImageGenerateParams",
    "ImageGenerationAccepted",
    "ImageGenerationResponse",
    "ImageGenerationState",
    "ImageOutputFormat",
    "ImageResponseFormat",
    "ImageResult",
    "ImageSegmentParams",
    "ImageSegmentationResponse",
    "ImageView",
    "ImportProviderKeysRequest",
    "ImportProviderKeysResponse",
    "ImportedProviderKey",
    "InPlaceMode",
    "InvitationView",
    "InviteRequest",
    "InviteResponse",
    "KeyActiveResponse",
    "KeyAllowance",
    "KeyHealth",
    "KeyIdentity",
    "KeyLeftAlone",
    "KeyStatus",
    "KeyTrouble",
    "KeyVerdict",
    "KeyframeTiming",
    "KeysOf",
    "LatencyPercentiles",
    "LayoutBox",
    "LayoutItem",
    "LayoutKind",
    "LimitsInput",
    "LimitsListResponse",
    "LinksRevoked",
    "ListedApplication",
    "LivenessResponse",
    "LoginRequest",
    "MaskConvention",
    "McpEndpoints",
    "MeOrg",
    "MeResponse",
    "MeUser",
    "MediaType",
    "MemberChanged",
    "MemberView",
    "Model3dAnimationPreset",
    "Model3dAsset",
    "Model3dAssetKind",
    "Model3dConvertFormats",
    "Model3dDaeMorphs",
    "Model3dFbxColorSpace",
    "Model3dFbxEncoding",
    "Model3dFormat",
    "Model3dFormatSource",
    "Model3dGenerateParams",
    "Model3dGenerationResponse",
    "Model3dJointNaming",
    "Model3dKtx2Textures",
    "Model3dLightUnits",
    "Model3dSkeleton",
    "Model3dSymmetry",
    "Model3dTopology",
    "Model3dUsdClips",
    "Model3dUsdzRoot",
    "ModelCapabilities",
    "ModelCapabilityFlags",
    "ModelInfo",
    "ModelListResponse",
    "ModelPricing",
    "ModelSchema",
    "ModelSource",
    "ModelStatus",
    "ModelTask",
    "ModelUsageStat",
    "NativeOrientation",
    "OAuthAppChoice",
    "OAuthClientView",
    "OAuthOrgChoice",
    "OAuthRedirect",
    "OAuthRequestView",
    "OpenCircuit",
    "OrgAllowedModels",
    "OrgCapListResponse",
    "OrgCapView",
    "OrgSummary",
    "OrgTransferOwnerRequest",
    "OrgView",
    "OwnerScope",
    "ParamSpec",
    "ParamSpecAnimationList",
    "ParamSpecAnimationListTagged",
    "ParamSpecAspectRatio",
    "ParamSpecAspectRatioTagged",
    "ParamSpecBool",
    "ParamSpecBoolTagged",
    "ParamSpecExpand",
    "ParamSpecExpandTagged",
    "ParamSpecFloat",
    "ParamSpecFloatTagged",
    "ParamSpecInt",
    "ParamSpecIntTagged",
    "ParamSpecLayout",
    "ParamSpecLayoutTagged",
    "ParamSpecPalette",
    "ParamSpecPaletteTagged",
    "ParamSpecRegion",
    "ParamSpecRegionTagged",
    "ParamSpecSeed",
    "ParamSpecSeedTagged",
    "ParamSpecSegmentationPrompts",
    "ParamSpecSegmentationPromptsTagged",
    "ParamSpecSourceModel",
    "ParamSpecSourceModelTagged",
    "ParamSpecSourceVideo",
    "ParamSpecSourceVideoTagged",
    "ParamSpecString",
    "ParamSpecStringArray",
    "ParamSpecStringArrayTagged",
    "ParamSpecStringTagged",
    "ParamSpecTimeRange",
    "ParamSpecTimeRangeTagged",
    "PasswordResetConfirmBody",
    "PasswordResetLink",
    "PasswordResetRequestBody",
    "PatchAccountRequest",
    "PatchModelStateRequest",
    "PatchProviderConfigRequest",
    "PatchUserRequest",
    "PendingInvitation",
    "PixelSize",
    "PreservesUnmasked",
    "PriceRule",
    "PromptSpec",
    "ProviderCatalogEntry",
    "ProviderConfigListResponse",
    "ProviderConfigView",
    "ProviderCredentialInfo",
    "ProviderHealth",
    "ProviderKeyImportStatus",
    "ProviderSettings",
    "ProviderUsageStat",
    "ProxyStats",
    "PublicUser",
    "PutAppAccessRequest",
    "PutAppStorageRequest",
    "PutProviderConfigRequest",
    "ReadinessChecks",
    "ReadinessResponse",
    "RecentRequests",
    "RefImageKind",
    "RefInputSpec",
    "RefProviderFormat",
    "RefProviderFormatBase64",
    "RefProviderFormatMultipart",
    "RefProviderFormatMultipartTagged",
    "RefProviderFormatUrl",
    "RefRoleSpec",
    "ReferenceImage",
    "Region",
    "RegionInput",
    "RequestArtifact",
    "RequestLog",
    "RequestLogPage",
    "RevokeKeyResponse",
    "RevokedGrant",
    "Role",
    "RotatedKeyResponse",
    "RouteDeployment",
    "RouteSpec",
    "RoutesDocument",
    "SceneAnimation",
    "SceneBounds",
    "SceneManifest",
    "SceneMaterial",
    "ScenePart",
    "SceneSkin",
    "SegmentOrigin",
    "SegmentationBox",
    "SegmentationMask",
    "SegmentationPoint",
    "SegmentationPrompt",
    "SegmentationPromptType",
    "SegmentationText",
    "SessionInfo",
    "SetAppModelAccessRequest",
    "SetOrgAllowedModelsRequest",
    "SettingRange",
    "SignedLinks",
    "SignupRequest",
    "SignupResponse",
    "SizeSpec",
    "SizeSpecEnum",
    "SizeSpecEnumTagged",
    "SizeSpecFreeform",
    "SizeSpecFreeformTagged",
    "SourceFormat",
    "SourceKind",
    "SourceRef",
    "SpendGroupBy",
    "SpendLogEntry",
    "SpendLogPage",
    "SpendReportResponse",
    "SpendReportRow",
    "StoredKeyCheck",
    "SuspendOrgRequest",
    "Suspension",
    "TextToMotionSpec",
    "TimeRange",
    "TransferOwnerRequest",
    "UpdateApiKeyRequest",
    "UpdateAppRequest",
    "UpdateEndUserRequest",
    "UpdateMemberRequest",
    "UpdateOrgRequest",
    "Upload",
    "UploadKind",
    "UploadLink",
    "UploadReference",
    "UsageInfo",
    "VendorError",
    "VendorKeyCheck",
    "VersionInfo",
    "VideoCamera",
    "VideoGenerateParams",
    "VideoGenerationResponse",
    "VideoMedia",
    "VideoSegment",
    "WebhookDelivery",
    "WebhookDeliveryPage",
    "WebhookDeliveryState",
    "WebhookDeliveryStatus",
    "WebhookTestResult",
    "WhereItActs",
]


class AcceptInvitationRequest(TypedDict):
    password: str
    """The password the invited address signs in with: its account's own, or the
    one for a new account. (With GitHub or Google instead, start at ``GET
    /v1/auth/oauth/{provider}/start?invite=<token>``.)"""


class PublicUser(TypedDict):
    """Public user view returned from user management endpoints."""

    id: str
    email: str
    role: str
    is_active: bool
    created_at: str
    last_login_at: NotRequired[str | None]
    left_out: NotRequired[list[str]]
    """In a list, ``email`` when it has more than 256 characters and is cut
    here. Absent otherwise."""


class AcceptedInvitation(TypedDict):
    """Who joined."""

    user: PublicUser


AccessMode = Literal["public", "signed", "private"]
"""How the URLs litegen hands out for stored files work."""


OwnerScope = Literal["key", "app", "org"]
"""Which API keys pass the owner check for a stored file."""


SignedLinks = Literal["store", "litegen"]
"""Who signs a signed link."""


class AccessSettings(TypedDict):
    """The stored-output settings in force."""

    mode: AccessMode
    owner_scope: OwnerScope
    signed_url_ttl_seconds: int
    """How long a signed link works, in seconds."""
    keep_outputs: bool
    """Whether litegen keeps a copy of each output. ``False``: answers carry the
    vendor's own link (video, 3D) or the image itself, and nothing is written."""
    retention_days: int
    """Days after which kept files are deleted; 0 keeps them until deleted. 0
    too where nobody set a time: then ``local_store_days`` says what litegen's
    own disk does."""
    signed_links: SignedLinks
    """Who signs a signed link: ``store`` (the bucket, or litegen's local store)
    or ``litegen`` (revocable)."""
    local_store_days: NotRequired[int | None]
    """How many days litegen's own disk keeps a file while nobody set a
    ``retention_days``: for the app, for the gateway or in ``litegen.yaml``.
    Null once somebody did, which holds there as it does anywhere, and where
    litegen keeps files in a bucket."""


class AccountUser(TypedDict):
    """Public user view for account responses."""

    id: str
    email: str
    role: str
    is_active: bool
    created_at: str
    has_password: bool
    """Whether it has a password to sign in with."""
    connected_providers: list[str]
    """The providers it signs in with: ``github``, ``google``. ``POST
    /v1/account/connections/{provider}`` connects one."""
    last_login_at: NotRequired[str | None]


Role = Literal["owner", "admin", "member", "viewer"]


class AddMemberRequest(TypedDict):
    email: str
    """Whom to invite, by e-mail address."""
    role: Role
    """Their role in the organization, which must be below your own."""


ModelSource = Literal["catalog", "runtime"]
"""Where a served model definition comes from."""


CapabilityMediaType = Literal["image", "video", "model3d"]


class PriceRule(TypedDict):
    """One pricing rule. When every ``when`` entry matches the request, its one
    effect applies: a price (``usd``), a rate (``per_second_usd`` × the clip's
    seconds, ``per_megapixel_usd`` × the image's megapixels, ``per_item_usd`` ×
    the ``per_item`` fact) or an adjustment (``multiply``, ``add_usd``, or
    ``add_per_item_usd`` × the ``per_item`` fact, on top of the price so far)."""

    add_per_item_usd: NotRequired[float | None]
    """Added to the price so far, for a vendor that bills an input beside the
    output: each second of the clip an edit is given, each reference image, each
    token of a long prompt."""
    add_usd: NotRequired[float | None]
    multiply: NotRequired[float | None]
    multiply_per_megapixel_above: NotRequired[float | None]
    """Scale the price by the image's ``megapixels`` over this many, for an
    image larger than this: a vendor that bills by output size (OpenAI's image
    tokens) past the size its base price is for."""
    per_item: NotRequired[str | None]
    """The derived fact ``per_item_usd`` and ``add_per_item_usd`` count
    (``animations``, ``references``, ``source_seconds``), or one role's images
    (``references.init``). ``prompt_tokens_over_1000`` is how many tokens the
    request's text has past its first 1,000, which are part of
    ``base_cost_usd``: an estimate, the UTF-8 bytes of the prompt, of the
    negative prompt where the model takes one and of an ``extra.system_prompt``,
    over 4."""
    per_item_usd: NotRequired[float | None]
    per_megapixel_usd: NotRequired[float | None]
    per_second_usd: NotRequired[float | None]
    usd: NotRequired[float | None]
    when: NotRequired[dict[str, Any]]
    """Request facts the rule needs: a param (as sent, else its default), an
    ``extra.<field>``, or a derived fact (the ``views``, ``added_views``,
    ``keyframes``, ``animations`` and ``references`` counts, one role's own
    count as ``references.<role>``, ``duration_seconds``, ``megapixels``, a long
    prompt's tokens as ``prompt_tokens_over_1000``, and for a video operation
    its source clip's ``source_seconds``, ``source_seconds_started`` (rounded
    up) and ``source_megapixels``), each mapped to the value it must have,
    ``"*"`` for any value present, or a range a number must fall in, such as
    ``{"gt": 1.048576, "lte": 4.194304}`` (``gt``, ``gte``, ``lt``, ``lte``)."""


class CapabilityModelPricing(TypedDict):
    base_cost_usd: float
    """The vendor's price for the model's default request."""
    markup_percent: NotRequired[float | None]
    """What the gateway adds to the vendor's price, in percent: a request is
    quoted and charged its price times ``1 + markup_percent / 100``. Absent
    where nothing is added. ``GET /v1/models/{id}`` says it. It is a setting of
    the gateway's, not of a model: a catalog row that has it is refused, and the
    admin API reads and ignores it."""
    variable_pricing: NotRequired[list[PriceRule]]
    """How the price follows the request: rules applied in order to a running
    price that starts at ``base_cost_usd``. The quote, the quota reservation and
    the charge all come from them."""


class ModelCapabilityFlags(TypedDict):
    background_removal: NotRequired[bool]
    """Takes one ``init`` image and returns it as an RGBA PNG with the
    background made transparent."""
    image_to_3d: NotRequired[bool]
    image_to_image: NotRequired[bool]
    image_to_video: NotRequired[bool]
    inpainting: NotRequired[bool]
    multiview_to_3d: NotRequired[bool]
    native_pixel_art: NotRequired[bool]
    """Draws native pixel art: its output is at native size, one image pixel per
    art pixel, and needs no reducing."""
    text_to_3d: NotRequired[bool]
    text_to_image: NotRequired[bool]
    text_to_video: NotRequired[bool]


class PromptSpec(TypedDict):
    """How a model treats the request's ``prompt``. Lengths count characters."""

    max_length: NotRequired[int | None]
    """``0`` means the model takes no prompt at all (an image-only endpoint
    whose vendor has no prompt field): a client should not offer one, and a
    non-empty prompt is refused in strict mode and dropped in lax mode."""
    min_length: NotRequired[int | None]
    required: NotRequired[bool]
    """An empty or omitted prompt is refused with ``prompt_required``. 3D models
    that take images set this false, yet still need a prompt when a request
    carries no image (text-to-3D)."""
    required_for_text_to_video: NotRequired[bool]
    """A video model whose text-to-video mode needs the prompt though its
    image-to-video mode does not (so ``required`` is false): a request with no
    ``first_frame`` or ``init`` image and an empty prompt is refused with
    ``prompt_required`` before anything is quoted or reserved. Absent (false):
    an empty text-to-video request goes to the vendor, as for a vendor whose
    shots can carry the prompts."""


class NativeOrientation(TypedDict):
    """The axes a 3D model's vendor builds its meshes along. Where they differ
    from glTF's (+Y up, +Z front), litegen adds a root rotation and the manifest
    says ``oriented_by: "litegen"``. An operation that hands back its source's
    own geometry says ``source`` for both: its output faces wherever the source
    did."""

    up: str
    """``+x``, ``-x``, ``+y``, ``-y``, ``+z`` or ``-z``; ``source`` on an
    operation that keeps its source's axes."""
    front: str
    """The axis the asset's front faces, at right angles to ``up``; ``source``
    with ``up``."""
    evidence: str
    """What showed it: the run, sample file or page."""


PreservesUnmasked = Literal["exact", "similar", "unspecified"]
"""What a vendor promises about the pixels outside an edit."""


MaskConvention = Literal["white_edits", "black_edits", "transparent_edits"]
"""Which pixels of a mask mean "edit"."""


KeyframeTiming = Literal["any", "even"]
"""Where a model's keyframes may sit in the clip."""


class RefRoleSpec(TypedDict):
    min_count: int
    """The fewest images of this role, where a request carries any."""
    max_count: int
    """The most images of this role."""
    convention: NotRequired[MaskConvention | None]
    """The mask role's VENDOR convention: which pixels it edits. Callers always
    send white-edits masks; litegen converts."""
    max_time_s: NotRequired[float | None]
    """The latest a ``keyframe`` may sit, for a model with no duration param to
    bound its clip: the longest clip it makes or prices."""
    native_grow: NotRequired[bool]
    """The mask role's vendor grows masks itself (FLUX erase's
    ``dilate_pixels``): ``mask_grow_px`` goes to it, explicitly, instead of
    litegen dilating."""
    needs_first_frame: NotRequired[bool]
    """On a video model's ``last_frame`` or ``reference`` role: its vendor takes
    an image of this role only in a clip that starts from a first frame (it ends
    a clip on a last frame only after a first one; Runway's Kling O3 takes
    reference images only on image-to-video), so a request with an image of this
    role and no ``first_frame`` (or ``init``) image is refused with
    ``ref_role_required`` before anything is quoted or reserved. Absent (false):
    an image of this role goes to the vendor without a first frame."""
    not_with: NotRequired[list[str]]
    """Roles this role can't be sent with in one request: its vendor takes one
    or the other (Vidu: first/last frames, or reference images), so a request
    with an image of this role and one of a role named here is refused with
    ``ref_role_conflict`` before anything is quoted or reserved. Absent (empty):
    images of any roles go to the vendor together."""
    required: NotRequired[bool]
    """Whether a request must carry one."""
    time_step_s: NotRequired[float | None]
    """The ``keyframe`` role's time grid, when the vendor takes only multiples
    of it (PixVerse: whole seconds). A time off it is refused."""
    timing: NotRequired[KeyframeTiming | None]
    """The ``keyframe`` role's timing: ``any`` time each, or ``even`` spacing
    over the clip. Required on that role, refused on others."""


ImageView = Literal["front", "front-left", "left", "back-left", "back", "back-right", "right", "front-right", "top", "bottom"]
"""A side of the subject a view shows. Its ``yaw_deg`` is the camera's position
around +Y, measured from the subject's front (+Z) towards +X — and glTF puts the
subject's left at +X — so ``front`` is 0, ``left`` 90, ``back`` 180 and
``right`` 270. ``top`` and ``bottom`` have no yaw."""


class RefInputSpec(TypedDict):
    max_total: int
    """How many reference images a request may carry, of all roles together."""
    provider_format: Any
    roles: dict[str, RefRoleSpec]
    """The roles it takes, and how many images of each."""
    data_uri: NotRequired[bool]
    """Whether the vendor takes a ``data:`` URI where it takes a URL (default
    yes). When it does not, litegen publishes an uploaded reference at an
    unguessable URL of its own for the vendor to fetch."""
    default_role: NotRequired[str | None]
    """The role of an image that names none."""
    view_order: NotRequired[list[ImageView]]
    """For a multiview-to-3D vendor that takes its views as ONE ordered list:
    the views in that list's order. A view needs every view before it, since the
    vendor reads them by position. Empty when the vendor takes each view by name
    and any may be omitted."""


ModelStatus = Literal["active", "deprecated", "retired"]
"""Where a model is in its vendor's lifecycle."""


ModelTask = Literal["generate", "rig", "animate", "texture", "remesh", "segment", "multiview", "background_swap", "extend", "retake", "video_edit"]
"""What a catalog model does.

An operation on an existing asset is a model of its own, submitted to its
modality's one job endpoint: ``tripo/rig`` and ``meshy/animate`` go to ``POST
/v1/models3d/generations`` like any generation, and are polled, priced,
cancelled, re-hosted and billed the same way, because each produces a new asset.

One task per model. ``generate`` is the default in every modality. It still
covers image edits driven by ``init`` and ``mask`` references, and 3D models
that infer text, image or multiview input from their references."""


class ModelSchema(TypedDict):
    id: str
    """``<provider>/<name>``. The name is the vendor's own for the model, unless
    the provider's ``model_mapping`` has another for it."""
    provider: str
    """The provider that serves it, as ``GET /v1/providers`` names it."""
    media_type: CapabilityMediaType
    """What it makes: ``image``, ``video`` or ``model3d``."""
    display_name: str
    """Its name for people."""
    pricing: CapabilityModelPricing
    """What it costs, in USD: the price of its default request, and what changes
    that."""
    capabilities: ModelCapabilityFlags
    """What it can do and take, as flags and numbers."""
    prompt: PromptSpec
    deprecated_at: NotRequired[str | None]
    """When the vendor deprecated the model (``YYYY-MM-DD``); it still serves
    it."""
    description: NotRequired[str]
    """What it is good for, in a sentence or two."""
    docs_url: NotRequired[str | None]
    """The vendor's own API reference page for the endpoint this model calls —
    the page to re-read when a field mapping is questioned. An absolute
    ``https://`` URL (the loader refuses anything else); every non-mock 3D model
    carries one."""
    extra_allowlist: NotRequired[list[str]]
    """The fields of a request's ``extra`` that go to its vendor as they are."""
    extra_params: NotRequired[dict[str, Any]]
    """The vendor's type for an ``extra_allowlist`` key, by key: ``bool``,
    ``int``, ``float``, ``string`` or ``string_array``, with its bounds or
    values when they are known. A request's value is checked like a param's
    (``param: "extra.<key>"``); ``None`` passes as sent, and an allowlisted key
    with no type here passes as any JSON."""
    litegen_params: NotRequired[dict[str, Any]]
    """Request fields litegen applies to this model itself, beyond what its
    vendor takes, each with the bounds litegen holds it to and in the same
    ``ParamSpec`` shape as ``params``: on every 3D model ``ground``, ``center``
    and ``height_m`` (unless ``params`` declares the model's own ``height_m``);
    on an image model that takes a ``mask`` reference or a ``region``,
    ``mask_grow_px``, ``preserve_unmasked`` and ``feather_px``. No name is in
    both maps. Computed by the server and served by ``GET /v1/models/{id}``, so
    read-only (``readOnly`` in the OpenAPI document): a catalog row that sets it
    is refused, and the admin API reads and ignores it, as it does ``status``,
    so a served schema posted back to ``POST``/``PUT /v1/admin/models`` works."""
    native_orientation: NotRequired[NativeOrientation | None]
    """3D only: the axes the vendor builds its meshes along, declared once a run
    has shown them. Absent means unproven: the mesh is never turned and its
    manifest says ``front: "unverified"``."""
    needs_setting: NotRequired[str | None]
    """What the model needs beside its provider's key, by the name ``GET
    /v1/providers`` lists it under (``settings``): Luma Ray 2 on Bedrock a
    bucket to write to (``s3_output_uri``), HappyWan the key's workspace
    (``workspace_id``). On a key without it the model isn't available
    (``is_available``), and a quote or a generation is a 400
    ``provider_not_configured``. Absent: the key is enough."""
    params: NotRequired[dict[str, Any]]
    """The parameters it takes, by name: the kind of each, its bounds or its
    values, and its default."""
    preserves_unmasked: NotRequired[PreservesUnmasked | None]
    """Image edits: what the vendor promises about pixels outside the edit area,
    in its own words."""
    ref_inputs: NotRequired[RefInputSpec | None]
    """The reference images it takes: how many, in which roles, and in which
    form. Without it, none."""
    replaced_by: NotRequired[str | None]
    """The catalog model to move to."""
    retires_at: NotRequired[str | None]
    """The vendor's announced shutdown date (``YYYY-MM-DD``). From the day after
    it, litegen neither lists nor serves the model."""
    status: NotRequired[ModelStatus]
    """Derived from the dates above when the model is served. A served schema, a
    stored runtime model or a copy posted back carries it, and so may yaml: it
    is read and ignored, never trusted."""
    tags: NotRequired[list[str]]
    """Words to find it by."""
    task: NotRequired[ModelTask]
    """What the model does: ``generate``, or an operation on an existing asset
    such as ``rig`` or ``animate``. A row or a runtime model may leave it out
    (``generate``), so it stays optional here: this type is also the admin API's
    input."""


class AdminModelView(TypedDict):
    """Admin view of one model: its full schema plus management state."""

    id: str
    source: ModelSource
    disabled: bool
    """Disabled models are hidden from ``/v1/models`` and refused at generation."""
    schema: ModelSchema


class AdminModelListResponse(TypedDict):
    """Response for ``GET /v1/admin/models``."""

    data: list[AdminModelView]


class AnimationPresetSpec(TypedDict):
    id: str
    """The vendor's own id for the clip."""
    canonical: NotRequired[str | None]
    """The canonical preset it plays, when it has one."""
    label: NotRequired[str | None]
    """The vendor's own name for it, for people choosing one."""
    loopable: NotRequired[bool]
    """Whether the vendor made it to loop."""


class AnimationRequest(TypedDict):
    """One clip an ``animate`` request asks for."""

    duration_s: NotRequired[float | None]
    """A prompt clip's length in seconds, within the model's ``text_to_motion``
    range."""
    in_place: NotRequired[bool | None]
    """Keep the root in place horizontally (vertical movement stays)."""
    loop: NotRequired[bool | None]
    """A loop hint, recorded in the manifest; nothing is resampled to force a
    loop."""
    name: NotRequired[str | None]
    """The clip's name in the delivered file: unique within the request, 1–64
    characters of ``[A-Za-z0-9_.-]``. Leave it out (or send null) and litegen
    names the clip: a preset clip after its canonical preset (``walk``), else
    after its preset id with every other character as ``_``; a prompt clip, or
    one whose preset leaves no name, ``clip-<n>``, its place in the list;
    ``-2``, ``-3``, … on a name already taken. A name you send is kept as sent;
    an empty one is refused."""
    preset: NotRequired[str | None]
    """A canonical preset (``Model3dAnimationPreset``) or one of the model's own
    preset ids. Exactly one of ``preset`` and ``prompt``."""
    prompt: NotRequired[str | None]
    """Text-to-motion, where the model offers it."""


EntityType = Literal["key", "org", "org_cap", "app", "member", "end_user"]
"""Whose limits a row holds. ``org_cap`` is what the gateway's operator lets an
organization use: its people can read it, and only the operator can change it
(``/v1/admin/orgs/{id}/limits``). Its budget counts only what runs on the
gateway's own vendor keys."""


class EntityLimits(TypedDict):
    """Budget and access limits for one key, org, app, org member or end user,
    or what the gateway's operator lets an org use (``org_cap``).

    ``spend_usd`` is the spend inside the current budget window. With a
    ``budget_duration`` the window resets (spend back to 0) at
    ``budget_reset_at``; without one the budget is a lifetime cap."""

    entity_type: EntityType
    entity_id: str
    """Its id: an end user's is the name that the requests give it."""
    spend_usd: float
    """Spend inside the current window, including in-flight reservations."""
    created_at: str
    updated_at: str
    allowed_models: NotRequired[list[str] | None]
    """Model ids this principal may generate with. None = no restriction."""
    budget_duration: NotRequired[str | None]
    """Window length: ``30s``, ``30m``, ``12h``, ``30d``, ``1w`` or ``1mo``.
    None = never resets."""
    budget_reset_at: NotRequired[str | None]
    """When the current window ends and ``spend_usd`` resets."""
    entity_name: NotRequired[str | None]
    """In a list, whom this row holds, by name: the key's, the application's or
    the organization's, the member's e-mail address, or the end user's alias, or
    else its id. Absent where there is nobody by that id any more, and where the
    caller may not read the name."""
    follows_default: NotRequired[bool]
    """Whether nobody set these limits: the budget is the gateway's default for
    an organization (``org_cap``) or an end user, and changes with it, while the
    spend stays. Setting limits of its own ends that."""
    hard_budget_alerted_at: NotRequired[str | None]
    """When the hard budget was found spent in the current window, if it was."""
    left_out: NotRequired[list[str]]
    """In a list, what isn't in this row, or not all of it, because it is large
    (these limits by themselves have it): ``metadata`` over 16 KiB, or for which
    a page of 4 MiB had no room, a ``budget_duration`` over 256 characters,
    which is cut, or ``allowed_models`` over 64 KiB, which then reads ``[]``.
    Absent when nothing was left out."""
    max_budget_usd: NotRequired[float | None]
    """Hard cap in USD for the current window. Requests that would exceed it are
    refused with 402 ``budget_exceeded``. Once it is used up, or has too little
    left for a request, a ``budget.hard_limit_reached`` audit entry says so and
    the gateway's alert webhook is told, once per window. A request that costs
    more than all of it is refused without. None = unlimited."""
    max_parallel_requests: NotRequired[int | None]
    """Concurrent in-flight generation cap. None = unlimited."""
    metadata: NotRequired[Any]
    """Free-form JSON object for the caller's own bookkeeping."""
    org_id: NotRequired[str | None]
    """Owning org (None only for keys minted with no tenant)."""
    rpm_limit: NotRequired[int | None]
    """Requests-per-minute cap. None = unlimited."""
    soft_budget_alerted_at: NotRequired[str | None]
    """When the soft budget was crossed in the current window, if it was."""
    soft_budget_usd: NotRequired[float | None]
    """Alert threshold in USD. Crossing it records a
    ``budget.soft_limit_reached`` audit entry and fires the gateway's alert
    webhook once per window."""


class ApiKeyCreatedResponse(TypedDict):
    """Response for ``POST /v1/keys``."""

    id: str
    key: str
    """The secret, such as ``sk_live_…``. Shown this once: litegen keeps only a
    hash of it."""
    prefix: str
    """How the secret begins, to tell the key by."""
    public_id: str
    """Its public id, such as ``pk_live_…``: no secret."""
    name: str
    created_at: str
    scopes: str
    """What it may do, separated by commas, such as ``generate,read``."""
    limits: EntityLimits | None
    """The limits set for it (``PUT /v1/keys/{id}/limits``), and what it has
    spent of their budget. Null: none. What its application, its organization
    and its owner may spend holds it too."""
    rpm_limit: NotRequired[int | None]
    """How many requests a minute it may make. Null: no limit."""
    token_quota: NotRequired[float | None]
    """The most it may spend in its whole life, in USD, beside what ``limits``
    say. Null: no such cap."""


KeyStatus = Literal["active", "blocked", "expired", "revoked"]
"""Whether an API key works, and why not."""


class ApiKeyDetail(TypedDict):
    """Full key detail for GET /v1/keys/{id} and PATCH /v1/keys/{id} responses."""

    id: str
    name: str
    key_prefix: str
    """How its secret begins, to tell it by."""
    created_at: str
    is_active: bool
    """False once it is blocked or revoked. ``status`` says which, and whether
    it has expired."""
    status: KeyStatus
    tokens_used: float
    """What it has spent since it was made, in USD."""
    scopes: str
    """What it may do, separated by commas, such as ``generate,read``."""
    limits: EntityLimits | None
    """The limits set for it (``PUT /v1/keys/{id}/limits``), and what it has
    spent of their budget. Null: none. What its application, its organization
    and its owner may spend holds it too."""
    expires_at: NotRequired[str | None]
    revoked_at: NotRequired[str | None]
    """When the key was revoked, which nothing undoes; ``None`` while it isn't."""
    rpm_limit: NotRequired[int | None]
    """How many requests a minute it may make. Null: no limit."""
    token_quota: NotRequired[float | None]
    """The most it may spend in its whole life, in USD, beside what ``limits``
    say. Null: no such cap."""
    webhook_url: NotRequired[str | None]
    """Where litegen reports its finished jobs. Null: nowhere."""


class ApiKeyOwner(TypedDict):
    """Whose key it is: whoever made it, or got its secret at its last rotation.
    It ends with their membership."""

    user_id: str
    email: str | None
    """Null when they are no member of the organization any more, and the key
    has ended with that."""


class ApiKeyInfo(TypedDict):
    """Public view of an API key (no hash)."""

    id: str
    name: str
    prefix: str
    """How its secret begins, to tell it by."""
    created_at: str
    is_active: bool
    """False once it is blocked or revoked. ``status`` says which, and whether
    it has expired."""
    status: KeyStatus
    tokens_used: float
    """What it has spent since it was made, in USD."""
    scopes: str
    """What it may do, separated by commas, such as ``generate,read``."""
    limits: EntityLimits | None
    """The limits set for it (``PUT /v1/keys/{id}/limits``), and what it has
    spent of their budget. Null: none. What its application, its organization
    and its owner may spend holds it too."""
    owner: ApiKeyOwner | None
    """Null for a key that belongs to its organization: one made with the master
    key."""
    last_used_at: str | None
    """When a generation was last asked for with it, as far back as the request
    log goes. Null when none was. What only reads leaves no trace here."""
    app_id: NotRequired[str | None]
    """The application it works in."""
    expires_at: NotRequired[str | None]
    left_out: NotRequired[list[str]]
    """In a list, which texts of this row are cut because they are long: a
    ``name`` or ``scopes`` over 256 characters, a ``webhook_url`` over 2,048.
    They end in ``…``, and ``GET /v1/keys/{id}`` has them whole. Absent when
    none is."""
    public_id: NotRequired[str | None]
    """Its public id, such as ``pk_live_…``: no secret."""
    revoked_at: NotRequired[str | None]
    """When the key was revoked, which nothing undoes; ``None`` while it isn't."""
    rpm_limit: NotRequired[int | None]
    """How many requests a minute it may make. Null: no limit."""
    token_quota: NotRequired[float | None]
    """The most it may spend in its whole life, in USD, beside what ``limits``
    say. Null: no such cap."""
    webhook_url: NotRequired[str | None]
    """Where litegen reports its finished jobs. Null: nowhere."""


class ApiKeyListResponse(TypedDict):
    """Response for ``GET /v1/keys``."""

    data: list[ApiKeyInfo]


class AppAccessOverrides(TypedDict):
    """One app's own settings; ``None`` uses the gateway's value."""

    keep_outputs: NotRequired[bool | None]
    """``False`` keeps nothing: answers carry the vendor's own link, or the
    image itself."""
    mode: NotRequired[AccessMode | None]
    owner_scope: NotRequired[OwnerScope | None]
    retention_days: NotRequired[int | None]
    """Days after which kept files are deleted; 0 keeps them until somebody
    deletes them."""
    signed_links: NotRequired[SignedLinks | None]
    signed_url_ttl_seconds: NotRequired[int | None]
    """How long a signed link works, in seconds."""


class AppAccessSettings(TypedDict):
    """``GET``/``PUT /v1/apps/{app_id}/access``: who may open the app's stored
    files."""

    app_id: str
    overrides: AppAccessOverrides
    """What the app sets itself."""
    effective: AccessSettings
    """What its files follow: its own settings, else the gateway's, else
    ``litegen.yaml``'s."""
    links_revoked_at: NotRequired[str | None]
    """litegen's links to the app's files issued before this time are refused:
    the latest of the app's revocation and the gateway's."""
    updated_at: NotRequired[str | None]
    """When the app's own settings last changed; ``None`` when it has none."""


class AppModelAccess(TypedDict):
    mode: str
    """"all" = inherit everything in the org pool. "select" = only ``models``."""
    models: list[str]
    """The ids of the models that ``select`` allows."""


class AppStorageInfo(TypedDict):
    """Public view of per-app BYO storage config — NEVER includes the secret."""

    configured: bool
    """Whether the app keeps its files in a bucket of its own. False: in
    litegen's store."""
    access_key_id_hint: NotRequired[str | None]
    """The access key ID's last 4 characters, e.g. ``…a1b2``."""
    backend: NotRequired[str | None]
    """``s3``: any store that speaks S3."""
    bucket_name: NotRequired[str | None]
    credential_mode: NotRequired[str | None]
    """How litegen reaches the bucket: ``access_key`` (a key pair) or
    ``assume_role`` (a cross-account IAM role)."""
    custom_public_url: NotRequired[str | None]
    """An address that serves the bucket to the public: the files' links begin
    with it."""
    endpoint_url: NotRequired[str | None]
    """The store's S3 address, when it isn't AWS's own."""
    external_id: NotRequired[str | None]
    """The external ID the role's trust policy must require. litegen assigns it,
    one per app; it is shown before a role is saved."""
    fallback_to_litegen_store: NotRequired[bool | None]
    """Whether litegen's own store keeps the app's files while its bucket can't
    be reached (default true). With false, they wait for the bucket."""
    litegen_principal_arn: NotRequired[str | None]
    """litegen's own AWS principal, which the role must trust; absent when
    litegen has no AWS identity."""
    path_prefix: NotRequired[str | None]
    """The folder of the bucket that the files are kept in."""
    region: NotRequired[str | None]
    role_arn: NotRequired[str | None]
    """The role litegen takes on, with ``assume_role``."""
    updated_at: NotRequired[str | None]


class Application(TypedDict):
    id: str
    org_id: str
    name: str
    slug: str
    status: str
    created_at: str
    updated_at: str


class ApproveOAuthRequest(TypedDict):
    """The person's approval."""

    org_id: str
    scopes: list[str]
    """A subset of the requested scopes that the person's role can grant."""
    app_id: NotRequired[str | None]
    """The app the app acts in; the org's first app when omitted."""


class AuditLogEntry(TypedDict):
    """One audit log entry recording an admin action."""

    id: str
    actor_label: str
    """Who acted: a signed-in person's email, an API key's id (as in
    ``actor_key_id``), ``master-key`` for the master key, or ``system`` for
    litegen itself (a budget alert). Since 2026-11-15 an account's email must be
    an address, so a new account can't be labelled ``master-key`` or ``system``."""
    action: str
    """Action identifier, e.g. ``"key.create"``, ``"generation.cancel"``."""
    target_type: str
    """What the action changed: ``api_key``, ``generation``, ``user``,
    ``invitation``, ``membership``, ``organization``, ``application``,
    ``provider_credential``, ``end_user``, ``oauth_client``, a budget
    (``key_limits``, ``org_limits``, ``app_limits``, ``member_limits``,
    ``end_user_limits``), or the gateway's ``model``, ``provider``, ``routes``
    and ``settings``."""
    target_id: str
    """Target entity ID."""
    created_at: str
    actor_key_id: NotRequired[str | None]
    """The API key that acted. Null for the master key, a signed-in person (a
    browser session, or an app signed in with OAuth) and litegen itself."""
    actor_user_id: NotRequired[str | None]
    """The account behind it: the signed-in person, or the owner of the API key
    that acted. It stays the same when their address changes. Null for the
    master key, for a key of the organization's own and for litegen itself, and
    in an entry from before litegen wrote it down."""
    after_json: NotRequired[str | None]
    """JSON snapshot of the entity state *after* the action (None on
    delete/revoke)."""
    before_json: NotRequired[str | None]
    """JSON snapshot of the entity state *before* the action (None on create)."""
    left_out: NotRequired[list[str]]
    """In a list, what isn't in this entry because it is over 16 KiB, or found
    no room on a page that brings 4 MiB of such texts: ``before_json`` or
    ``after_json``. Or an ``actor_label`` or ``target_id`` of more than 256
    characters, which is cut. ``GET /v1/audit/{id}`` has it. Absent when nothing
    was left out."""
    org_id: NotRequired[str | None]
    """The organization this entry is filed under: the one whose object the
    action changed, else the one the caller acted in. Absent for an entry filed
    under no org: in hosted mode, the master key's changes to the gateway and to
    accounts, and an account change by a person who belongs to no org. Only the
    master key reads those."""


DeploymentMode = Literal["single_tenant", "hosted"]
"""Runtime tenancy mode. ``SingleTenant`` (default) preserves the original
single-deployment behavior; ``Hosted`` enables multi-tenant features (enforced
by later tasks)."""


class McpEndpoints(TypedDict):
    """The MCP endpoints a deployment serves, for the dashboard's Connect page."""

    ai_url: str
    """The AI endpoint: ``{public_base_url}/mcp``."""
    oauth: bool
    """Whether clients can sign in with OAuth (ChatGPT and claude.ai need it)."""
    admin_url: NotRequired[str | None]
    """The management endpoint, ``{public_base_url}/admin/mcp``, when it is
    served."""


class AuthConfigResponse(TypedDict):
    mode: DeploymentMode
    """``single_tenant``: one organization runs the deployment. ``hosted``:
    every signup makes an organization of its own."""
    password_enabled: bool
    """Whether email/password signup + login is enabled."""
    providers_enabled: list[str]
    """OAuth providers with both CLIENT_ID and CLIENT_SECRET configured (e.g.
    ``["github", "google"]``)."""
    signup_open: bool
    """Whether self-service signup is open: always in hosted mode; in
    single-tenant mode while no account exists and password signup is on (the
    first signup makes the Owner)."""
    password_min_length: int
    """The shortest password signup, invitations, password changes and resets
    accept."""
    api_url: str
    """The address programs reach the API at: ``server.public_base_url``. The
    routes follow it: ``{api_url}/v1/images/generations``."""
    mcp: NotRequired[McpEndpoints | None]
    """Where MCP clients connect, when this deployment serves MCP."""


class AuthResponse(TypedDict):
    user: PublicUser


RefImageKind = Literal["base64", "url", "blob", "generation", "upload"]


class ReferenceImage(TypedDict):
    type: RefImageKind
    """Where the image comes from. ``generation``: a stored litegen image, by
    its generation id; this is how to edit or animate one litegen just made.
    ``upload``: a file you sent to a ``POST /v1/uploads`` link, by the upload's
    id. ``url``: a public http(s) URL; a ``data:`` URI is read as ``base64``.
    ``base64``: the image itself, with or without a ``data:`` URI's head.
    ``blob``: a file sent in this same request, which is then
    ``multipart/form-data``: this JSON in a part named ``request``, and each
    file in a part of its own."""
    value: str
    """The generation id, upload id, URL, base64 data or part name that ``type``
    says it is. All but the data have at most 8,192 characters."""
    role: NotRequired[str | None]
    """What the model uses the image for, such as ``init`` (the image to edit),
    ``mask`` or ``first_frame``: one of the model's ``ref_inputs.roles``. Left
    out, the model's default role."""
    time_s: NotRequired[float | None]
    """Seconds from the start of the clip, on a ``keyframe`` reference: the
    video shows this image at that time."""


class BaseGenerationRequest(TypedDict):
    model: str
    """The model's id, as ``GET /v1/models`` lists it:
    ``openai/gpt-image-2.6-flare``."""
    extra: NotRequired[Any]
    """Vendor fields with no canonical param, sent to the vendor as given: only
    the keys in the model's ``extra_allowlist`` (``GET /v1/models/{id}``), each
    of the type its ``extra_params`` entry gives, when it has one (a wrong value
    is refused in either mode, with ``param: "extra.<key>"``). Strict mode
    refuses any other key (``extra_key_unsupported``); ``strict: false`` drops
    it and names it in ``X-Litegen-Dropped-Params``. Where a job's result is
    sent or stored, and whether the vendor publishes it, are litegen's: it polls
    every job and fires your key's webhook. At most 64 KiB as JSON."""
    metadata: NotRequired[dict[str, str] | None]
    """Your own labels for the job: a map of string values, keys of letters,
    digits, ``_``, ``.`` and ``-``, at most 1 KB as JSON. Sent back as
    ``metadata`` on the answers to this request and its polls, kept on the
    generation as ``metadata.request.metadata`` (in ``GET /v1/generations/{id}``
    and in the key's webhook), and filters ``GET /v1/logs`` and ``GET
    /v1/stats`` as ``metadata.<key>=<value>``."""
    n: NotRequired[int]
    """One image, video or mesh per request: more than 1 is refused
    (``param_out_of_range``); send several requests for several. 0 is the same
    as 1."""
    negative_prompt: NotRequired[str | None]
    """What to keep out of the result, in words, on a model that takes it."""
    prompt: NotRequired[str]
    """What to make, in words. Whether a model needs a prompt is its
    ``prompt.required`` in ``GET /v1/models/{id}``: one left out is the same as
    ``""``, which an image-to-3D model with no prompt field (TRELLIS, Hunyuan3D
    v2) accepts and a text model answers with ``prompt_required``."""
    reference_images: NotRequired[list[ReferenceImage]]
    """Images the model works from: one to edit, a mask, a style, the first
    frame of a clip. How many it takes, and in which roles, is its
    ``ref_inputs`` in ``GET /v1/models/{id}``."""
    seed: NotRequired[int | None]
    """A number to start from, on a model that takes one: the same request with
    the same seed gives a like result."""
    strict: NotRequired[bool]
    """``True`` (the default) refuses a field the request has no such name for,
    and a param the model does not take, with ``param_unsupported``; ``False``
    drops both and names them in ``X-Litegen-Dropped-Params``. A field inside
    one of the request's objects is named by its path, such as
    ``reference_images[0].weight``. A bad value for a param the model does take
    is refused either way. A top-level field the model passes through (its
    ``extra_allowlist`` in ``GET /v1/models/{id}``, such as OpenAI's ``user``)
    is sent on as if it were in ``extra``, in both modes."""


class CacheClearedResponse(TypedDict):
    """Response for ``DELETE /v1/cache``."""

    cleared: bool


class CacheStatus(TypedDict):
    """Cache state included in the health response."""

    enabled: bool
    entries: int
    """How many answers it holds, on this replica."""


class CancelGenerationBody(TypedDict):
    status: str
    """The status to give it. Only ``"cancelled"`` can be set: any other value
    is a 400 ``invalid_status``."""


GenerationStatus = Literal["pending", "processing", "completed", "failed", "cancelled"]


class Generation(TypedDict):
    """A DB-backed generation row (video or image, currently used for video)."""

    id: str
    """Locally-minted ID (e.g. "litegen-vid-<uuid>")."""
    model: str
    provider: str
    media_type: str
    status: GenerationStatus
    progress: int
    cost_usd: float
    created_at: str
    app_id: NotRequired[str | None]
    """Owning application. None for pre-tenancy / untenanted rows."""
    completed_at: NotRequired[str | None]
    error_message: NotRequired[str | None]
    files_deleted_at: NotRequired[str | None]
    """When litegen deleted this generation's kept files:
    ``files_deleted_reason`` says why. The record stays. Absent while they are
    kept."""
    files_deleted_reason: NotRequired[str | None]
    """Why they were deleted. ``deleted``: on request. ``retention``: after the
    ``retention_days`` somebody set, for the app, the gateway or in
    ``litegen.yaml``. ``local_store``: nobody set one, and litegen's own disk
    had kept them for its days (``local_store_days`` in the app's access
    settings)."""
    files_kept_until: NotRequired[str | None]
    """Until when litegen keeps this generation's files: the first of its hourly
    sweeps after that deletes them. That is the ``retention_days`` after
    ``created_at`` that somebody set for the app or the gateway, or in
    ``litegen.yaml``, or where nobody did, the days litegen's own disk keeps a
    file (``local_store_days`` in the app's access settings). Absent where they
    stay until somebody deletes them, where litegen kept none, and once they are
    gone (``files_deleted_at``)."""
    files_left: NotRequired[int | None]
    """How many of its kept files litegen couldn't delete with the rest, because
    no store it uses now holds them: they are in a bucket the app has given up,
    say, and stay there. Absent when there were none."""
    key_id: NotRequired[str | None]
    """API key that submitted this generation; None when master key was used."""
    left_out: NotRequired[list[str]]
    """In a list, what isn't in this row because it is large:
    ``metadata.request`` (what was asked for) over 16 KiB, all of ``metadata``
    when the rest of it is over 32 KiB, or ``error_message``, ``result_url`` or
    ``provider_job_id`` over 16 KiB. Or it found no room on a page, which brings
    4 MiB of them. Without ``metadata`` nobody can tell which files were kept,
    so ``files_kept_until`` is left out with it. ``GET /v1/generations/{id}``
    has it all. Absent when nothing was left out."""
    metadata: NotRequired[Any]
    """What was asked for and what was made, as JSON: ``request``, with your own
    labels in its ``metadata``; ``end_user``, whom it was for; ``source``, the
    mesh it was made from; a clip's ``segments``; ``keep_outputs``, false where
    litegen kept no copy; and ``assets``, its files."""
    org_id: NotRequired[str | None]
    """Owning tenant (organization). None for pre-tenancy / untenanted rows."""
    provider_job_id: NotRequired[str | None]
    """Provider-assigned job ID used for polling."""
    result_url: NotRequired[str | None]
    """Final result URL when completed."""


class CancelledGeneration(Generation):
    """``PATCH /v1/generations/{id}``'s answer: the cancelled generation as
    settled, and whether its vendor took the cancel."""

    vendor_cancelled: bool
    """True when the vendor accepted the cancel, so a queued job will not run;
    false when it has no cancel, had already finished, or did not answer within
    5 seconds. The job is ``cancelled`` and refunded either way; only what the
    gateway's operator lets the organization use (``org_cap``) goes on counting
    one that its vendor may still bill."""


class ConnectedApp(TypedDict):
    """An app a person signed in to LiteGen with, and what it may do."""

    id: str
    """The grant's id: revoke the app with it."""
    client_id: str
    client_name: str
    surface: str
    """The endpoint it may use: ``ai`` (``/mcp``) or ``admin`` (``/admin/mcp``)."""
    scopes: list[str]
    org_id: str
    created_at: str
    app_id: NotRequired[str | None]
    last_used_at: NotRequired[str | None]
    """When it last called LiteGen (recorded at most once a minute)."""


class ConnectionStart(TypedDict):
    """Where to send the browser to connect a provider."""

    authorize_url: str
    """The provider's page. It sends the browser back to
    ``/account?connected=<provider>``, or to ``/account?connect_error=<code>``:
    ``access_denied``, ``sign_in_expired``, ``oauth_upstream_error``,
    ``no_verified_email``, ``email_mismatch`` (the provider's address isn't the
    account's), ``provider_in_use`` (another account is connected to it), or
    ``server_error``."""


CostSource = Literal["dynamic", "estimated"]


class CostEstimate(TypedDict):
    """Cost estimate returned before generation."""

    base_cost_usd: float
    """Base cost from the provider in USD."""
    markup_usd: float
    """Markup applied (configurable, default 0%)."""
    total_cost_usd: float
    """Total cost including markup."""
    tokens_required: int
    """Equivalent token cost."""
    cost_source: CostSource
    """Where the cost data came from."""
    breakdown: NotRequired[Any]
    """``model``: the model the price is of. On a model route it is the one that
    the deployment a request would go to first runs."""


class LimitsInput(TypedDict):
    """Request body for ``PUT …/limits``. A full replacement of the configurable
    fields: an omitted field is cleared. Accumulated spend is kept unless
    ``budget_duration`` changes, which starts a fresh window from now, with
    nothing spent."""

    allowed_models: NotRequired[list[str] | None]
    """The only models it may generate with, by id. Without them, any."""
    budget_duration: NotRequired[str | None]
    """How long the budget lasts before its spend counts from 0 again: ``30s``,
    ``30m``, ``12h``, ``30d``, ``1w`` or ``1mo``. Without one it never does."""
    max_budget_usd: NotRequired[float | None]
    """The budget, in USD. ``None`` is none. For an end user, and for what the
    gateway lets an organization use (``/v1/admin/orgs/{id}/limits``), say
    which: while the gateway has a default budget for them, a request that
    leaves this out is refused."""
    max_parallel_requests: NotRequired[int | None]
    """How many generations may run at once, at least 1. Without it, any number."""
    metadata: NotRequired[Any]
    """Your own notes on it, as a JSON object of at most 16 KiB. litegen keeps
    them and reads nothing in them."""
    rpm_limit: NotRequired[int | None]
    """Requests a minute, at least 1. Without it, any number."""
    soft_budget_usd: NotRequired[float | None]
    """Say so once the spend passes this, in USD: in the audit log and through
    the gateway's alert webhook, once a window. It stops nothing."""


class CreateApiKeyRequest(TypedDict):
    name: str
    """A name to tell the key by."""
    expires_at: NotRequired[str | None]
    """When the key stops working. Left out, never."""
    limits: NotRequired[LimitsInput | None]
    """Limits the key has from its first request on, as ``PUT
    /v1/keys/{id}/limits`` takes them: a budget for a day or a month, the models
    it may use, how many requests at once. Limits that are refused make no key."""
    rpm_limit: NotRequired[int | None]
    """Requests-per-minute cap, at least 1 (``400 invalid_limits`` for 0: to
    stop a key, block it); None = unlimited."""
    scopes: NotRequired[list[Literal["generate", "read", "admin"]] | str]
    """What the key may do: ``["generate", "read"]``, or as text,
    ``generate,read``, which it is when left out. ``generate``: create
    generations, quote costs, and read the model catalog and the generations of
    the key's app, prompts included, so a ``generate`` key is an AI-only key.
    ``read``: read the catalog, generations, request logs, stats, spend, limits
    and end users. ``admin``: manage keys, budgets, end users and settings, and
    read the request logs, stats, spend and limits. A key gets only scopes its
    creator may grant, and reads what its creator may: made by a Member, their
    own generations and requests alone."""
    token_quota: NotRequired[float | None]
    """The most the key may spend in its whole life, in USD: once it has, it
    stops for good. For a budget that starts again, each month say, use
    ``limits``. Left out, there is no such cap."""
    webhook_url: NotRequired[str | None]
    """Webhook URL for async callbacks; ``""`` or none sets no webhook."""


class CreateAppRequest(TypedDict):
    name: str
    """The app's name."""


class CreateEndUserRequest(TypedDict):
    """Request body for ``POST /v1/end-users``."""

    id: str
    """Your own id for this customer: the one their requests name as the end
    user."""
    alias: NotRequired[str | None]
    """A name to tell them by."""
    blocked: NotRequired[bool]
    """Refuse their requests from the start (403 ``end_user_blocked``)."""
    limits: NotRequired[LimitsInput | None]
    """Limits to set in the same call. Left out, the gateway's default budget
    for end users holds, if there is one."""
    metadata: NotRequired[Any]
    """Your own notes on it, as a JSON object of at most 16 KiB. litegen keeps
    them and reads nothing in them."""


class CreateOrgRequest(TypedDict):
    name: str


class CreateProviderCredentialRequest(TypedDict):
    provider: str
    """A provider's name as ``GET /v1/providers`` has it, in lower case."""
    credentials: Any
    """The provider's secret fields, as its entry in ``GET /v1/providers`` names
    them: a list under its ``pool_field``, e.g.
    ``{"api_keys":[{"key":"sk-…"}]}``. One API key alone may be
    ``{"api_key":"sk-…"}``. At most 64 KiB as JSON."""


class CredentialFieldSpec(TypedDict):
    """One field the dashboard must collect for a provider credential, per pool
    entry. Returned as part of ``ProviderCatalogEntry``."""

    key: str
    """Its JSON key: within each pool entry for one of ``fields`` (e.g. "key",
    "key_id", "key_secret", "region"), beside the pool for one of ``settings``."""
    label: str
    """Human-readable label for the input."""
    secret: bool
    """Whether the value is secret and should be rendered masked."""
    optional: NotRequired[bool]
    """Whether the field may be left empty."""


class CsrfResponse(TypedDict):
    csrf_token: str


class DeletedResponse(TypedDict):
    """Response for management DELETE endpoints."""

    deleted: bool


class EffectiveBreaker(TypedDict):
    """The circuit breaker in force (``GET /v1/admin/settings``)."""

    threshold: int
    """Failures in a row of one model that open its breaker."""
    open_for_seconds: int
    """How long an open breaker stays open."""


class EffectiveBudget(TypedDict):
    """A default budget in force (``GET /v1/admin/settings``)."""

    max_budget_usd: float
    budget_duration: NotRequired[str | None]
    """Its window, such as ``30d``. Null: it never resets."""


class EffectiveCache(TypedDict):
    """The cache in force (``GET /v1/admin/settings``)."""

    enabled: bool
    """Whether image answers are cached."""
    ttl_seconds: int
    """How long a cached answer lives."""
    max_items: int
    """How many answers the cache holds."""
    max_bytes: int
    """About how many bytes each replica's cache may hold."""
    charge_hits: bool
    """Whether a cache hit is charged the cached answer's price (default true).
    False makes hits free, as LiteLLM does; either way the hit's log row says
    ``cache_hit``."""


class EffectiveRetries(TypedDict):
    """Retries in force (``GET /v1/admin/settings``)."""

    max_retries: int
    """Tries after the first for a retryable vendor error."""
    backoff_ms: int
    """The longest first wait before a retry."""
    max_backoff_ms: int
    """The longest any wait may be."""


class EndUser(TypedDict):
    """An end user: a caller of the tenant's own product, identified per request
    by the ``x-litegen-end-user`` header. Rows are created on first sight or
    through the API."""

    id: str
    org_id: str
    blocked: bool
    """A blocked end user's requests are refused with 403 ``end_user_blocked``."""
    created_at: str
    updated_at: str
    alias: NotRequired[str | None]
    last_seen_at: NotRequired[str | None]
    """When its last request was, to the minute."""
    left_out: NotRequired[list[str]]
    """In a list, what isn't in this row, or not all of it: ``metadata`` over 16
    KiB, or for which a page of 4 MiB had no room, and an ``alias`` over 256
    characters, which is cut and ends in ``…``. ``GET /v1/end-users/{id}`` has
    it. Absent when nothing was left out."""
    metadata: NotRequired[Any]


class EndUserView(EndUser):
    """End user plus its limits, as returned by the end-user endpoints."""

    limits: NotRequired[EntityLimits | None]


class EndUserListResponse(TypedDict):
    """Response for ``GET /v1/end-users``: a page, newest first."""

    data: list[EndUserView]
    total: int
    """End users on every page together."""
    page: int
    per_page: int
    total_pages: int


class VendorError(TypedDict):
    """What a vendor said when it refused or failed a request: its HTTP status
    (none when it never answered), its own error code and its message."""

    message: str
    code: NotRequired[str | None]
    status: NotRequired[int | None]


class ErrorDetail(TypedDict):
    message: str
    """Human-readable; not for matching on — use ``code`` and ``param``."""
    type: str
    """The error's family, e.g. ``validation_error``, ``authentication_error``,
    ``quota_exceeded``, ``provider_not_configured``."""
    code: NotRequired[str | None]
    """What went wrong, to match on: ``param_unsupported``, ``prompt_required``,
    ``budget_exceeded``, ``vendor_timeout``… docs/errors.md lists every code."""
    generation_id: NotRequired[str | None]
    """On a generation that failed: its id in the request log (``GET
    /v1/logs/{id}``), to quote when asking why. With ``status: processing``, on
    an image's ``vendor_timeout``, the vendor still runs the job, and litegen
    delivers it to this generation when it finishes (``GET
    /v1/generations/{id}``, the key's webhook; docs/async-images.md). So it does
    on ``generation_record_failed``, once it could record the job."""
    model: NotRequired[str | None]
    """The model the rejected request named. Validation errors only."""
    param: NotRequired[str | None]
    """The request field that failed validation — ``output_formats``,
    ``prompt``, ``reference_images``, ``extra.<key>`` — so a caller can tell
    which one to fix without parsing ``message``. Validation errors only."""
    provider_error: NotRequired[VendorError | None]
    """The vendor's own answer, on ``vendor_rejected`` and ``vendor_error``."""
    replaced_by: NotRequired[str | None]
    """On ``model_retired`` (410): the model that replaces the retired one, when
    the catalog names one."""
    retryable: NotRequired[bool | None]
    """Whether the same request may be sent again, as it is: on every 429, 503
    and failed generation. ``True`` where it was turned away for now: a limit, a
    vendor's 5xx or 429, an open circuit breaker. ``False`` after a refusal, and
    wherever a vendor may have made what was asked for, or be making it, and
    bills it: after a ``vendor_timeout``, say. The header ``x-should-retry``
    says the same, and is on every error."""
    status: NotRequired[str | None]
    """``processing``, with ``generation_id``: the job runs on."""
    vendor_job_id: NotRequired[str | None]
    """The vendor's own job id, on ``vendor_timeout`` (the job the vendor had
    accepted when litegen stopped waiting, if it had; not re-sent) and on
    ``generation_record_failed`` (a job the vendor took that litegen could not
    record)."""


class ErrorResponse(TypedDict):
    error: ErrorDetail


class Expand(TypedDict):
    """Pixels to add to each side of the init image's canvas: the result is the
    whole canvas, with the source at (``left``, ``top``)."""

    bottom: NotRequired[int]
    """Pixels added at the bottom."""
    left: NotRequired[int]
    """Pixels added on the left."""
    right: NotRequired[int]
    """Pixels added on the right."""
    top: NotRequired[int]
    """Pixels added at the top."""


ExtendOutput = Literal["full", "added"]
"""What an ``extend`` model returns."""


FramesSetShape = Literal["always", "without_references"]
"""When a frame image sets a video's shape (``ParamSpecAspectRatio``'s
``frames_set_shape``)."""


class SettingRange(TypedDict):
    """The lowest and the highest value a setting takes, both allowed."""

    min: int
    max: int


class GatewaySettingLimits(TypedDict):
    """The range of each numeric gateway setting, named as the setting is: what
    ``PUT /v1/admin/settings`` holds it to, served so a client need not keep a
    copy. The default budgets have no upper bound, so they have none."""

    cost_markup_percent: SettingRange
    cache_ttl_seconds: SettingRange
    cache_max_items: SettingRange
    cache_max_bytes: SettingRange
    retry_max_retries: SettingRange
    retry_backoff_ms: SettingRange
    retry_max_backoff_ms: SettingRange
    vendor_timeout_seconds: SettingRange
    circuit_breaker_threshold: SettingRange
    circuit_breaker_open_for_seconds: SettingRange
    storage_access_signed_url_ttl_seconds: SettingRange
    storage_access_retention_days: SettingRange


class GatewaySettings(TypedDict):
    """Gateway-wide settings editable at runtime."""

    alert_webhook_url: NotRequired[str | None]
    """URL that is told of what needs the gateway's operator: a budget that is
    reached, a vendor that refuses the gateway's key or keeps failing, a webhook
    that no receiver takes, a store that takes no files. A Slack or a Discord
    webhook's URL works as it is."""
    cache_charge_hits: NotRequired[bool | None]
    """Whether a cache hit is charged the cached answer's price (default true).
    False makes hits free, as LiteLLM does; either way the hit's log row says
    ``cache_hit``. Overrides ``cache.charge_hits``."""
    cache_enabled: NotRequired[bool | None]
    """Whether image answers are cached. Overrides ``cache.enabled``."""
    cache_max_bytes: NotRequired[int | None]
    """About how much memory the cached answers may take on each replica, in
    bytes, 1048576 to 68719476736. Overrides ``cache.max_bytes``."""
    cache_max_items: NotRequired[int | None]
    """How many answers the cache holds, 1 to 1000000. Overrides
    ``cache.max_items``."""
    cache_ttl_seconds: NotRequired[int | None]
    """How long a cached answer lives, 1 to 604800 s. Overrides
    ``cache.default_ttl_seconds``."""
    circuit_breaker_open_for_seconds: NotRequired[int | None]
    """Seconds an open breaker stays open, 1 to 3600. Overrides
    ``circuit_breaker.open_for_seconds``."""
    circuit_breaker_threshold: NotRequired[int | None]
    """Failures in a row of one model that open its breaker, 1 to 1000.
    Overrides ``circuit_breaker.threshold``."""
    cost_markup_percent: NotRequired[float | None]
    """Percent added on top of provider cost when billing. Overrides the config
    value. Whoever lists the models reads it there, beside each one's price."""
    default_end_user_budget_duration: NotRequired[str | None]
    """Window for that default end-user budget, such as ``30d``. ``None``: it
    never resets. A PUT that leaves it out keeps it. It goes with an amount: a
    new one is refused while none is sent or stored."""
    default_end_user_max_budget_usd: NotRequired[float | None]
    """Default hard budget (USD) for an end user with no limits of its own. A
    change holds at once for every end user that follows it. Unlike most fields,
    a PUT that leaves it out keeps it. ``None`` takes it off, and the one in
    ``litegen.yaml`` holds, if that has one."""
    default_org_budget_duration: NotRequired[str | None]
    """Window for that default organization budget, such as ``30d``. ``None``:
    it never resets. A PUT that leaves it out keeps it. It goes with an amount:
    a new one is refused while none is sent or stored."""
    default_org_max_budget_usd: NotRequired[float | None]
    """Default hard budget (USD) for what an organization may use on the
    gateway's own vendor keys, while the operator set no limits for it
    (``/v1/admin/orgs/{id}/limits``). 0 leaves an organization only the models
    it has vendor keys of its own for. Not for the organization a single-tenant
    deployment runs on. A change holds at once for every organization that
    follows it. Unlike most fields, a PUT that leaves it out keeps it. ``None``
    takes it off, and the one in ``litegen.yaml`` holds, if that has one."""
    encrypt_provider_credentials: NotRequired[bool | None]
    """Encrypt the credentials inside runtime provider configs at rest (the keys
    are always encrypted): each ``extra_headers`` value, and the user info of
    ``api_base`` and of the URLs in ``options``, are stored with the config's
    encrypted keys, and the row keeps ``[redacted]`` in their place. Needs
    ``LITEGEN__SECRETS_KEY``. Off (the default), they are stored in plain text,
    as versions before 2026-11-15 read them. Unlike most fields, a PUT that
    leaves it out keeps its stored value; ``None`` or ``False`` turns it off.
    Each save of these settings stores every runtime provider config again as
    this says. Turn it on once every replica runs this version, and off before a
    rollback."""
    retry_backoff_ms: NotRequired[int | None]
    """The longest first wait before a retry, 0 to 60000 ms. Overrides
    ``retries.backoff_ms``."""
    retry_max_backoff_ms: NotRequired[int | None]
    """The longest any wait may be, up to 60000 ms. Overrides
    ``retries.max_backoff_ms``."""
    retry_max_retries: NotRequired[int | None]
    """Tries after the first for a retryable vendor error, 0 to 5. Overrides
    ``retries.max_retries``."""
    storage_access_keep_outputs: NotRequired[bool | None]
    """Whether litegen keeps a copy of each output. Overrides
    ``storage_access.keep_outputs``."""
    storage_access_mode: NotRequired[AccessMode | None]
    """How stored outputs are handed out, unless an app says otherwise.
    Overrides ``storage_access.mode`` in the config."""
    storage_access_owner_scope: NotRequired[OwnerScope | None]
    """Which keys may open a stored output. Overrides
    ``storage_access.owner_scope``."""
    storage_access_retention_days: NotRequired[int | None]
    """Days after which kept files are deleted, 0 to 36500 (0: until deleted).
    Overrides ``storage_access.retention_days``."""
    storage_access_signed_links: NotRequired[SignedLinks | None]
    """Who signs a signed link: ``store`` or ``litegen``. Overrides
    ``storage_access.signed_links``."""
    storage_access_signed_url_ttl_seconds: NotRequired[int | None]
    """How long a signed link works, 60 to 604800 seconds. Overrides
    ``storage_access.signed_url_ttl_seconds``."""
    vendor_timeout_seconds: NotRequired[int | None]
    """Seconds one vendor call may take, 5 to 3600. Overrides
    ``server.vendor_timeout_secs``."""


class GatewaySettingsView(TypedDict):
    """Response for ``GET /v1/admin/settings``: the stored overrides plus the
    values in effect."""

    settings: GatewaySettings
    """What was set here. The rest is as ``litegen.yaml`` says."""
    effective_cost_markup_percent: float
    """The markup in force, on top of the vendor's price."""
    effective_storage_access: AccessSettings
    """Who may open stored outputs for an app with no settings of its own: these
    settings, else ``storage_access`` in ``litegen.yaml``."""
    effective_cache: EffectiveCache
    """The cache in force: these settings, else ``cache`` in ``litegen.yaml``."""
    cache_entries: int
    """Answers the cache holds now (on this replica)."""
    effective_retries: EffectiveRetries
    """Retries in force: these settings, else ``retries`` in ``litegen.yaml``."""
    effective_vendor_timeout_seconds: int
    """The vendor call timeout in force, in seconds."""
    effective_circuit_breaker: EffectiveBreaker
    """The circuit breaker in force."""
    limits: GatewaySettingLimits
    """The range of each numeric setting, both ends allowed, as ``PUT
    /v1/admin/settings`` checks them: a value outside its range is a 400
    ``invalid_settings``. ``retry_max_backoff_ms`` must also be at least
    ``retry_backoff_ms``."""
    effective_default_end_user_budget: NotRequired[EffectiveBudget | None]
    """The budget of an end user with no limits of its own: these settings',
    else ``default_end_user_max_budget_usd`` in ``litegen.yaml``."""
    effective_default_org_budget: NotRequired[EffectiveBudget | None]
    """The budget of an organization the operator set no limits for: these
    settings', else ``default_org_max_budget_usd`` in ``litegen.yaml``. Null
    when nothing holds one."""


class GenerationAsset(TypedDict):
    """One stored file of a generation of any kind, as ``GET
    /v1/generations/{id}/assets`` lists it, with how long litegen keeps it
    (``files_kept_until``). ``GET /v1/generations/{id}/assets/{index}`` streams
    it with a litegen key alone, whatever the vendor's own URL did."""

    index: int
    """Position in the list; the ``{index}`` that streams this file."""
    kind: str
    """``image``, ``video``, ``mesh``, ``texture``, ``preview``, ``original`` or
    ``package``. A plain string so a client tolerates a kind added later."""
    format: str
    """Lowercase container or image format, without a dot."""
    url: str
    """Where the file is served from: absolute; litegen's own storage, or the
    vendor's link when ``kept`` is false."""
    duration_s: NotRequired[float | None]
    """Videos: length in seconds, when known."""
    expires_at: NotRequired[str | None]
    """When a signed link stops working (``docs/storage-access.md``); read the
    generation again for a fresh one. Absent on every other URL."""
    fps: NotRequired[float | None]
    """Videos: frames per second, when known."""
    has_audio: NotRequired[bool | None]
    """Whether a video carries an audio track."""
    height: NotRequired[int | None]
    kept: NotRequired[bool | None]
    """``False`` when litegen kept no copy (``keep_outputs: false``,
    docs/storage-access.md): the file is the vendor's, and the vendor deletes it
    on its own schedule. Absent when litegen kept it."""
    sha256: NotRequired[str | None]
    """Lowercase hex SHA-256 of the stored file."""
    size_bytes: NotRequired[int | None]
    width: NotRequired[int | None]


class GenerationAssetList(TypedDict):
    """``GET /v1/generations/{id}/assets``."""

    generation_id: str
    data: list[GenerationAsset]
    files_deleted_at: NotRequired[str | None]
    """When litegen deleted the files, so that no link to one opens any more
    (``files_deleted_reason`` in ``GET /v1/generations/{id}`` says why). Absent
    while they are kept."""
    files_kept_until: NotRequired[str | None]
    """Until when litegen keeps the files: it deletes them after that. Absent
    where they stay until somebody deletes them, where it kept none, and once
    they are gone."""


KeysOf = Literal["organization", "gateway"]
"""Whose vendor keys an entry of ``GET /health`` is about."""


MediaType = Literal["image", "video", "model3d"]


KeyVerdict = Literal["accepted", "refused", "unknown"]
"""What a vendor said about a key."""


KeyTrouble = Literal["not_allowed", "refused", "no_credit", "busy"]
"""What is wrong with the account that a call went out on. Where several keys
were asked, the caller hears the last of these that one of them met: the one
that passes first."""


class KeyLeftAlone(TypedDict):
    """Why a key is left alone while another will do, and for how long yet."""

    why: KeyTrouble
    for_seconds: int
    """How many seconds yet."""


class KeyHealth(TypedDict):
    """One of an entry's keys, in ``GET /health``."""

    name: str
    """Its label, or ``…`` and its last four characters."""
    key: KeyVerdict
    """What the vendor said about it, when it was asked or, refusing it, to a
    request in the last minutes."""
    no_credit: bool
    """The vendor takes it, and its account can't pay."""
    message: str
    left_alone: KeyLeftAlone | None
    """Null, unless requests go out on the provider's other keys for now, since
    the vendor turned one down on this."""


class RecentRequests(TypedDict):
    """How many requests there were lately, and how many of them failed, for
    whatever reason: a prompt the vendor refused is one too. Answers from the
    cache don't count."""

    minutes: int
    """How many minutes back they were made."""
    requests: int
    failed: int


class ProviderHealth(TypedDict):
    provider: str
    whose: KeysOf
    """Whose keys this entry is about. Where there are both, there is an entry
    for each, the ``organization``'s first."""
    modality: MediaType
    """What this entry checked: ``image``, ``video`` or ``model3d``. A provider
    that serves several has an entry for each."""
    healthy: bool
    """Whether the vendor takes one of these keys, on an account that can pay.
    It says nothing of any one model: see ``circuits`` and ``recent``."""
    key: KeyVerdict
    """What the vendor said about the key, of several the best: when it was
    asked, or, refusing it, to a request in the last minutes. ``unknown``: it
    couldn't be asked, or didn't say (an outage, a timeout, a proxy that doesn't
    route the check), so the key may well be good."""
    no_credit: bool
    """The vendor takes the key, and its account can't pay: nothing is made on
    it until somebody tops it up. The vendor says so when it is asked, or said
    so to a request in the last minutes."""
    keys: list[KeyHealth]
    """Each of these keys at the provider."""
    recent: RecentRequests | None
    """What came of the last minutes' requests that this provider was to serve
    in this modality. Null when the request log can't be read."""
    last_checked: NotRequired[str | None]
    latency_ms: NotRequired[int | None]
    """How long the vendor took to answer the check."""
    message: NotRequired[str | None]


class OpenCircuit(TypedDict):
    """What is left alone for a while because it kept failing (its circuit
    breaker is open), in ``GET /health``."""

    provider: str
    model: str | None
    """The model that is sent nothing there. Null: every one, for requests on
    the gateway's own key; an organization's own goes on being served."""
    for_seconds: int
    """How long it stays so."""


class VersionInfo(TypedDict):
    """A version of litegen, and what it was built from."""

    version: str
    commit: str
    """The commit, shortened, or "unknown" where the build wasn't told."""


class HealthResponse(TypedDict):
    """Response for ``GET /health``."""

    status: str
    """``healthy``, or ``degraded``: a provider isn't healthy, or something is
    left alone (``circuits``)."""
    providers: list[ProviderHealth]
    circuits: list[OpenCircuit]
    """What litegen sends nothing to now, on any replica that shares its Redis."""
    version: VersionInfo
    """Which litegen this replica is."""
    cache: CacheStatus


ImageBackground = Literal["transparent", "opaque"]
"""An image's background: ``transparent`` is a real alpha channel."""


class ImageEditForm(TypedDict):
    """OpenAI's form for an edit. litegen's other image fields may stand beside
    these, each by its own name."""

    model: str
    """The model, by its id: one that edits a picture (``GET
    /v1/models?supports=image_to_image``)."""
    prompt: str
    """What to make of the picture."""
    image: list[str]
    """The picture to edit: a PNG, a JPEG or a WebP. Several go as ``image[]``
    each: the first is edited, and the model looks at the others."""
    background: NotRequired[str | None]
    """``transparent``, ``opaque``, or ``auto``."""
    mask: NotRequired[str]
    """Which part of the first picture to edit: a PNG of the same size that is
    transparent there. One in black and white, as ``POST
    /v1/images/generations`` takes it, is refused."""
    n: NotRequired[int | None]
    """1: litegen makes one picture a request."""
    output_format: NotRequired[str | None]
    """``png``, ``webp`` or ``jpeg``, by the model."""
    quality: NotRequired[str | None]
    """How much work goes into the picture: one of the model's
    ``params.quality``, or ``auto``."""
    response_format: NotRequired[str | None]
    """What the answer holds of the picture: ``url`` or ``b64_json``."""
    size: NotRequired[str | None]
    """Width and height in pixels, as ``1024x1024``. ``auto``, or none, leaves
    it to the model."""
    user: NotRequired[str | None]
    """Your own customer, as OpenAI has it. litegen keeps to budgets and blocks
    by the header ``X-Litegen-End-User``."""


@final
class ImageGenerationAccepted(TypedDict):
    """The answer to an image request that won't wait for its job (``Prefer:
    respond-async``, or a ``wait`` the job outlasted): litegen delivers the
    image to the generation when the vendor finishes (docs/async-images.md)."""

    id: str
    """The generation: ``GET /v1/generations/{id}`` serves its image once done."""
    object: str
    """Always ``image.generation``."""
    status: str
    """``processing``."""
    model: str
    created: int
    """Unix seconds."""


class LayoutBox(TypedDict):
    """Where a layout box sits, as fractions of the canvas (0 to 1, top-left
    origin): the output's size may not be known yet."""

    x: float
    """Its left edge."""
    y: float
    """Its top edge."""
    w: float
    """Its width."""
    h: float
    """Its height."""


LayoutKind = Literal["object", "text"]
"""What a layout box holds."""


class LayoutItem(TypedDict):
    """One box of a text-to-image layout. Boxes guide the layout; no vendor
    clips to them."""

    box: LayoutBox
    """Where on the canvas, in fractions of it: 0 to 1, from its top left."""
    kind: LayoutKind
    """What it holds: an ``object``, or ``text`` to render. The model says which
    it lays out (``layout_kinds``)."""
    prompt: NotRequired[str | None]
    """What goes there: required for an ``object`` box."""
    text: NotRequired[str | None]
    """The words to render: required for a ``text`` box."""


ImageOutputFormat = Literal["png", "webp", "jpeg"]
"""An image container litegen asks a vendor for."""


class Region(TypedDict):
    """A rectangle of an image, in its pixels: top-left origin, ends exclusive
    (it covers ``x..x+w`` by ``y..y+h``). Named keys, never arrays: vendors
    disagree on axis order."""

    x: int
    """Its left edge."""
    y: int
    """Its top edge."""
    w: int
    """Its width, at least 1."""
    h: int
    """Its height, at least 1."""


ImageResponseFormat = Literal["url", "b64_json"]
"""What an image answer holds (``response_format``)."""


class ImageGenerateParams(TypedDict, total=False):
    model: Required[str]
    """The model's id, as ``GET /v1/models`` lists it:
    ``openai/gpt-image-2.6-flare``."""
    extra: dict[str, Any]
    """Vendor fields with no canonical param, sent to the vendor as given: only
    the keys in the model's ``extra_allowlist`` (``GET /v1/models/{id}``), each
    of the type its ``extra_params`` entry gives, when it has one (a wrong value
    is refused in either mode, with ``param: "extra.<key>"``). Strict mode
    refuses any other key (``extra_key_unsupported``); ``strict: false`` drops
    it and names it in ``X-Litegen-Dropped-Params``. Where a job's result is
    sent or stored, and whether the vendor publishes it, are litegen's: it polls
    every job and fires your key's webhook. At most 64 KiB as JSON."""
    metadata: dict[str, str] | None
    """Your own labels for the job: a map of string values, keys of letters,
    digits, ``_``, ``.`` and ``-``, at most 1 KB as JSON. Sent back as
    ``metadata`` on the answers to this request and its polls, kept on the
    generation as ``metadata.request.metadata`` (in ``GET /v1/generations/{id}``
    and in the key's webhook), and filters ``GET /v1/logs`` and ``GET
    /v1/stats`` as ``metadata.<key>=<value>``."""
    negative_prompt: str | None
    """What to keep out of the result, in words, on a model that takes it."""
    prompt: str
    """What to make, in words. Whether a model needs a prompt is its
    ``prompt.required`` in ``GET /v1/models/{id}``: one left out is the same as
    ``""``, which an image-to-3D model with no prompt field (TRELLIS, Hunyuan3D
    v2) accepts and a text model answers with ``prompt_required``."""
    reference_images: list[ReferenceImage]
    """Images the model works from: one to edit, a mask, a style, the first
    frame of a clip. How many it takes, and in which roles, is its
    ``ref_inputs`` in ``GET /v1/models/{id}``."""
    seed: int | None
    """A number to start from, on a model that takes one: the same request with
    the same seed gives a like result."""
    strict: bool
    """``True`` (the default) refuses a field the request has no such name for,
    and a param the model does not take, with ``param_unsupported``; ``False``
    drops both and names them in ``X-Litegen-Dropped-Params``. A field inside
    one of the request's objects is named by its path, such as
    ``reference_images[0].weight``. A bad value for a param the model does take
    is refused either way. A top-level field the model passes through (its
    ``extra_allowlist`` in ``GET /v1/models/{id}``, such as OpenAI's ``user``)
    is sent on as if it were in ``extra``, in both modes."""
    aspect_ratio: str | None
    """Width to height, ``16:9``: one of the model's ``params.aspect_ratio``
    values."""
    background: ImageBackground | None
    """``transparent`` for a real alpha channel where the model supports it
    (``supports_transparent_background``); needs ``png`` or ``webp``."""
    directions: int | None
    """A character in 4 or 8 facings, one labelled image each."""
    expand: Expand | None
    """Grow the init image's canvas by this many pixels a side; the model's
    ``expand`` spec says how much and whether it only centres."""
    feather_px: int | None
    """With ``preserve_unmasked``: blend from the init at the edit area's edge
    to the vendor's pixels this many pixels inside it (0, a hard edge, by
    default; at most 256)."""
    guidance_scale: float | None
    """How closely to follow the prompt, within the model's range: higher is
    closer."""
    layout: list[LayoutItem] | None
    """Boxes for a text-to-image canvas: objects and words placed by fractions
    of the canvas."""
    mask_grow_px: int | None
    """Grow the edit area outward by this many pixels: the vendor's own setting
    where it has one (sent explicitly, even as 0), else litegen dilates the mask
    itself. Default 0."""
    mask_prompt: str | None
    """The area an edit replaces, named in text rather than drawn as a mask."""
    output_format: ImageOutputFormat | None
    """The image container to return: one of the model's
    ``capabilities.output_formats``. Omitted means the vendor's default."""
    palette: list[str] | None
    """Colours as ``#rrggbb``: every pixel one of them on a model whose palette
    is forced, a hint elsewhere."""
    preserve_unmasked: bool | None
    """Paste the init image's pixels back outside the edit area, so they come
    back byte-identical from any vendor. Needs a mask or a region, a lossless
    container and an output the init's size."""
    quality: str | None
    """One of the model's ``params.quality`` values, such as ``high``. The price
    often goes by it."""
    region: Region | None
    """Edit only this rectangle of the ``init`` image. A box-native model
    receives it as its own box; a mask-only one receives it drawn as the mask.
    With a ``mask`` too, the edit area is where they overlap."""
    resolution: str | None
    """The output tier, on a model that has tiers: one of its
    ``params.resolution`` values, on one scale for every vendor (``0.5K``,
    ``0.75K``, ``1K``, ``1.5K``, ``2K``, ``4K``, about that many thousand pixels
    a side; FLUX 3 Image adds ``match_input``, an edit at its reference's size).
    An exact ``size`` wins where a model takes both."""
    response_format: ImageResponseFormat
    """What the answer's images hold. ``url`` (the default): a link to the kept
    file, with its bytes in ``b64_json`` beside it when litegen has no object
    storage to answer from; a request that keeps nothing has no link, and gets
    ``b64_json`` alone. ``b64_json``: the bytes, and the link too where object
    storage holds the image."""
    size: str | None
    """Width by height in pixels, ``1024x1024``, as the model's ``params.size``
    allows. ``auto``, which OpenAI's clients send, is the same as none."""
    steps: int | None
    """How many denoising steps to take, within the model's range. More take
    longer."""
    strength: float | None
    """How far to go from the ``init`` image, within the model's range: near 0
    keeps it, near 1 makes it anew."""
    style: str | None
    """One of the model's ``params.style`` values."""
    views: list[ImageView] | None
    """The views a ``multiview`` model makes, one image each, in this order.
    Omitted means the model's default set."""


class ImageResult(TypedDict):
    """A single generated image in the response."""

    index: int
    """Index in the batch."""
    b64_json: NotRequired[str | None]
    """The image itself, base64-encoded: always with ``response_format:
    b64_json``, and with ``url`` too when litegen has no object storage, or
    couldn't record the image yet: the URL works as soon as it has."""
    content_type: NotRequired[str]
    """Content type of the image (e.g. "image/png")."""
    direction: NotRequired[str | None]
    """The facing this image shows, from a ``directions`` request: ``south``
    (towards the viewer), ``south-east``, ``east``, …"""
    expires_at: NotRequired[str | None]
    """When a signed link stops working (``docs/storage-access.md``); read the
    generation again for a fresh one. Absent on every other URL."""
    height: NotRequired[int | None]
    revised_prompt: NotRequired[str | None]
    """Revised prompt (if provider modified the prompt, e.g. DALL-E 3)."""
    url: NotRequired[str | None]
    """Where the image is kept: always with ``response_format: url``, unless the
    request keeps nothing; otherwise when object storage holds it."""
    view: NotRequired[ImageView | None]
    """The view this image shows, from a ``multiview`` model."""
    width: NotRequired[int | None]
    """The image's size in pixels, read from its bytes."""
    yaw_deg: NotRequired[float | None]
    """The camera's yaw for ``view``, in degrees (see ``ImageView``)."""


class UsageInfo(TypedDict):
    """Cost / usage information for a generation."""

    cost_usd: float
    """What the request was charged, in USD: the price of its model for what it
    asked, and the gateway's markup. A quote's ``total_cost_usd``."""
    tokens: int
    """Internal token cost."""
    cost_source: CostSource
    """``estimated``: from the model's price rules, as every charge is."""


class ImageGenerationResponse(TypedDict):
    """Response for an image generation request. Follows OpenAI's images
    response format for compatibility."""

    created: int
    """Unix timestamp of when the request was created."""
    data: list[ImageResult]
    """Array of generated images."""
    model: str
    """The model that was used."""
    provider: str
    """The provider that handled the request."""
    id: str
    """Unique request ID for tracking."""
    files_kept_until: NotRequired[str | None]
    """Until when litegen keeps the files: it deletes them after that. Absent
    where they stay until somebody deletes them, where it kept none, and once
    they are gone."""
    metadata: NotRequired[dict[str, str] | None]
    """The request's ``metadata``, as sent."""
    usage: NotRequired[UsageInfo | None]
    """Cost information."""


class ImageGenerationState(TypedDict):
    """An image generation as it stands (``GET /v1/images/{id}``): what its call
    answers, and how far it has come."""

    id: str
    status: GenerationStatus
    model: str
    provider: str
    """The provider that took it."""
    data: list[ImageResult]
    """The images, once it is ``completed``: each by the URL of the file litegen
    kept, and never inline. Which ``view`` or ``direction`` one shows is in the
    call's own answer alone. Empty until then, and for good where nothing was
    kept or the files were deleted."""
    progress: int
    """0 to 100. Vendors mostly say no more than that a job runs, which is 50."""
    created: int
    """Unix seconds when it was asked for."""
    error: NotRequired[str | None]
    """Why it failed, when it did."""
    files_deleted_at: NotRequired[str | None]
    """When litegen deleted the files, so that no link to one opens any more
    (``files_deleted_reason`` in ``GET /v1/generations/{id}`` says why). Absent
    while they are kept."""
    files_kept_until: NotRequired[str | None]
    """Until when litegen keeps the files: it deletes them after that. Absent
    where they stay until somebody deletes them, where it kept none, and once
    they are gone."""
    metadata: NotRequired[dict[str, str] | None]
    """The request's ``metadata``, as sent."""
    usage: NotRequired[UsageInfo | None]
    """What was charged: 0 once a generation that failed or was cancelled has
    been refunded."""


class SegmentationPoint(TypedDict):
    """A spot on the object (``label: 1``, the default) or one to leave out of
    it (``label: 0``)."""

    x: int
    """Pixels from the left."""
    y: int
    """Pixels from the top."""
    type: Literal["point"]
    label: NotRequired[int]
    """1 for a spot on the object, 0 for one to leave out of it."""


class SegmentationBox(TypedDict):
    """A box around the object; ends exclusive, as ``Region``."""

    x: int
    """Its left edge."""
    y: int
    """Its top edge."""
    w: int
    """Its width, at least 1."""
    h: int
    """Its height, at least 1."""
    type: Literal["box"]


class SegmentationText(TypedDict):
    """What to select, named."""

    text: str
    """Its name: ``the red car``, say."""
    type: Literal["text"]


SegmentationPrompt = SegmentationPoint | SegmentationBox | SegmentationText
"""One thing to select, in the image's pixels (top-left origin). Point and box
prompts together select ONE object; a text prompt selects every instance of what
it names and cannot be mixed with them."""


class ImageSegmentParams(TypedDict, total=False):
    """``POST /v1/images/segmentations``. Answered at once."""

    model: Required[str]
    """A model whose ``task`` is ``segment``."""
    image: str
    """The image: base64, or a ``data:`` URI. PNG, JPEG, WebP or GIF."""
    prompts: list[SegmentationPrompt]
    """What to select. Point and box prompts together select one object; a text
    prompt selects every instance of what it names."""
    metadata: dict[str, str] | None
    """Your own labels for the call, as on a generation."""
    strict: bool
    """``True`` (the default) refuses a field the request has no such name for
    (``prompt`` for ``prompts``, say) with ``param_unsupported``; ``False``
    drops it and names it in ``X-Litegen-Dropped-Params``."""


class SegmentationMask(TypedDict):
    """One selected object."""

    png_base64: str
    """A grayscale PNG the size of the image: white (255) where selected, black
    (0) elsewhere."""
    score: float | None
    """The vendor's confidence, 0–1; null when it gives none."""
    box: Region
    """The smallest box around the white pixels, measured by litegen."""


class ImageSegmentationResponse(TypedDict):
    """What the prompts selected."""

    id: str
    """Unique request ID for tracking."""
    created: int
    """Unix timestamp of when the request was created."""
    model: str
    provider: str
    masks: list[SegmentationMask]
    """One per object selected, best score first. Empty when nothing was found."""
    metadata: NotRequired[dict[str, str] | None]
    """The request's ``metadata``, as sent."""
    usage: NotRequired[UsageInfo | None]


class ImportProviderKeysRequest(TypedDict):
    """Request body for ``POST /v1/admin/providers/import-keys``."""

    check: NotRequired[bool]
    """Show each key to its vendor first, on a dry run too, with a request that
    costs nothing, and don't store one the vendor refuses. A vendor that can't
    be asked stops nothing. Default: true."""
    dry_run: NotRequired[bool]
    """Say what an import would do, and store nothing."""
    file: NotRequired[str | None]
    """The file to read, on the server's own disk: one the operator listed in
    ``provider_key_files``, or one in a directory listed there. Leave it out
    when only one file is listed."""
    overwrite: NotRequired[bool]
    """Replace a different key that is already stored. Default: keep it."""
    providers: NotRequired[list[str] | None]
    """Import only these providers' keys. Default: every provider the file has a
    key for."""
    variables: NotRequired[dict[str, str]]
    """Whose key a variable of the file holds, when its name doesn't say:
    ``{"MY_IMAGE_KEY": "fal"}``, or ``"bedrock.key_id"`` and
    ``"bedrock.key_secret"`` for a key pair."""


ProviderKeyImportStatus = Literal["imported", "replaced", "unchanged", "kept", "incomplete", "refused"]
"""What an import did, or on a dry run would do, with one provider's key."""


class VendorKeyCheck(TypedDict):
    """What a vendor said about a key, asked with a request that costs nothing."""

    verdict: KeyVerdict
    no_credit: bool
    """The vendor takes the key, and its account can't pay: nothing is made on
    it until somebody tops it up."""
    message: str
    """One sentence, with the vendor's own words where it gave any. Never a key."""


class ImportedProviderKey(TypedDict):
    """One provider's outcome in an import. Never its key."""

    provider: str
    status: ProviderKeyImportStatus
    variables: list[str]
    """The file's variables it was read from."""
    detail: NotRequired[str | None]
    key_hint: NotRequired[str | None]
    """Last 4 characters of the file's key, e.g. ``…a1b2``."""
    vendor: NotRequired[VendorKeyCheck | None]
    """What the vendor said about the file's key; absent when it wasn't asked
    (``check: false``, or an incomplete credential)."""


class ImportProviderKeysResponse(TypedDict):
    """Response for ``POST /v1/admin/providers/import-keys``. It holds no key."""

    file: str
    """The file read, symlinks resolved."""
    dry_run: bool
    data: list[ImportedProviderKey]
    """Each provider the file has a key for, by name."""
    unmatched: list[str]
    """Variables whose name mentions a provider without being one litegen knows.
    Say whose they are in ``variables`` to import them."""
    other_variables: int
    """How many other variables the file has; their names aren't shown."""
    unreadable_lines: int
    """Lines that couldn't be read as a variable."""
    warnings: list[str]


InPlaceMode = Literal["litegen", "native"]
"""Who keeps a clip in place."""


class InvitationView(TypedDict):
    email: str
    role: str
    expires_at: str
    org_name: str | None
    """The organization it is to."""
    invited_by: str | None
    """The address of whoever sent it. Null when it was made with the master
    key."""


class InviteRequest(TypedDict):
    email: str
    """Whom to invite, by e-mail address."""
    role: Role
    """Their role in the organization, which must be below your own."""


class InviteResponse(TypedDict):
    """A new invitation. Its ``token`` and ``invite_url`` are shown only in this
    answer: litegen sends no email, so give one of them to the invitee."""

    id: str
    email: str
    role: str
    org_id: str
    """The organization the invitee joins on accepting."""
    expires_at: str
    token: str
    """Accepts the invitation once, until ``expires_at`` (``POST
    /v1/auth/invitations/{token}/accept``): whoever holds it joins the org as
    ``role``, so give it only to the invitee."""
    invite_url: str | None
    """The dashboard's page that accepts it: ``/invite/{token}`` on the origin
    of ``server.public_base_url``; null when it isn't set: build it from
    ``token`` on the dashboard's origin."""


class KeyActiveResponse(TypedDict):
    """Response for key block/unblock."""

    id: str
    is_active: bool


class KeyAllowance(TypedDict):
    """What a key was given itself, beside the limits set for it."""

    tokens_used: float
    """What it has spent, in USD, and what its running requests may come to."""
    rpm_limit: NotRequired[int | None]
    """Requests a minute. Null: any number."""
    token_quota: NotRequired[float | None]
    """What it may spend in all its life, in USD. Null: any amount."""


class WhereItActs(TypedDict):
    """An organization or an application, and what it is called."""

    id: str
    name: str | None
    """Null when it was deleted a moment ago."""


class KeyIdentity(TypedDict):
    """Who a key is, and what it may do."""

    id: str | None
    """Null for the master key, which is no issued key."""
    name: str | None
    scopes: list[str]
    """What it holds of ``generate``, ``read`` and ``admin``: what it was given,
    as far as the role of whoever it belongs to lets it."""
    org: WhereItActs | None
    """The organization it acts in. Null for a hosted gateway's master key,
    which acts in none."""
    app: WhereItActs | None
    """The application it acts in."""
    permissions: list[str]
    """What it may do, in the words ``GET /v1/auth/me`` has for a person:
    ``org:read`` for the logs, the spend and the limits, ``generation:create``,
    ``key:write:any``… Without ``generation:read:any`` it finds only the
    requests and generations of whoever it belongs to. What only a signed-in
    person may do isn't among them."""
    operator: bool
    """Whether it runs the gateway (``/v1/admin/…``): the master key does, and
    in single-tenant mode a key of the deployment's organization with ``admin``."""


class LatencyPercentiles(TypedDict):
    """Latency percentiles for the last N minutes."""

    p50_ms: float
    """Half of the requests took no longer than this."""
    p95_ms: float
    """95 of 100 took no longer than this."""
    p99_ms: float
    """99 of 100 took no longer than this."""
    sample_count: int
    """How many requests that comes from."""
    window_minutes: int
    """How many minutes back they were made."""


class LimitsListResponse(TypedDict):
    """Response for ``GET /v1/limits`` (a page, newest first) and ``GET
    /v1/limits/me`` (every row that applies to the caller, on one page, and what
    limits it beside them)."""

    data: list[EntityLimits]
    total: int
    """Rows on every page together."""
    page: int
    per_page: int
    total_pages: int
    key: NotRequired[KeyAllowance | None]
    """``GET /v1/limits/me`` alone: what the key that asks was given itself.
    Absent for anybody else, the master key included."""
    models_restricted_by: NotRequired[list[EntityType] | None]
    """``GET /v1/limits/me`` alone: who lets the caller generate with some
    models only, beside the ``allowed_models`` of a row: ``org``, ``app`` or
    both. Empty when neither does. ``GET /v1/models`` lists the models that are
    left."""


class LinksRevoked(TypedDict):
    """What a revocation answers: litegen's links issued before ``revoked_at``
    no longer work. A bucket's own presigned links aren't litegen's: they work
    until they expire."""

    revoked_at: str


class ListedApplication(Application):
    """An application as a list has it."""

    left_out: NotRequired[list[str]]
    """``name`` or ``slug``, where it has more than 256 characters: it is cut
    here, and ends in ``…``. Absent when neither is."""


class LivenessResponse(TypedDict):
    """Response for ``GET /health/live``."""

    status: str


class LoginRequest(TypedDict):
    email: str
    password: str


class Suspension(TypedDict):
    """That the gateway's operator suspended an organization. It goes on reading
    and downloading what it has, and its running jobs finish; it makes and
    changes nothing (403 ``org_suspended``)."""

    at: str
    """Since when."""
    reason: NotRequired[str | None]
    """Why, in the operator's words to its people. Null when they gave none."""


class MeOrg(TypedDict):
    """One organization the person belongs to."""

    id: str
    name: str
    role: str
    """The person's role in this organization: ``owner``, ``admin``, ``member``
    or ``viewer``."""
    permissions: list[str]
    """The permissions this role holds acting in this organization, as the
    server checks them on every request (e.g. ``org:write``,
    ``generation:create``), for a client to offer only what will work. The
    deployment's own permissions (``system:config``, ``cache:clear``,
    ``user:read:any``, ``user:write:any``, ``user:delete:any``,
    ``system:transfer_owner``) are listed only for the default org of a
    single-tenant deployment, and in hosted mode never. A sign-in through OAuth
    is also held to its scopes."""
    outranks: list[str]
    """The roles this person may act on here: change a member who has one, give
    one, remove a member who has one, or invite to one. An Owner: ``admin``,
    ``member`` and ``viewer``. An Admin: ``member`` and ``viewer``. Anyone else,
    none."""
    suspended: NotRequired[Suspension | None]
    """Null unless the gateway's operator suspended this organization: then it
    reads what it has, and what would make or change something is refused (403
    ``org_suspended``), whatever ``permissions`` says."""


class MeUser(TypedDict):
    """The signed-in account."""

    id: str
    email: str
    role: str
    """The account's own role. What the person may do in an organization is
    their role there: ``orgs[].role`` and ``orgs[].permissions``."""


class MeResponse(TypedDict):
    """``GET /v1/auth/me``: the signed-in person, the organizations they belong
    to with their role and permissions in each, and where this request acts."""

    user: MeUser
    orgs: list[MeOrg]
    """The organizations the person belongs to, the oldest first: 1,000 of them
    at most, and ``GET /v1/orgs`` lists the others. A sign-in through OAuth
    lists only the one its grant is for."""
    active_org: str | None
    """The organization this request acts in (``X-Litegen-Org-Id``, else the
    person's first; an OAuth sign-in's own). Null when there is none."""
    active_app: str | None
    """The app this request acts in (``X-Litegen-App-Id``, else the
    organization's first; an OAuth sign-in's own). Null when there is none."""


class MemberChanged(TypedDict):
    """A member's role was changed."""

    ok: bool


class MemberView(TypedDict):
    org_id: str
    user_id: str
    email: str
    role: str
    created_at: str
    left_out: NotRequired[list[str]]
    """``email``, when it has more than 256 characters and is cut here. Absent
    otherwise."""


Model3dAnimationPreset = Literal["idle", "walk", "run", "jump", "fall", "attack_melee", "attack_ranged", "cast", "hurt", "death", "crouch", "climb", "turn"]
"""The canonical animation presets (``animations[].preset``). A model maps the
ones it plays onto its own preset ids; a request may name either."""


Model3dAssetKind = Literal["mesh", "texture", "preview", "original", "package"]
"""What a ``Model3dAsset`` is."""


class SceneMaterial(TypedDict):
    maps: list[str]
    """``base_color``, ``metallic_roughness``, ``normal``, ``occlusion``,
    ``emissive``, and the layer maps ``clearcoat``, ``clearcoat_roughness``,
    ``clearcoat_normal``, ``transmission``, ``volume_thickness``, ``specular``,
    ``specular_color``, ``sheen_color``, ``sheen_roughness``, ``iridescence``,
    ``iridescence_thickness``, ``anisotropy``."""
    name: NotRequired[str | None]


class SceneAnimation(TypedDict):
    name: str
    duration_s: float
    """Measured from the keys."""
    in_place: bool
    """Measured: the root ends within 1 cm of where it started, horizontally."""
    root_travel_m: list[float]
    """The root's world displacement, first key to last, in metres."""
    in_place_by: NotRequired[str | None]
    """``vendor`` (arrived in place), ``litegen`` (litegen removed the root's
    horizontal travel), or absent when not in place."""
    loop_requested: NotRequired[bool | None]
    """Whether the request asked for a loop (a hint; glTF has no loop flag)."""


class SceneBounds(TypedDict):
    min: list[float]
    max: list[float]


class ScenePart(TypedDict):
    """One part of a segmented mesh, measured by litegen."""

    name: str
    node: int
    """The part's node: its index in the delivered glTF's ``nodes``."""
    triangle_count: int
    bounds: NotRequired[SceneBounds | None]
    """World-space bounds at rest, in metres."""


class SceneSkin(TypedDict):
    joint_count: int
    bind_pose: str
    """``t``, ``a`` or ``unknown``, from the upper-arm angle at rest."""
    joints: list[str]
    """Joint names, unique, in skin order."""
    humanoid: NotRequired[dict[str, str] | None]
    """VRM 1.0 humanoid bone → joint name, for a rig litegen recognises;
    ``None`` for one it does not (never a guess)."""
    root: NotRequired[str | None]
    skeleton: NotRequired[str | None]
    """``humanoid`` when a known naming scheme matched, else what the request
    asked the rig to be, else absent."""


class SceneManifest(TypedDict):
    """What litegen measured in a delivered mesh. Every delivered mesh is in
    glTF's conventions: metres, +Y up, the subject facing +Z with its right side
    at −X."""

    units: str
    """Always ``m``."""
    up: str
    """Always ``+y``."""
    front: str
    """``+z``, or ``unverified`` when the model's orientation has not been
    proven (litegen never reports a guess)."""
    oriented_by: str
    """``vendor`` (it arrived so) or ``litegen`` (litegen turned it)."""
    vertex_count: int
    triangle_count: int
    uv_sets: int
    vertex_colors: bool
    materials: list[SceneMaterial]
    animations: list[SceneAnimation]
    extensions_used: list[str]
    """glTF extensions the file uses (none is ever required)."""
    bounds: NotRequired[SceneBounds | None]
    """World-space bounds at rest, in metres."""
    notes: NotRequired[list[str]]
    """What delivery could not keep or do for this file: a texture litegen could
    not decode, a joint naming the rig could not take, what this container
    cannot hold of the scene. Empty when nothing was lost."""
    parts: NotRequired[list[ScenePart] | None]
    """A ``segment`` model's parts: one glTF node each, named with the vendor's
    label or ``part_<n>``. Absent on every other model's mesh."""
    skin: NotRequired[SceneSkin | None]


class Model3dAsset(TypedDict):
    """One file produced by a 3D generation, re-hosted on litegen storage (the
    app's own bucket when it configured one).

    A ``completed`` generation carries one ``mesh`` asset for every format in
    its ``output_formats`` — never fewer; a missing one fails the generation
    instead — plus whatever textures and previews the vendor returned, and, when
    the request set ``output_packages``, a ``package`` asset (a zip) for each of
    those formats that is a file and its sidecars, after every other asset."""

    kind: Model3dAssetKind
    url: str
    """Always absolute: a root-relative path is indistinguishable from an outage
    to a client fetching it from a worker. Meshes live at
    ``…/{generation_id}/model.{format}``, packages at
    ``…/{generation_id}/package_{format}.zip``."""
    format: str
    """Lowercase container without a dot. Meshes use the ``Model3dFormat``
    vocabulary; textures and previews their image format (``png``, ``jpg``,
    ``webp``). A plain string so a client tolerates a format added later."""
    expires_at: NotRequired[str | None]
    """When a signed link stops working (``docs/storage-access.md``); read the
    generation again for a fresh one. Absent on every other URL."""
    height: NotRequired[int | None]
    """Pixel height, on textures and previews whose vendor reports it."""
    kept: NotRequired[bool | None]
    """``False`` when litegen kept no copy (``keep_outputs: false``): the file
    is the vendor's own, unconverted, and the vendor deletes it on its own
    schedule. Absent when litegen kept it."""
    polycount: NotRequired[int | None]
    """Triangle count, on meshes whose vendor reports one. A container litegen
    derived carries its source's count — conversion keeps every triangle."""
    scene: NotRequired[SceneManifest | None]
    """On meshes and packages: what litegen's own reader found in this very file
    (a package's container read with its sidecars). Never the vendor's claims."""
    sha256: NotRequired[str | None]
    """Lowercase hex SHA-256 of the stored file."""
    size_bytes: NotRequired[int | None]
    """Size of the file in bytes: the stored file's, or for a file litegen
    didn't keep (``kept: false``) the size the vendor's host reported when
    litegen checked its link."""
    width: NotRequired[int | None]
    """Pixel width, on textures and previews whose vendor reports it."""


Model3dFormat = Literal["glb", "gltf", "obj", "stl", "ply", "fbx", "usdz", "usda", "usdc", "3mf", "dae"]
"""Every mesh container a 3D request may name in ``output_formats``.

The closed vocabulary across all of litegen's 3D models. Which subset one model
can deliver is per model: ``GET /v1/models/{id}`` lists it under
``params.output_formats.enum_values``, and anything outside it is refused with
``param_enum_mismatch`` before any vendor is called.

A container reaches a caller one of two ways. Either litegen derives it locally
from whatever readable container the vendor emitted — the set
``proxy::model3d_convert::derivable_formats`` returns, served per model as
``params.output_formats.derivable_values`` — and any number of those cost one
vendor job together; or the vendor emits it itself, one job each. Which is which
grows with ``litegen-core/src/mesh/``, so this list is deliberately a superset
of every container any vendor or the converter produces.

Requests carry these as plain, case-insensitive strings — validation, not
deserialisation, owns the error, so it can name what IS deliverable. This type
pins the vocabulary for OpenAPI and for the catalog loader."""


class Model3dConvertFormats(TypedDict):
    """What the converter can do, for a client to check before uploading."""

    formats: list[Model3dFormat]
    """Containers accepted as both ``from`` and ``to``. Every pair converts, in
    both directions. Today every ``Model3dFormat``; it follows litegen's
    converter, so read it rather than hardcoding it."""
    max_input_bytes: int
    """Largest request body accepted, in bytes. Larger bodies get ``413``. Less
    than 128 MiB where litegen runs with little memory."""


Model3dDaeMorphs = Literal["bake", "keep"]
"""How a Collada (``dae``) file litegen writes stores a mesh's morph targets
(``dae_morphs``). Collada's morph controllers are read by only some tools, so
the caller chooses."""


Model3dFbxColorSpace = Literal["srgb", "linear"]
"""How a delivered or read FBX stores its material and light colours
(``fbx_color_space``). FBX does not say, and the tools that read it disagree."""


Model3dFbxEncoding = Literal["binary", "ascii"]
"""How an ``fbx`` litegen writes is spelled (``fbx_encoding``). Either holds the
same scene."""


Model3dFormatSource = Literal["native", "glb"]
"""Where a delivered ``fbx`` or ``usdz`` comes from (``format_source``)."""


Model3dLightUnits = Literal["photometric", "blender"]
"""How a delivered or read FBX or USD stores its light strengths
(``fbx_light_units``, ``usd_light_units``). Neither format says which units it
uses, and Blender reads them in its own units rather than glTF's photometric
ones."""


Model3dJointNaming = Literal["vendor", "vrm", "mixamo", "unity", "unreal"]
"""The joint names a rig is delivered with (``joint_naming``)."""


Model3dKtx2Textures = Literal["png", "keep"]
"""What delivery does with a KTX2 (Basis Universal) texture (``ktx2_textures``)."""


Model3dSkeleton = Literal["humanoid", "quadruped", "hexapod", "octopod", "avian", "serpentine", "aquatic", "other"]
"""The skeleton a rig is built for (``skeleton``): Tripo's ``rig_type`` values,
with its ``biped`` named ``humanoid``."""


SourceKind = Literal["generation", "url", "base64", "upload"]
"""How a ``SourceRef``'s ``value`` is to be read."""


SourceFormat = Literal["glb", "gltf", "obj", "stl", "ply", "fbx", "usdz", "usda", "usdc", "3mf", "dae", "mp4", "mov", "webm", "gif"]
"""A source file's container: any mesh format, or a clip's. The model says which
it takes (``params.source_model``, ``params.source_video``)."""


class SourceRef(TypedDict):
    """Where an operation's input comes from: a stored litegen generation, or a
    file of your own (an upload, a URL or its bytes)."""

    type: SourceKind
    """How ``value`` is to be read."""
    value: str
    """The generation id, the upload id, the URL, or the base64 bytes (a
    ``data:`` URI prefix is allowed). A URL has at most 8,192 characters."""
    format: NotRequired[SourceFormat | None]
    """The container: a clip's (``mp4``) or a mesh's (``glb``). Required for
    ``upload``, ``url`` and ``base64``; a generation's is known. A mesh of
    several files (an OBJ with its ``.mtl`` and textures, a ``.gltf`` with its
    ``.bin``) comes as one zip of them, under the mesh's own container."""


Model3dSymmetry = Literal["off", "auto", "on"]
"""Symmetry handling a 3D request may ask for (``symmetry``)."""


Model3dTopology = Literal["triangle", "quad"]
"""Face topology a 3D request may ask for (``topology``)."""


Model3dUsdClips = Literal["all", "first"]
"""Which animation clips a USD file litegen writes holds (``usd_clips``). USD
has one timeline, so a scene with several clips keeps them as alternatives or
keeps the first."""


Model3dUsdzRoot = Literal["usda", "usdc"]
"""What the root layer of a ``usdz`` litegen writes is (``usdz_root``). Both
pass ``usdchecker --arkit``, and every USD reader opens either, so the caller
chooses."""


class Model3dGenerateParams(TypedDict, total=False):
    """Request body for ``POST /v1/models3d/generations`` and ``POST
    /v1/models3d/cost``.

    The mode is inferred, never passed: no ``reference_images`` is text-to-3D,
    an ``init`` image is image-to-3D, and ``view-*`` images are multiview-to-3D.

    Every 3D param is optional and model-dependent; ``GET /v1/models/{id}`` →
    ``params`` says which a model takes. One it does not take is refused with
    ``param_unsupported`` when ``strict`` is true (the default), and dropped —
    and named in the ``X-Litegen-Dropped-Params`` response header — when
    ``strict`` is false. A supported param with a bad VALUE is refused in both
    modes."""

    model: Required[str]
    """The model's id, as ``GET /v1/models`` lists it:
    ``openai/gpt-image-2.6-flare``."""
    extra: dict[str, Any]
    """Vendor fields with no canonical param, sent to the vendor as given: only
    the keys in the model's ``extra_allowlist`` (``GET /v1/models/{id}``), each
    of the type its ``extra_params`` entry gives, when it has one (a wrong value
    is refused in either mode, with ``param: "extra.<key>"``). Strict mode
    refuses any other key (``extra_key_unsupported``); ``strict: false`` drops
    it and names it in ``X-Litegen-Dropped-Params``. Where a job's result is
    sent or stored, and whether the vendor publishes it, are litegen's: it polls
    every job and fires your key's webhook. At most 64 KiB as JSON."""
    metadata: dict[str, str] | None
    """Your own labels for the job: a map of string values, keys of letters,
    digits, ``_``, ``.`` and ``-``, at most 1 KB as JSON. Sent back as
    ``metadata`` on the answers to this request and its polls, kept on the
    generation as ``metadata.request.metadata`` (in ``GET /v1/generations/{id}``
    and in the key's webhook), and filters ``GET /v1/logs`` and ``GET
    /v1/stats`` as ``metadata.<key>=<value>``."""
    negative_prompt: str | None
    """What to keep out of the result, in words, on a model that takes it."""
    prompt: str
    """What to make, in words. Whether a model needs a prompt is its
    ``prompt.required`` in ``GET /v1/models/{id}``: one left out is the same as
    ``""``, which an image-to-3D model with no prompt field (TRELLIS, Hunyuan3D
    v2) accepts and a text model answers with ``prompt_required``."""
    reference_images: list[ReferenceImage]
    """Images the model works from: one to edit, a mask, a style, the first
    frame of a clip. How many it takes, and in which roles, is its
    ``ref_inputs`` in ``GET /v1/models/{id}``."""
    seed: int | None
    """A number to start from, on a model that takes one: the same request with
    the same seed gives a like result."""
    strict: bool
    """``True`` (the default) refuses a field the request has no such name for,
    and a param the model does not take, with ``param_unsupported``; ``False``
    drops both and names them in ``X-Litegen-Dropped-Params``. A field inside
    one of the request's objects is named by its path, such as
    ``reference_images[0].weight``. A bad value for a param the model does take
    is refused either way. A top-level field the model passes through (its
    ``extra_allowlist`` in ``GET /v1/models/{id}``, such as OpenAI's ``user``)
    is sent on as if it were in ``extra``, in both modes."""
    animations: list[AnimationRequest] | None
    """The clips to make, in order: one glTF animation per entry, named its
    ``name``, or the name litegen gives a clip that leaves it out."""
    center: bool | None
    """Centre the mesh's bounds on x and z. litegen applies it on delivery, to
    any model's mesh."""
    dae_morphs: Model3dDaeMorphs | None
    """How the Collada (``dae``) litegen writes stores a mesh's morph targets,
    when litegen writes one for this request (a vendor Collada delivered as it
    is keeps the vendor's): ``bake`` (the default) applies the targets at each
    node's weights and drops their weight animation, which every Collada reader
    opens; ``keep`` writes them as ``<morph>`` controllers with their weight
    animation, which SceneKit (and so Xcode) and Godot read, while three.js's
    ColladaLoader and assimp refuse the whole file. A request that keeps nothing
    (``keep_outputs: false``) can't ask for ``keep``: ``option_needs_keeping``."""
    fbx_color_space: Model3dFbxColorSpace | None
    """How FBX material and light colours are stored, when litegen reads the
    vendor's FBX or writes one for this request (a vendor FBX delivered as it is
    keeps the vendor's): ``srgb`` (the default; three.js reads them so) or
    ``linear`` (Blender, ufbx and assimp read both so, and Unity and Unreal
    material colours). Vertex colours are sRGB either way."""
    fbx_encoding: Model3dFbxEncoding | None
    """How the ``fbx`` litegen writes for this request is spelled (a vendor FBX
    delivered as it is keeps the vendor's; ``format_source: glb`` has litegen
    write it): ``binary`` (the default), which everything that reads FBX reads,
    or ``ascii``, its text form, for a person or a ``diff`` to read. Either
    holds the same scene. The Autodesk SDK (Maya, 3ds Max, MotionBuilder, Unity,
    Unreal), Godot, assimp, three.js and Blender's importer since 4.5 read the
    text; Blender's older importer refuses it. A request that keeps nothing
    (``keep_outputs: false``) can't ask for ``ascii``: ``option_needs_keeping``."""
    fbx_light_units: Model3dLightUnits | None
    """The units FBX light strengths are stored in, when litegen reads the
    vendor's FBX or writes one for this request (a vendor FBX delivered as it is
    keeps the vendor's units): ``photometric`` (the default; the scene's own, as
    three.js's FBXLoader and ufbx read them: ``Intensity`` is 100 × the candela
    or lux) or ``blender`` (100 × the ``energy`` Blender's own glTF importer
    gives the same scene's glTF light, so the lights open in Blender as bright
    as the glTF does, and a vendor FBX that Blender wrote reads as the glTF
    light whose import gives that ``energy``). Colours are in
    ``fbx_color_space`` either way."""
    format_source: Model3dFormatSource | None
    """Where a promised ``fbx`` or ``usdz`` comes from: ``native`` (the default)
    asks the vendor for its own export when it offers one, and litegen makes the
    other containers from that file; ``glb`` asks for the vendor's GLB, which
    carries the most, and litegen makes them all from it. Either way one vendor
    job is billed."""
    fps: int | None
    """Frames per second of the delivered clips."""
    ground: bool | None
    """Put the mesh's lowest point at y = 0. litegen applies it on delivery, to
    any model's mesh."""
    height_m: float | None
    """The delivered mesh's height in metres: litegen scales any mesh it
    delivers to it, and a rig model whose vendor takes a height gets it too. At
    most 10,000 m, or within a model's own ``height_m`` range."""
    joint_naming: Model3dJointNaming | None
    """The joint names to deliver the rig with. ``vendor`` (the default) keeps
    the vendor's own."""
    keep_uvs: bool | None
    """Paint the source's own UV layout rather than a new one."""
    ktx2_textures: Model3dKtx2Textures | None
    """What delivery does with a KTX2 (Basis Universal) texture, such as the
    images of a GLB that requires ``KHR_texture_basisu``. ``png`` (the default)
    re-encodes it as PNG in every container, as WebP is, so no delivered file
    needs an extension to read; the vendor's own file is delivered beside it as
    ``original``. ``keep`` leaves it as the vendor made it in the ``glb`` and
    ``gltf`` containers (byte for byte, through ``KHR_texture_basisu``, which
    those files then require: for viewers that upload KTX2 to the GPU, such as
    three.js with KTX2Loader, Babylon.js and Godot), and every other container
    still gets PNG. A request that keeps nothing (``keep_outputs: false``) can't
    ask for ``keep``: ``option_needs_keeping``. litegen applies it on delivery,
    to any model's mesh."""
    output_format: Literal["glb", "gltf", "obj", "stl", "ply", "fbx", "usdz", "usda", "usdc", "3mf", "dae"]
    """Superseded by ``output_formats``. A lone value is folded into it; when
    both are sent, ``output_formats`` wins and this one is reported dropped."""
    output_formats: list[Model3dFormat] | None
    """Mesh containers to deliver, e.g. ``["glb", "fbx"]``. A promise, not a
    hint: every format named here is present on a ``completed`` generation, or
    the generation ends ``failed``. Omitted means the model's declared default,
    and ``["glb"]`` when it declares none. Case-insensitive; duplicates
    collapse.

    Any set of the containers litegen derives (the model's served
    ``derivable_values``) costs one vendor job between them; every other
    container costs one job of its own. A request needing more vendor jobs than
    the model's ``max_items`` is refused with ``param_too_many``."""
    output_packages: bool | None
    """Also deliver each requested container that is a file and its sidecars (an
    ``obj`` with its ``.mtl`` and textures, a ``dae``, ``usda`` or ``usdc`` with
    its textures, a ``gltf`` with its ``.bin`` and images) as one zip of them:
    an asset of kind ``package`` whose ``format`` is the container inside.
    litegen applies it on delivery, to any model's mesh, and the ``mesh`` assets
    stay as they are. A container that is one file for this mesh gets no
    package. A request that keeps nothing (``keep_outputs: false``) can't ask
    for packages: ``option_needs_keeping``."""
    pbr: bool | None
    """PBR materials. ``False`` asks for flat shading, not "no material"."""
    rig: bool | None
    """Auto-rig: deliver the mesh with a skeleton."""
    skeleton: Model3dSkeleton | None
    """The skeleton to rig for, from the model's ``skeleton`` enum."""
    source_model: SourceRef | None
    """The mesh an operation (``rig``, ``animate``, ``texture``, ``remesh``,
    ``segment``) works on, required by every model whose task is not
    ``generate``. A litegen generation id chains a step onto the last; a URL or
    base64 bytes bring a mesh of your own and name its ``format``."""
    symmetry: Model3dSymmetry | None
    """Symmetry handling."""
    target_polycount: int | None
    """Approximate triangle budget for the mesh, within the model's declared
    ``target_polycount`` range."""
    texture: bool | None
    """Texture the mesh, rather than returning bare geometry."""
    texture_resolution: int | None
    """A ``texture`` model's map size in pixels, one of its
    ``texture_resolutions``."""
    topology: Model3dTopology | None
    """Face topology of the output mesh."""
    usd_clips: Model3dUsdClips | None
    """Which animation clips the ``usda``, ``usdc`` or ``usdz`` litegen writes
    for this request holds (a vendor USD delivered as it is keeps the vendor's):
    ``all`` keeps every clip as an alternative (a SkelAnimation prim for each,
    chosen by a variant set ``Animation``, as Apple's own tooling lays them
    out), ``first`` keeps the first and names the rest in the losses. Under
    ``all`` every clip's skeletal and blend-shape animation is kept; rigid
    (node) motion is the first clip's only, the other clips' is named in the
    losses, and a scene whose clips are all rigid writes as ``first``. Unset is
    the container's default: ``all`` for ``usda`` and ``usdc``, ``first`` for
    ``usdz`` until AR Quick Look's behaviour with variants is checked on a
    device. A request that keeps nothing (``keep_outputs: false``) can't ask for
    ``all``: ``option_needs_keeping``."""
    usd_light_units: Model3dLightUnits | None
    """The units USD light strengths are stored in, when litegen reads the
    vendor's ``usdz``, ``usda`` or ``usdc`` or writes one for this request (one
    delivered as it is keeps the vendor's units): ``photometric`` (the default;
    UsdLux's own, by the schema) or ``blender`` (the UsdLux values Blender's USD
    exporter writes for the ``energy`` Blender's own glTF importer gives the
    same scene's glTF light, so the lights open in Blender as bright as the glTF
    does, and a vendor USD that Blender wrote reads as the glTF light whose
    import gives that ``energy``). A file litegen wrote keeps its exact
    strengths in ``customData``, which wins on read under either choice."""
    usdz_root: Model3dUsdzRoot | None
    """What the root layer of a ``usdz`` litegen writes for this request is (a
    vendor USDZ delivered as it is keeps the vendor's): ``usda`` (the default)
    is text, which ``usdchecker --arkit`` accepts and which ``<model-viewer>``
    hands to AR Quick Look; ``usdc`` is the binary crate, as Apple's own
    packagers write it. Either way the root is the package's first entry,
    64-byte aligned. A request that keeps nothing (``keep_outputs: false``)
    can't ask for ``usdc``: ``option_needs_keeping``."""


class Model3dGenerationResponse(TypedDict):
    """A 3D generation's state — both the submit response and every poll
    response, since 3D generation is always async. Mirrors
    ``VideoGenerationResponse``, with ``video_url`` replaced by ``assets``."""

    id: str
    """``litegen-3d-…``. Poll it at ``GET /v1/models3d/{id}``; it is also the
    generation's id under ``/v1/generations``."""
    status: GenerationStatus
    model: str
    provider: str
    progress: int
    """0–100. Vendors that only report queue state (fal) move in coarse steps."""
    created: int
    """Unix seconds when the generation was submitted."""
    assets: NotRequired[list[Model3dAsset]]
    """Populated on ``completed``; omitted while in flight and on ``failed``, so
    a failed generation never looks half-usable."""
    error: NotRequired[str | None]
    """Why the generation failed, when it did. Vendor failures carry the
    vendor's message, with its machine-readable type in parentheses when it sent
    one."""
    files_deleted_at: NotRequired[str | None]
    """When litegen deleted the files, so that no link to one opens any more
    (``files_deleted_reason`` in ``GET /v1/generations/{id}`` says why). Absent
    while they are kept."""
    files_kept_until: NotRequired[str | None]
    """Until when litegen keeps the files: it deletes them after that. Absent
    where they stay until somebody deletes them, where it kept none, and once
    they are gone."""
    metadata: NotRequired[dict[str, str] | None]
    """The request's ``metadata``, as sent."""
    usage: NotRequired[UsageInfo | None]
    """The cost charged: quoted at submit, and 0 once a failed or cancelled
    generation has been refunded."""


class PixelSize(TypedDict):
    """The smallest and largest output edge, in pixels."""

    min: int
    max: int


RegionInput = Literal["box", "mask"]
"""How a model receives a ``region``."""


SegmentationPromptType = Literal["point", "box", "text"]
"""The kinds of segmentation prompt."""


class ModelCapabilities(TypedDict):
    task: ModelTask
    """What the model does: ``generate``, or an operation on an existing asset
    such as ``rig`` or ``animate``. The same value ``GET /v1/models/{id}``
    serves as ``task``. Always sent."""
    supports_text_to_image: bool
    supports_image_to_image: bool
    max_request_bytes: int
    """The most bytes a generation or quote request for this model may be, as
    sent. References carried inline (base64) count at 4/3 their size, so a
    larger image goes as a URL, which litegen fetches itself. A larger body is
    refused with 413 ``body_too_large``. Always sent."""
    directions: NotRequired[list[int]]
    """The ``directions`` counts it takes; empty when none."""
    duration_values: NotRequired[list[float]]
    """The only ``duration_seconds`` values the model takes; empty when it takes
    its range."""
    extend_output: NotRequired[ExtendOutput | None]
    """An ``extend`` model's answer: the whole clip or only the added part."""
    keyframe_timing: NotRequired[KeyframeTiming | None]
    """``any``: each keyframe at its own time; ``even``: evenly spaced over the
    clip, start and end included."""
    layout_kinds: NotRequired[list[LayoutKind]]
    """What its layout boxes may hold; empty when it takes no layout."""
    lossy_only: NotRequired[bool]
    """Returns only lossy containers (no PNG)."""
    mask_convention: NotRequired[MaskConvention | None]
    """The mask convention a caller sends: ``white_edits`` on every model that
    takes a mask, whatever its vendor reads — litegen converts."""
    max_duration_seconds: NotRequired[float | None]
    """The longest clip the model makes, from its ``duration_seconds`` param."""
    max_images: NotRequired[int]
    max_keyframes: NotRequired[int | None]
    """The most ``keyframe`` references one request may carry."""
    max_polycount: NotRequired[int | None]
    """Upper bound of the model's ``target_polycount`` param, when it takes one."""
    max_reference_images: NotRequired[int]
    """The most reference images one request may carry: 0 on a model that takes
    none, which refuses a request with one. Kept under its old name too:
    ``max_images`` is this same number."""
    native_pixel_art: NotRequired[bool]
    """Draws native pixel art."""
    output_formats: NotRequired[list[str]]
    """Every mesh container a caller may request, including those litegen
    derives locally — the same list, in the same order, as ``GET
    /v1/models/{id}`` serves under ``params.output_formats.enum_values``. Empty
    for image and video models."""
    pixel_size: NotRequired[PixelSize | None]
    """A native pixel-art model's output edge, in pixels."""
    preserves_unmasked: NotRequired[PreservesUnmasked | None]
    """What the vendor promises about pixels outside the edit, in its own words:
    ``exact``, ``similar`` or ``unspecified``."""
    region_input: NotRequired[RegionInput | None]
    """How the model receives a ``region``: ``box`` (its own box) or ``mask``
    (drawn as its mask)."""
    segmentation_prompts: NotRequired[list[SegmentationPromptType]]
    """The prompt types it segments by: ``point``, ``box``, ``text``. Empty when
    it does not segment."""
    supported_sizes: NotRequired[list[str]]
    supports_animation: NotRequired[bool]
    """Takes ``animations``: one clip per entry, whatever the task — a rig or
    generate model that returns clips in the same call as well as an ``animate``
    one."""
    supports_audio_toggle: NotRequired[bool]
    """Takes ``audio: false`` (or ``True``) to leave audio out (or in)."""
    supports_background_removal: NotRequired[bool]
    """Takes one ``init`` image and returns it as an RGBA PNG with its
    background removed."""
    supports_expand: NotRequired[bool]
    """Takes ``expand``."""
    supports_first_frame: NotRequired[bool]
    supports_fixed_camera: NotRequired[bool]
    """Takes ``camera: fixed``."""
    supports_forced_palette: NotRequired[bool]
    """Every pixel of its output is one of the palette's colours."""
    supports_image_to_3d: NotRequired[bool]
    """Accepts one ``init`` reference image (image-to-3D)."""
    supports_image_to_video: NotRequired[bool]
    supports_inpainting: NotRequired[bool]
    supports_joint_naming: NotRequired[bool]
    """Takes ``joint_naming``."""
    supports_keep_uvs: NotRequired[bool]
    """Takes ``keep_uvs``."""
    supports_keyframes: NotRequired[bool]
    """Takes ``keyframe`` references, each pinned at its ``time_s``."""
    supports_last_frame: NotRequired[bool]
    supports_layout: NotRequired[bool]
    """Takes ``layout``."""
    supports_loop: NotRequired[bool]
    """Takes ``loop: true``."""
    supports_mask_grow: NotRequired[bool]
    """Takes ``mask_grow_px``: litegen widens the mask or region of any model
    taking one, or asks a vendor that grows its own."""
    supports_mask_prompt: NotRequired[bool]
    """Takes ``mask_prompt``."""
    supports_multiview_to_3d: NotRequired[bool]
    """Accepts several ``view-*`` reference images (multiview-to-3D)."""
    supports_palette: NotRequired[bool]
    """Takes ``palette``, as a hint or forced."""
    supports_pbr: NotRequired[bool]
    """Takes the ``pbr`` param."""
    supports_placement: NotRequired[bool]
    """Takes ``ground``, ``center`` and ``height_m``, which litegen applies to
    every mesh it delivers: true on every 3D model."""
    supports_preserve_unmasked: NotRequired[bool]
    """Takes ``preserve_unmasked``, which litegen applies to any model taking a
    mask or a region."""
    supports_region_edit: NotRequired[bool]
    """Takes ``region``."""
    supports_rig: NotRequired[bool]
    """Takes the ``rig`` param."""
    supports_segmentation: NotRequired[bool]
    """Serves ``POST /v1/images/segmentations``."""
    supports_skeleton: NotRequired[bool]
    """Takes ``skeleton``; ``params.skeleton.enum_values`` lists what it rigs."""
    supports_source_model: NotRequired[bool]
    """Takes ``source_model``: an operation on an existing mesh."""
    supports_source_video: NotRequired[bool]
    """Works on a ``source_video``."""
    supports_text_to_3d: NotRequired[bool]
    """Accepts a prompt with no reference images (text-to-3D)."""
    supports_text_to_video: NotRequired[bool]
    supports_texture: NotRequired[bool]
    """Takes the ``texture`` param."""
    supports_time_range: NotRequired[bool]
    """Takes ``time_range``."""
    supports_transparent_background: NotRequired[bool]
    """Takes ``background: transparent``."""
    texture_resolutions: NotRequired[list[int]]
    """The map sizes a ``texture`` model paints at (``texture_resolution``);
    empty when it takes none."""


class ModelPricing(TypedDict):
    base_cost_usd: float
    """Base cost per image/video in USD."""
    default_seconds: NotRequired[float | None]
    """How many seconds of video ``base_cost_usd`` is for: what a request that
    names no length gets. Absent where every length costs the same, and on an
    edit that is as long as its source."""
    markup_percent: NotRequired[float | None]
    """What the gateway adds to its vendors' prices, which the others here are,
    in percent: a request is quoted and charged its price times ``1 +
    markup_percent / 100``. Absent where nothing is added."""
    usd_per_second: NotRequired[float | None]
    """A video model that costs so much a second: what a second costs, at the
    model's defaults, so that ``usd_per_second`` times ``default_seconds`` is
    ``base_cost_usd``. On an edit that is as long as its source, a second of the
    source. Absent where the price doesn't follow the length evenly, or at all."""
    variable_pricing: NotRequired[list[PriceRule]]
    """How the price follows the request: ordered rules over a running price
    that starts at ``base_cost_usd`` (see ``PriceRule``)."""


class ModelInfo(TypedDict):
    """A model available through LiteGen."""

    id: str
    """The model's id, as a request names it: ``openai/gpt-image-2.6-flare``."""
    object: str
    """Always ``model``. OpenAI's clients read this and the next two fields."""
    created: int
    """Always 0: litegen doesn't know when a vendor made a model."""
    owned_by: str
    """The provider, by OpenAI's name for it: the same as ``provider``."""
    name: str
    """Human-readable name."""
    provider: str
    """Provider name."""
    media_type: MediaType
    """Media type this model produces."""
    is_available: bool
    """Whether a generation with this model would reach a vendor for this
    caller: through a deployment of the model route that serves it, when one
    does, else through the model's own provider. Not where the key lacks what
    the model needs beside it (``needs_setting``), nor on the gateway's key for
    an organization whose budget there is 0."""
    status: ModelStatus
    """Where the model is in its vendor's lifecycle."""
    capabilities: ModelCapabilities
    """Model capabilities."""
    deprecated_at: NotRequired[str | None]
    """When the vendor deprecated it (``YYYY-MM-DD``)."""
    description: NotRequired[str]
    """Description."""
    needs_setting: NotRequired[str | None]
    """What the model needs beside its provider's key, by the name ``GET
    /v1/providers`` lists it under (``settings``): a bucket (``s3_output_uri``)
    or a workspace (``workspace_id``). Absent: the key is enough."""
    pricing: NotRequired[ModelPricing | None]
    """Pricing information."""
    replaced_by: NotRequired[str | None]
    """The catalog model to move to."""
    retires_at: NotRequired[str | None]
    """The vendor's shutdown date (``YYYY-MM-DD``): litegen stops serving it the
    day after."""
    tags: NotRequired[list[str]]
    """Tags for filtering."""


class ModelListResponse(TypedDict):
    """Response for ``GET /v1/models``."""

    object: str
    data: list[ModelInfo]
    catalog_version: str
    """Changes whenever any served model's field does."""


class ModelUsageStat(TypedDict):
    model: str
    requests: int
    cost_usd: float
    avg_latency_ms: float


class OAuthAppChoice(TypedDict):
    id: str
    name: str


class OAuthClientView(TypedDict):
    """The app asking to sign in."""

    client_id: str
    name: str
    redirect_host: str
    """The host the browser is sent back to after the decision."""
    registration: str
    """``cimd``: identified by its metadata document's URL. ``dcr``: registered
    here."""
    client_uri: NotRequired[str | None]
    logo_uri: NotRequired[str | None]


class OAuthOrgChoice(TypedDict):
    """An org the person may approve the request in."""

    id: str
    name: str
    role: str
    """The person's role in the org."""
    apps: list[OAuthAppChoice]
    grantable_scopes: list[str]
    """The requested scopes the role can grant: what it could give an API key."""


class OAuthRedirect(TypedDict):
    """Where to send the browser next."""

    redirect_to: str
    """The app's redirect URI, carrying the code or the error, ``state`` and
    ``iss``."""


class OAuthRequestView(TypedDict):
    """A pending sign-in request, as the consent page shows it."""

    id: str
    client: OAuthClientView
    surface: str
    """The endpoint the grant would be for: ``ai`` (``/mcp``) or ``admin``
    (``/admin/mcp``)."""
    requested_scopes: list[str]
    """The scopes the app asked for, all of one endpoint."""
    expires_at: str
    orgs: list[OAuthOrgChoice]
    """The person's orgs, each with its apps and the requested scopes their role
    there lets them grant."""


class OrgAllowedModels(TypedDict):
    """The models an organization allows: its pool."""

    mode: str
    """``all``: every model, those added later included. ``select``: only
    ``models``, so none at all while that is empty."""
    models: list[str]
    """The ids of the models that ``select`` allows."""


class OrgCapView(TypedDict):
    """An organization, and what the gateway's operator lets it use."""

    org_id: str
    name: str
    left_out: NotRequired[list[str]]
    """``name``, when it has more than 256 characters and is cut here. Absent
    otherwise."""
    limits: NotRequired[EntityLimits | None]
    """The operator's limits for it: its own, or the gateway's default
    (``follows_default``). Null when nothing holds it."""
    suspended: NotRequired[Suspension | None]
    """Null unless you suspended it (``POST /v1/admin/orgs/{id}/suspend``)."""


class OrgCapListResponse(TypedDict):
    """Response for ``GET /v1/admin/orgs/limits``: a page of the gateway's
    organizations, newest first."""

    data: list[OrgCapView]
    total: int
    """Organizations on every page together."""
    page: int
    per_page: int
    total_pages: int


class OrgSummary(TypedDict):
    id: str
    name: str
    slug: str
    role: str
    left_out: NotRequired[list[str]]
    """``name`` or ``slug``, where it has more than 256 characters: it is cut
    here, and ``GET /v1/orgs/{id}`` has it whole. Absent when neither is."""
    suspended: NotRequired[Suspension | None]
    """Null unless the gateway's operator suspended it (``GET /v1/orgs/{id}``)."""


class OrgTransferOwnerRequest(TypedDict):
    """Renamed in the OpenAPI schema to ``OrgTransferOwnerRequest`` to avoid a
    component name collision with ``users::TransferOwnerRequest``."""

    new_owner_user_id: str
    """The account that takes over. (``new_owner_id``, as ``POST
    /v1/users/transfer-owner`` calls it, works too.)"""


class OrgView(TypedDict):
    id: str
    name: str
    slug: str
    plan: str
    status: str
    """``active``, or ``suspended``."""
    suspended: NotRequired[Suspension | None]
    """Null unless the gateway's operator suspended it: then it reads what it
    has, and makes and changes nothing (403 ``org_suspended``)."""


class AuditLogPage(TypedDict):
    data: list[AuditLogEntry]
    total: int
    page: int
    per_page: int
    total_pages: int


class GenerationPage(TypedDict):
    data: list[Generation]
    total: int
    page: int
    per_page: int
    total_pages: int


class RequestLog(TypedDict):
    id: str
    model: str
    provider: str
    status: GenerationStatus
    media_type: MediaType
    cost_usd: float
    """What it was charged."""
    latency_ms: int
    """How long the caller waited for the result: for a video or a 3D model,
    until the job was done."""
    created_at: str
    cache_hit: bool
    """Whether this request was answered from the cache (an image's
    ``X-Litegen-Cache: hit``): the hit has a row of its own, at what it was
    charged. False on every other row, older rows included."""
    key_id: str | None
    """The API key it was made with. Null when it was made signed in, or with
    the master key."""
    key_name: str | None
    """That key's name. Null when there is no such key any more, or when the
    caller may not read it (``GET /v1/keys``)."""
    user_id: str | None
    """The person who made it: signed in, or whose key it was. Null for the
    master key, and for a key that belongs to its organization."""
    user_email: str | None
    """That person's e-mail address. Null when they are no member any more, or
    when the caller may not read the members."""
    end_user: str | None
    """The end user it was for (``X-Litegen-End-User``), if it named one."""
    tags: list[str]
    """Its tags (``X-Litegen-Tags``)."""
    error: NotRequired[str | None]
    """Why it failed."""
    left_out: NotRequired[list[str]]
    """In a list, what isn't in this row because it is over 16 KiB, or found no
    room on a page that brings 4 MiB of such texts: ``error`` or ``metadata``.
    ``GET /v1/logs/{id}`` has it. Absent when nothing was left out."""
    metadata: NotRequired[Any]


class RequestLogPage(TypedDict):
    data: list[RequestLog]
    total: int
    page: int
    per_page: int
    total_pages: int


class WebhookDelivery(TypedDict):
    """One row in the ``webhook_deliveries`` table."""

    id: str
    key_id: str
    """The key whose webhook it is."""
    generation_id: str
    url: str
    attempt_number: int
    """Which attempt of its delivery it is, from 1."""
    success: bool
    """Whether this attempt was successful (HTTP 2xx)."""
    payload_json: str
    """The body that was sent."""
    created_at: str
    delivery_id: NotRequired[str | None]
    """The delivery this attempt belongs to, ``whd-`` and a UUID: the
    ``X-Litegen-Delivery-Id`` the receiver got. Every attempt of one delivery
    has the same one. ``None`` on attempts recorded before migration 029."""
    error_message: NotRequired[str | None]
    """What went wrong. Null when nothing did."""
    left_out: NotRequired[list[str]]
    """In a list, what isn't in this row because it is over 16 KiB, or found no
    room on a page that brings 4 MiB of such texts: ``payload_json`` (then
    ``""``), ``response_body`` or ``error_message``. Or a ``url`` of more than
    2,048 characters, which is cut. ``GET
    /v1/keys/{id}/webhook-deliveries/{attempt_id}`` has it. Absent when nothing
    was left out."""
    response_body: NotRequired[str | None]
    """The first 16 KiB of the endpoint's reply, cut at a character boundary.
    The rest is never read."""
    status_code: NotRequired[int | None]
    """What the endpoint answered. Null when no answer came."""


class WebhookDeliveryPage(TypedDict):
    data: list[WebhookDelivery]
    total: int
    page: int
    per_page: int
    total_pages: int


class ParamSpecBool(TypedDict):
    default: NotRequired[bool | None]
    description: NotRequired[str | None]
    label: NotRequired[str | None]


class ParamSpecBoolTagged(ParamSpecBool):
    kind: Literal["bool"]


class ParamSpecInt(TypedDict):
    default: NotRequired[int | None]
    description: NotRequired[str | None]
    label: NotRequired[str | None]
    max: NotRequired[int | None]
    min: NotRequired[int | None]
    values: NotRequired[list[int]]
    """The only values the vendor takes, when it takes a list rather than a
    range (``duration_seconds``)."""


class ParamSpecIntTagged(ParamSpecInt):
    kind: Literal["int"]


class ParamSpecFloat(TypedDict):
    default: NotRequired[float | None]
    description: NotRequired[str | None]
    label: NotRequired[str | None]
    max: NotRequired[float | None]
    min: NotRequired[float | None]
    values: NotRequired[list[float]]
    """The only values the vendor takes, when it takes a list rather than a
    range (``duration_seconds``)."""


class ParamSpecFloatTagged(ParamSpecFloat):
    kind: Literal["float"]


class ParamSpecString(TypedDict):
    default: NotRequired[str | None]
    description: NotRequired[str | None]
    enum_values: NotRequired[list[str]]
    label: NotRequired[str | None]
    max_length: NotRequired[int | None]
    """The most characters a value may have, counted as JSON Schema's
    ``maxLength`` counts them (characters, not bytes)."""
    pattern: NotRequired[str | None]
    """A regular expression the value must match, anywhere in it as JSON
    Schema's ``pattern`` does: ``^…$`` anchors it to the whole value. A value it
    does not match is refused (``param_invalid``)."""


class ParamSpecStringTagged(ParamSpecString):
    kind: Literal["string"]


class ParamSpecStringArray(TypedDict):
    """A param whose value is a SET of enum members rather than one of them.

    Exists for ``output_formats``, where the vendors genuinely disagree on
    cardinality: Meshy emits every requested container from one job, Rodin's
    ``geometry_file_format`` is a scalar so only one is reachable, and TRELLIS
    emits GLB with no choice at all. ``max_items`` is how a model states which
    of those it is, so an unsatisfiable request fails in validation rather than
    after the vendor has been billed.

    For ``output_formats`` the catalog yaml and the API describe two different
    sets, on purpose:

    - **yaml** ``enum_values`` declares what the VENDOR emits natively — the
      only thing a catalog author can verify against the vendor's schema.
    - **``GET /v1/models/{id}``** serves what a CALLER may request: the native
      set plus every container litegen derives locally, with
      ``derivable_values`` saying which those are. That is the same set the
      validator accepts, so a client rendering ``params`` offers exactly what
      will be honoured."""

    default: NotRequired[list[str]]
    """Applied when the caller omits the param entirely. For ``output_formats``:
    in yaml, empty means the resolver falls back to ``glb``; ``GET
    /v1/models/{id}`` serves the resolved list, so it is never empty there."""
    derivable_values: NotRequired[list[str]]
    """The members litegen produces locally from a single vendor job (for
    ``output_formats``, whatever its mesh converter covers — today ``glb``,
    ``obj``, ``stl``, ``ply``). Present only in API responses, and only when the
    model's vendor emits at least one of them — with nothing readable to convert
    from, nothing is derivable. Computed by the server; the catalog loader
    refuses a yaml that sets it."""
    description: NotRequired[str | None]
    enum_values: NotRequired[list[str]]
    """Accepted members. See the type docs for what this means in yaml versus in
    an API response."""
    label: NotRequired[str | None]
    max_items: NotRequired[int | None]
    """For ``output_formats``: how many VENDOR jobs one request may need — not
    how many members it may name. Every member of ``derivable_values`` comes out
    of one source container, so a request costs ``|requested \\
    derivable_values| + (requested ∩ derivable_values ≠ ∅ ? 1 : 0)`` jobs, and
    more than ``max_items`` is refused with ``param_too_many``. ``None`` means
    no limit."""
    returned_together: NotRequired[list[str]]
    """For ``output_formats``: the containers one vendor job returns together
    (Meshy's rig names a glb and an fbx at once); empty: a job returns the one
    container it is asked for. A generation that keeps nothing (``keep_outputs:
    false``) converts nothing, so it can be promised only what its vendor job
    returns; anything more is refused, 400 ``format_needs_keeping``."""


class ParamSpecStringArrayTagged(ParamSpecStringArray):
    kind: Literal["string_array"]


class SizeSpecFreeform(TypedDict):
    min_width: int
    max_width: int
    min_height: int
    max_height: int
    description: NotRequired[str | None]
    label: NotRequired[str | None]
    max_aspect: NotRequired[float | None]
    """The widest long-to-short side ratio the vendor makes."""
    max_pixels: NotRequired[int | None]
    min_pixels: NotRequired[int | None]
    """The fewest and most pixels (width × height) the vendor makes (a size it
    cannot make is refused, never snapped)."""
    multiple_of: NotRequired[int | None]


class SizeSpecFreeformTagged(SizeSpecFreeform):
    mode: Literal["freeform"]


class SizeSpecEnum(TypedDict):
    values: list[list[int]]
    description: NotRequired[str | None]
    label: NotRequired[str | None]


class SizeSpecEnumTagged(SizeSpecEnum):
    mode: Literal["enum"]


SizeSpec = SizeSpecFreeformTagged | SizeSpecEnumTagged


class ParamSpecAspectRatio(TypedDict):
    allowed: list[str]
    default: NotRequired[str | None]
    description: NotRequired[str | None]
    frames_set_shape: NotRequired[FramesSetShape | None]
    """A video model whose frame image sets the clip's shape: with a
    ``first_frame``, ``last_frame`` or ``init`` image the vendor takes no ratio,
    so ``aspect_ratio`` is refused (``param_unsupported``) when ``strict`` and
    dropped and named otherwise. Absent: the ratio applies with any image."""
    label: NotRequired[str | None]


class ParamSpecAspectRatioTagged(ParamSpecAspectRatio):
    kind: Literal["aspect_ratio"]


class ParamSpecSeed(TypedDict):
    min: int
    max: int
    description: NotRequired[str | None]
    label: NotRequired[str | None]


class ParamSpecSeedTagged(ParamSpecSeed):
    kind: Literal["seed"]


class ParamSpecSourceModel(TypedDict):
    """What an operation on an existing mesh takes as its ``source_model``.
    litegen reads the source with its own mesh reader and refuses one the vendor
    would refuse — before the billed submit — then converts it to a container in
    ``formats`` if it is not already one."""

    description: NotRequired[str | None]
    formats: NotRequired[list[str]]
    """Containers the vendor accepts, from the ``Model3dFormat`` vocabulary. A
    source in any other container litegen can read is converted to the first of
    these it can write."""
    label: NotRequired[str | None]
    max_bytes: NotRequired[int | None]
    """Largest file the vendor accepts, in bytes, as sent. The model's schema as
    served has what this server reads, where that is less."""
    max_faces: NotRequired[int | None]
    """Most triangles the vendor accepts."""
    requires_skin: NotRequired[bool]
    """The source must already be rigged (have a skin)."""
    requires_texture: NotRequired[bool]
    """The source must be textured."""


class ParamSpecSourceModelTagged(ParamSpecSourceModel):
    kind: Literal["source_model"]


class TextToMotionSpec(TypedDict):
    min_duration_s: float
    max_duration_s: float


class ParamSpecAnimationList(TypedDict):
    """The clips an ``animate`` model makes (``animations``)."""

    max_items: int
    """The most clips one request may ask for."""
    description: NotRequired[str | None]
    in_place: NotRequired[InPlaceMode]
    """How ``in_place: true`` is honoured: by the vendor's own flag, or by
    litegen removing the root's horizontal travel."""
    label: NotRequired[str | None]
    presets: NotRequired[list[AnimationPresetSpec]]
    """The model's presets: its own ids, each optionally tagged with the
    canonical preset (``Model3dAnimationPreset``) it plays. A request names
    either."""
    text_to_motion: NotRequired[TextToMotionSpec | None]
    """Present when the model makes clips from a prompt (text-to-motion)."""


class ParamSpecAnimationListTagged(ParamSpecAnimationList):
    kind: Literal["animation_list"]


class ParamSpecRegion(TypedDict):
    """``region`` on a model."""

    input: RegionInput
    description: NotRequired[str | None]
    label: NotRequired[str | None]
    max_aspect: NotRequired[float | None]
    """The vendor's largest box aspect ratio (6 for 1:6–6:1)."""
    min_window_px: NotRequired[int | None]
    """The vendor's smallest box side, in pixels. A smaller region gets a window
    enlarged to it, with the exact region sent as the mask."""


class ParamSpecRegionTagged(ParamSpecRegion):
    kind: Literal["region"]


class ParamSpecSegmentationPrompts(TypedDict):
    """``prompts`` on a segmentation model: what it can be asked to select."""

    types: list[SegmentationPromptType]
    """The prompt types the model takes, listed as ``segmentation_prompts``."""
    max_items: int
    """The most prompts one request may send."""
    max_masks: int
    """The most masks one answer holds: a text prompt finds at most this many
    instances."""
    description: NotRequired[str | None]
    label: NotRequired[str | None]


class ParamSpecSegmentationPromptsTagged(ParamSpecSegmentationPrompts):
    kind: Literal["segmentation_prompts"]


class ParamSpecExpand(TypedDict):
    """``expand`` on a model: how its vendor grows a canvas."""

    centered_only: NotRequired[bool]
    """The vendor only centres the source: left must equal right, and top bottom
    (anything else is ``expand_unsupported``)."""
    description: NotRequired[str | None]
    label: NotRequired[str | None]
    max_px: NotRequired[int | None]
    """The most pixels it adds to one side."""
    required: NotRequired[bool]
    """The row grows a canvas and nothing else: a request without ``expand`` is
    refused with ``param_required`` (param ``expand``) before anything is quoted
    or reserved. Absent (false): ``expand`` is optional."""


class ParamSpecExpandTagged(ParamSpecExpand):
    kind: Literal["expand"]


class ParamSpecLayout(TypedDict):
    """``layout`` on a text-to-image model: the boxes it composes."""

    kinds: list[LayoutKind]
    """What its boxes may hold, listed as ``layout_kinds``."""
    max_items: int
    """The most boxes one request may send."""
    description: NotRequired[str | None]
    label: NotRequired[str | None]
    single_word_text: NotRequired[bool]
    """Each text box holds one word (Recraft's ``text_layout``)."""


class ParamSpecLayoutTagged(ParamSpecLayout):
    kind: Literal["layout"]


class ParamSpecSourceVideo(TypedDict):
    """``source_video`` on a video operation: the clips it works on."""

    description: NotRequired[str | None]
    extend_output: NotRequired[ExtendOutput | None]
    """An ``extend`` model's answer: the whole clip, or only the added part."""
    formats: NotRequired[list[str]]
    """Containers the vendor accepts: ``mp4``, ``mov``, ``webm``, ``gif``."""
    label: NotRequired[str | None]
    max_bytes: NotRequired[int | None]
    """The largest source it takes, in bytes: a larger one is refused before it
    is read."""
    max_duration_s: NotRequired[float | None]
    """The longest source it takes, in seconds. One that runs a frame over (0.05
    s) passes."""
    min_duration_s: NotRequired[float | None]
    """The shortest source it takes, in seconds."""
    own_generations_only: NotRequired[bool]
    """Only the vendor's own earlier generations, on the same account (Luma,
    Kling): any other source is ``source_not_chainable``."""


class ParamSpecSourceVideoTagged(ParamSpecSourceVideo):
    kind: Literal["source_video"]


class ParamSpecTimeRange(TypedDict):
    """``time_range`` on a video operation: the windows it takes."""

    description: NotRequired[str | None]
    label: NotRequired[str | None]
    max_window_s: NotRequired[float | None]
    """The longest window, in seconds (LTX's 20 s)."""
    min_window_s: NotRequired[float | None]
    """The shortest window, in seconds (LTX's 2 s)."""
    whole_seconds: NotRequired[bool]
    """Starts and ends fall on whole seconds (Runway)."""


class ParamSpecTimeRangeTagged(ParamSpecTimeRange):
    kind: Literal["time_range"]


class ParamSpecPalette(TypedDict):
    """``palette`` on an image model: the colours it keeps to."""

    max_colors: int
    """The most colours one palette may hold."""
    description: NotRequired[str | None]
    forced: NotRequired[bool]
    """Every pixel is one of the palette's colours (PixelLab's forced palette,
    Retro Diffusion's ``input_palette``); otherwise the palette is a hint
    (Ideogram's ``color_palette``, Recraft's ``controls``)."""
    label: NotRequired[str | None]


class ParamSpecPaletteTagged(ParamSpecPalette):
    kind: Literal["palette"]


ParamSpec = ParamSpecBoolTagged | ParamSpecIntTagged | ParamSpecFloatTagged | ParamSpecStringTagged | ParamSpecStringArrayTagged | SizeSpec | ParamSpecAspectRatioTagged | ParamSpecSeedTagged | ParamSpecSourceModelTagged | ParamSpecAnimationListTagged | ParamSpecRegionTagged | ParamSpecSegmentationPromptsTagged | ParamSpecExpandTagged | ParamSpecLayoutTagged | ParamSpecSourceVideoTagged | ParamSpecTimeRangeTagged | ParamSpecPaletteTagged


class PasswordResetConfirmBody(TypedDict):
    token: str
    new_password: str


class PasswordResetLink(TypedDict):
    """A password reset link issued for an account. Shown only in this answer:
    litegen sends no email, so give ``reset_url`` or ``token`` to the account's
    owner."""

    user_id: str
    email: str
    token: str
    """Sets the account's password once, until ``expires_at`` (1 hour), with
    ``POST /v1/auth/password-reset/confirm``. Whoever holds it can take over the
    account, so give it only to its owner."""
    reset_url: str | None
    """The dashboard's page that sets the password: ``/reset-password/{token}``
    on the origin of ``server.public_base_url``; null when it isn't set: build
    it from ``token`` on the dashboard's origin."""
    expires_at: str


class PasswordResetRequestBody(TypedDict):
    email: str


class PatchAccountRequest(TypedDict):
    current_password: NotRequired[str | None]
    """The password you have now, which either change needs."""
    email: NotRequired[str | None]
    """The address you sign in with from now on. litegen sends no e-mail, so
    nothing checks that you can read it."""
    new_password: NotRequired[str | None]


class PatchModelStateRequest(TypedDict):
    """Request body for ``PATCH /v1/admin/models/{id}``."""

    disabled: bool
    """``True`` takes the model off the list and refuses it, ``False`` brings it
    back."""


class PatchProviderConfigRequest(TypedDict):
    """Request body for ``PATCH /v1/admin/providers/{name}``: a field sent is
    set, ``None`` clears it, a field left out keeps its stored value. A key
    (``api_key``, ``api_keys``, ``key_id``, ``key_secret``) left out or ``None``
    keeps its stored value, and one sent as ``""`` removes it, so the env/YAML
    key applies again."""

    api_base: NotRequired[str | None]
    """Where the vendor's API is reached, when that isn't its own address: a
    proxy, as an http(s) URL."""
    api_key: NotRequired[str | None]
    """The vendor's API key. It is stored encrypted and never shown back."""
    api_keys: NotRequired[str | None]
    """Several keys that share the requests by weight, in the place of
    ``api_key``: ``key:weight,key:weight``."""
    credentials_extra: NotRequired[dict[str, str] | None]
    """What the vendor needs to know beside the key, by name: Alibaba's
    ``workspace_id``. It is shown back, so never a secret."""
    enabled: NotRequired[bool | None]
    """False takes the provider out of service until re-enabled."""
    extra_headers: NotRequired[dict[str, str] | None]
    """Headers to send with every request to the vendor, by name. Their values
    aren't shown back."""
    key_id: NotRequired[str | None]
    """The id of a key pair, for a vendor that has them (Bedrock, Tencent)."""
    key_secret: NotRequired[str | None]
    """The secret of a key pair. It is stored encrypted and never shown back."""
    model_mapping: NotRequired[dict[str, str] | None]
    """The vendor's own name for a model, by the model's id, where it isn't the
    part of the id after ``<provider>/``."""
    options: NotRequired[Any]
    """What the provider's adapter reads beside the key and the address, by
    name. At most 64 KiB as JSON."""
    region: NotRequired[str | None]
    """The region its requests are signed for, such as ``us-west-2`` (Bedrock,
    Tencent)."""


class PatchUserRequest(TypedDict):
    email: NotRequired[str | None]
    """The address they sign in with from now on: another one signs the account
    out everywhere. Not your own, which takes your password."""
    is_active: NotRequired[bool | None]
    """``False`` deactivates the account: it is signed out everywhere, and can't
    sign in until ``True`` activates it again."""
    role: NotRequired[Role | None]
    """Their new role, which must be below your own."""


class PendingInvitation(TypedDict):
    """An invitation not yet accepted or expired. Its token is shown only when
    it is made: to send a lost link again, revoke the invitation and invite
    anew."""

    id: str
    email: str
    role: str
    org_id: str
    invited_by: str | None
    """The account that sent it; null when the master key did."""
    created_at: str
    expires_at: str
    left_out: NotRequired[list[str]]
    """``email``, when it has more than 256 characters and is cut here. Absent
    otherwise."""


class ProviderCatalogEntry(TypedDict):
    """Describes a provider and how the dashboard should render its credential
    form. Returned by ``GET /v1/providers`` so the UI never hard-codes
    per-provider field knowledge."""

    name: str
    """Provider id (e.g. "openai", "bedrock")."""
    modalities: list[str]
    """Which media this provider serves: any of "image", "video", "model3d"."""
    auth_scheme: str
    """Coarse auth scheme: "api_key" | "aws_sigv4" | "tencent_tc3"."""
    pool_field: str
    """Which credentials array to submit: "api_keys" (bearer) or
    "credential_sets" (signing). Each array element is ``{<fields…>, weight?,
    label?}``."""
    fields: list[CredentialFieldSpec]
    """Fields to collect per pool entry, besides the universal
    ``weight``/``label``."""
    settings: list[CredentialFieldSpec]
    """What stands once beside the keys, none of it secret: a region, a
    workspace, a bucket. It goes at the top of the ``credentials`` an
    organization stores; in the gateway's own config it is ``region``, or an
    entry of ``credentials_extra``."""


class ProviderConfigView(TypedDict):
    """Admin view of one provider: what is configured, with every secret masked."""

    name: str
    modalities: list[str]
    """Media this adapter can serve: image, video, model3d."""
    active: bool
    """Whether a live instance is registered and serving requests."""
    source: str
    """Where the effective config comes from: ``env``, ``runtime`` or ``none``."""
    has_secret: bool
    """Whether it has a key, or whatever else signs its requests."""
    credentials_extra: dict[str, str]
    """What the vendor is told beside the key, such as Alibaba's
    ``workspace_id``."""
    model_mapping: dict[str, str]
    """The vendor's own name for a model, by the model's id, where it isn't the
    part of the id after ``<provider>/``."""
    extra_header_names: list[str]
    """Header names only; values can carry secrets."""
    enabled: bool
    api_base: NotRequired[str | None]
    """The api_base in force, with ``[redacted]`` for its user info
    (``https://[redacted]@host/v1``). Sent back unchanged in a PUT or PATCH, it
    keeps the URL in force."""
    key_hint: NotRequired[str | None]
    """Last 4 characters of the effective key, e.g. ``…a1b2``. Never the secret."""
    options: NotRequired[Any]
    """The options in force, with ``[redacted]`` for the user info of each URL
    in them, as for ``api_base``. Sent back unchanged in a PUT or PATCH, such a
    URL keeps the one in force."""
    region: NotRequired[str | None]
    updated_at: NotRequired[str | None]


class ProviderConfigListResponse(TypedDict):
    """Response for ``GET /v1/admin/providers``."""

    data: list[ProviderConfigView]


class ProviderCredentialInfo(TypedDict):
    """Public view of a stored BYO provider credential — NEVER the plaintext
    secret."""

    provider: str
    created_at: str
    display_hint: NotRequired[str | None]
    """The key's last 4 characters, e.g. ``…a1b2``. Never the secret."""
    settings: NotRequired[dict[str, str]]
    """What is stored beside the keys, of the ``settings`` that ``GET
    /v1/providers`` lists for the provider. Storing keys again replaces these
    too: send along the ones to keep."""


class ProviderSettings(TypedDict):
    """The part of a runtime provider config that isn't a key. Unset fields fall
    back to the provider's env/YAML config. ``extra_headers`` values may carry a
    gateway's own auth: they are never shown back, and the audit log keeps only
    their names."""

    api_base: NotRequired[str | None]
    """Where the vendor's API is reached, when that isn't its own address: a
    proxy, as an http(s) URL."""
    credentials_extra: NotRequired[dict[str, str] | None]
    """What the vendor needs to know beside the key, by name: Alibaba's
    ``workspace_id``. It is shown back, so never a secret."""
    enabled: NotRequired[bool | None]
    """False takes the provider out of service until re-enabled."""
    extra_headers: NotRequired[dict[str, str] | None]
    """Headers to send with every request to the vendor, by name. Their values
    aren't shown back."""
    model_mapping: NotRequired[dict[str, str] | None]
    """The vendor's own name for a model, by the model's id, where it isn't the
    part of the id after ``<provider>/``."""
    options: NotRequired[Any]
    """What the provider's adapter reads beside the key and the address, by
    name. At most 64 KiB as JSON."""
    region: NotRequired[str | None]
    """The region its requests are signed for, such as ``us-west-2`` (Bedrock,
    Tencent)."""


class ProviderUsageStat(TypedDict):
    provider: str
    requests: int
    failures: int
    cost_usd: float
    avg_latency_ms: float


class ProxyStats(TypedDict):
    """Aggregate stats for the dashboard."""

    since: str
    """The requests counted were made from this time on."""
    total_requests: int
    successful_requests: int
    failed_requests: int
    total_cost_usd: float
    avg_latency_ms: float
    requests_per_minute: float
    """The last minute's requests."""
    models_used: list[ModelUsageStat]
    """The models asked for most, the first the most."""
    providers_used: list[ProviderUsageStat]
    """The providers asked most, the first the most."""
    latency_percentiles: LatencyPercentiles


class PutAppAccessRequest(TypedDict):
    """``PUT /v1/apps/{app_id}/access``: the app's settings, every one replaced.
    An omitted or ``None`` field uses the gateway's value; ``{}`` clears them
    all."""

    keep_outputs: NotRequired[bool | None]
    """``False`` keeps nothing: answers carry the vendor's own link, or the
    image itself."""
    mode: NotRequired[AccessMode | None]
    """How a link to one of the app's files works: ``public`` is the file's own
    address, ``signed`` a link that ends by itself, and ``private`` one that
    opens for the keys of ``owner_scope``."""
    owner_scope: NotRequired[OwnerScope | None]
    """Which keys may open a file through litegen, cancel or delete it: the
    ``key`` that made it, any key of its ``app``, or any of its ``org``."""
    retention_days: NotRequired[int | None]
    """Days after which kept files are deleted, 0 to 36500; 0 keeps them until
    somebody deletes them."""
    signed_links: NotRequired[SignedLinks | None]
    """Who signs a signed link: the ``store`` that has the file, or ``litegen``,
    whose links can be revoked."""
    signed_url_ttl_seconds: NotRequired[int | None]
    """How long a signed link works, 60 to 604800 seconds."""


class PutAppStorageRequest(TypedDict):
    bucket_name: str
    """The bucket's name."""
    access_key_id: NotRequired[str | None]
    """Write-only. Provide WITH ``secret_access_key`` to set/rotate; omit BOTH
    to keep existing."""
    backend: NotRequired[str | None]
    """``s3``, the default and the only one: any store that speaks S3 (R2,
    MinIO, Spaces) goes by its ``endpoint_url``."""
    credential_mode: NotRequired[str | None]
    """``access_key`` (default: the key pair above) or ``assume_role`` (a
    cross-account IAM role, ``role_arn``, trusting litegen with the app's
    ``external_id``)."""
    custom_public_url: NotRequired[str | None]
    """An address that serves the bucket to the public, such as
    ``https://cdn.example.com``: the files' links begin with it."""
    endpoint_url: NotRequired[str | None]
    """The store's S3 address, when it isn't AWS's own."""
    fallback_to_litegen_store: NotRequired[bool | None]
    """Whether litegen's own store keeps the app's files while its bucket can't
    be reached (default true). With false, they wait for the bucket."""
    path_prefix: NotRequired[str | None]
    """A folder of the bucket to keep the files in."""
    region: NotRequired[str | None]
    """The bucket's region. Left out, ``us-east-1``."""
    role_arn: NotRequired[str | None]
    """``arn:aws:iam::{account}:role/{name}``, with ``credential_mode:
    assume_role``."""
    secret_access_key: NotRequired[str | None]
    """Write-only."""


class PutProviderConfigRequest(ProviderSettings):
    """Request body for ``PUT /v1/admin/providers/{name}``. Secret fields left
    out keep their stored (or env) value, so an api_base change needs no key."""

    api_key: NotRequired[str | None]
    """The vendor's API key. It is stored encrypted and never shown back."""
    api_keys: NotRequired[str | None]
    """Several keys that share the requests by weight, in the place of
    ``api_key``: ``key:weight,key:weight``."""
    extra_header_names: NotRequired[list[str] | None]
    """Headers that keep the value they have, by name: a GET answers with the
    names alone, so what it answered can be sent back. A header that is named
    neither here nor in ``extra_headers`` goes."""
    key_id: NotRequired[str | None]
    """The id of a key pair, for a vendor that has them (Bedrock, Tencent)."""
    key_secret: NotRequired[str | None]
    """The secret of a key pair. It is stored encrypted and never shown back."""


class ReadinessChecks(TypedDict):
    db: bool
    """Whether the database answers, and a Postgres takes writes."""
    providers: list[str]
    """The providers configured with the gateway's own keys, by name, each once.
    Readiness doesn't call them; ``GET /health`` checks each one."""


class ReadinessResponse(TypedDict):
    """Response for ``GET /health/ready``."""

    status: str
    """"ready"; "not_ready" when the database doesn't answer, or takes no
    writes; or "stopping" once this replica was told to stop."""
    checks: ReadinessChecks


class RefProviderFormatUrl(TypedDict):
    form: Literal["url"]


class RefProviderFormatBase64(TypedDict):
    form: Literal["base64"]


class RefProviderFormatMultipart(TypedDict):
    field_map: dict[str, str]


class RefProviderFormatMultipartTagged(RefProviderFormatMultipart):
    form: Literal["multipart"]


RefProviderFormat = RefProviderFormatUrl | RefProviderFormatBase64 | RefProviderFormatMultipartTagged


class RequestArtifact(TypedDict):
    """Stores the input/output snapshot of a generation request for drill-down."""

    request_id: str
    media_type: str
    output_kind: str
    """What ``output_value`` holds:
    - ``url``: a link to the output, the file that litegen kept of it (a job's
      output is on its generation);
    - ``b64``: the image, base64, where no file of it could be kept, and of a
      request that an older version logged (at most 2 MiB; ``output_truncated``
      says when it was cut);
    - ``generation``: a cache hit's: the id of the generation whose answer it
      was served, which holds the image (no copy here);
    - ``not_kept``: nothing: the request kept nothing (``keep_outputs: false``);
    - ``deleted``: nothing: the output's files were deleted; the prompt and
      params stay;
    - ``error``: nothing: the request failed (``error_message``)."""
    output_truncated: bool
    """Whether ``output_value`` was cut."""
    created_at: str
    app_id: NotRequired[str | None]
    error_message: NotRequired[str | None]
    """Why the request failed."""
    negative_prompt: NotRequired[str | None]
    org_id: NotRequired[str | None]
    output_mime: NotRequired[str | None]
    """The output's type, such as ``image/png``."""
    output_value: NotRequired[str | None]
    """What ``output_kind`` says. Null where that holds nothing."""
    params_json: NotRequired[Any]
    prompt: NotRequired[str | None]
    refs_meta_json: NotRequired[Any]
    """Its reference images: the ``role``, the ``kind`` and a word on the source
    of each, not the image."""


class RevokeKeyResponse(TypedDict):
    """Response for ``DELETE /v1/keys/{id}`` and similar revocation endpoints."""

    revoked: bool


class RevokedGrant(TypedDict):
    revoked: bool


class RotatedKeyResponse(TypedDict):
    """Response for ``POST /v1/keys/{id}/rotate``. Carries the freshly-minted
    secret, which is returned exactly once (it is never persisted or shown
    again)."""

    id: str
    public_id: str
    """Public key id, e.g. "pk_live_…"."""
    key: str
    """The new secret, e.g. "sk_live_…". Shown only at rotation time."""
    prefix: str
    """How the new secret begins, to tell the key by."""
    name: str
    scopes: str
    """CSV of scopes carried over from the rotated key."""
    limits: EntityLimits | None
    """The limits set for it (``PUT /v1/keys/{id}/limits``), and what it has
    spent of their budget. Null: none. What its application, its organization
    and its owner may spend holds it too."""
    expires_at: NotRequired[str | None]
    rpm_limit: NotRequired[int | None]
    """How many requests a minute it may make, as before. Null: no limit."""
    token_quota: NotRequired[float | None]
    """The most it may spend in its whole life, in USD, as before. Null: no such
    cap."""
    webhook_url: NotRequired[str | None]
    """Where litegen reports its finished jobs, as before. Null: nowhere."""


class RouteDeployment(TypedDict):
    """One provider a route can send a request to."""

    provider: str
    max_retries: NotRequired[int]
    """How many times it is asked again after a failure that may pass, 0 to 100."""
    model: NotRequired[str | None]
    """The model it runs, one of this provider's (``fal/gpt-image-2.6-flare``
    for a route of ``openai/gpt-image-2.6-flare``): a request is held to that
    model's params and costs its price. Left out, it runs the model that was
    asked for when that is its own or in its ``model_mapping``, else its model
    of the same name."""
    rpm_limit: NotRequired[int]
    """Requests a minute it is sent, retries included, over every replica that
    shares a Redis. Past it the next deployment serves. 0 is no limit."""
    timeout_seconds: NotRequired[int]
    """How long it has to answer, 1 to 86400 seconds."""
    weight: NotRequired[int]
    """Its share of the requests under ``weighted_round_robin``, 1 to 10000."""


class RouteSpec(TypedDict):
    """A model route: which providers serve models matching ``model``, and how."""

    model: str
    """Exact model id, ``prefix/*`` or ``*``."""
    deployments: list[RouteDeployment]
    """The providers, in the order a ``fallback`` asks them."""
    cache_enabled: NotRequired[bool | None]
    """Whether answers for its models are cached. Left out, as the gateway's
    settings say."""
    cache_ttl_seconds: NotRequired[int | None]
    """How long those are kept. Left out, as the gateway's settings say."""
    strategy: NotRequired[str | None]
    """``fallback`` (default), ``weighted_round_robin``, ``lowest_cost`` or
    ``lowest_latency``."""


class RoutesDocument(TypedDict):
    """Body and response for ``GET``/``PUT /v1/admin/routes``."""

    routes: list[RouteSpec]
    """Every route, in order: a model is served by the first whose pattern has
    it."""
    source: NotRequired[str | None]
    """``config`` while the routes come from litegen.yaml, ``runtime`` once
    replaced through the API."""


SegmentOrigin = Literal["source", "generated"]
"""Where a stretch of a finished clip came from."""


class SessionInfo(TypedDict):
    """Public session info. ``id`` is the SHA-256 hash of the session token,
    never the token: it is all the database keeps of the session, and sent as
    the ``litegen_session`` cookie it doesn't sign in. So neither a response
    body (e.g. an XSS, which HttpOnly is meant to stop) nor a copy of the
    database yields a working session. Revoking takes this id."""

    current: bool
    """Whether it is the one this request came with. Revoking it signs you out."""
    id: str
    """SHA-256 fingerprint of the session token (safe to expose; used for
    revoke)."""
    created_at: str
    expires_at: str
    ip: NotRequired[str | None]
    """The address it was signed in from."""
    user_agent: NotRequired[str | None]
    """The browser it was signed in with, as it described itself."""


class SetAppModelAccessRequest(TypedDict):
    mode: str
    """``all``: every model the organization allows. ``select``: only
    ``models``."""
    models: NotRequired[list[str]]
    """The models to allow, by id, with ``select``."""


class SetOrgAllowedModelsRequest(TypedDict):
    mode: NotRequired[str | None]
    """``all`` allows every model; ``select`` allows only ``models``, so none
    when it is empty. Left out, an empty ``models`` allows every model and any
    other allows only its own."""
    models: NotRequired[list[str] | None]
    """The models to allow. Needed unless ``mode`` is ``all``."""


class SignupRequest(TypedDict):
    email: str
    password: str
    org_name: NotRequired[str | None]
    """Optional organization name (hosted mode). Defaults to the email
    local-part."""


class SignupResponse(TypedDict):
    """Who signed up, and the organization they own."""

    user: PublicUser
    org: OrgView
    """A new one in hosted mode, the deployment's own in single-tenant mode."""


SpendGroupBy = Literal["hour", "day", "model", "provider", "media_type", "status", "org", "app", "key", "user", "end_user", "tag"]
"""Dimension a spend report is grouped by."""


class SpendLogEntry(TypedDict):
    """One request in the spend log, with its attribution."""

    id: str
    created_at: str
    model: str
    provider: str
    media_type: str
    status: str
    cost_usd: float
    """What it was charged."""
    latency_ms: int
    """How long the caller waited for the result: for a video or a 3D model,
    until the job was done."""
    org_name: str | None
    """The organization's name."""
    app_name: str | None
    """The application's name. Null when the caller may not read it."""
    key_name: str | None
    """The key's name. Null when there is no such key any more, or when the
    caller may not read it (``GET /v1/keys``)."""
    user_email: str | None
    """The person's e-mail address. Null when they are no member any more, or
    when the caller may not read the members."""
    tags: list[str]
    """Its tags (``X-Litegen-Tags``)."""
    error: str | None
    """Why it failed, at most 2 KB of it: ``GET /v1/logs/{id}`` has it all. Null
    for a request that didn't, and for one whose log the caller may not read: a
    Member, a Viewer and a key that acts for one read their own."""
    cache_hit: bool
    """Whether this request was answered from the cache (an image's
    ``X-Litegen-Cache: hit``): the hit has a row of its own, at what it was
    charged. False on every other row, older rows included."""
    app_id: NotRequired[str | None]
    end_user: NotRequired[str | None]
    """The end user it was for (``X-Litegen-End-User``), if it named one."""
    key_id: NotRequired[str | None]
    """The API key it was made with. Null when it was made signed in, or with
    the master key."""
    org_id: NotRequired[str | None]
    user_id: NotRequired[str | None]
    """The person who made it: signed in, or whose key it was."""


class SpendLogPage(TypedDict):
    """Response for ``GET /v1/spend/logs``."""

    data: list[SpendLogEntry]
    total: int
    page: int
    per_page: int
    total_pages: int


class SpendReportRow(TypedDict):
    """One group of a spend report."""

    name: str | None
    """What the group is called, where ``group`` is an id: a key's, an
    application's or an organization's name, a person's e-mail address, or an
    end user's alias. Null when it has none or is gone, when the caller may not
    read it, and where ``group`` says it all."""
    requests: int
    failed_requests: int
    cost_usd: float
    deleted: NotRequired[bool]
    """Whether these are the requests of applications that have been deleted, in
    a report by what nobody knows of those any more: ``hour``, ``app``, ``key``,
    ``user``, ``end_user`` or ``tag``. ``group`` is null then. What such
    requests add up to stays, by day, model, provider, medium and status, and a
    report by one of those has them in its rows. Absent on every other row."""
    group: NotRequired[str | None]
    """The group value: an hour's start (``2026-10-01T14:00:00Z``) or a day
    (``2026-10-01``), both in UTC, a model id, a key id, and so on. Null for the
    requests that have none: by ``key``, those made signed in or with the master
    key; by ``user``, those of the master key and of keys that belong to their
    organization; by ``end_user``, those that named none."""
    org_id: NotRequired[str | None]
    """Whose it is, in a report over every organization by ``app``, ``key``,
    ``user`` or ``end_user``: the organization's id. Two organizations may have
    an end user of the same id, and then each has a row. Absent in any other
    report."""
    org_name: NotRequired[str | None]
    """That organization's name. Absent once it is gone."""


SpendReportResponse = TypedDict("SpendReportResponse", {
    "group_by": SpendGroupBy,
    # Every request the report covers, whether or not its group is in ``data``.
    "total_requests": int,
    # What those requests cost together.
    "total_cost_usd": float,
    # Whether there are more than the 1,000 groups ``data`` can hold. It then
    # has the latest 1,000 hours or days, or the 1,000 groups that cost most.
    "truncated": bool,
    "data": list[SpendReportRow],
    "from": NotRequired[str | None],
    "to": NotRequired[str | None],
})
"""Response for ``GET /v1/spend/report``."""


class StoredKeyCheck(TypedDict):
    """Response for a question about a stored key: ``POST
    /v1/orgs/{org_id}/provider-credentials/{provider}/check`` and ``POST
    /v1/admin/providers/{name}/check``."""

    vendor: VendorKeyCheck
    """The vendor's word on the key; on a pool of them, on the worst."""


class SuspendOrgRequest(TypedDict):
    reason: NotRequired[str | None]
    """Why. Its people read it wherever something is refused them, so write it
    to them."""


class TimeRange(TypedDict):
    """A window of a clip, in seconds from its start."""

    start_s: float
    """Where it begins."""
    end_s: float
    """Where it ends, after ``start_s``."""


class TransferOwnerRequest(TypedDict):
    new_owner_id: str
    """The account that takes over. (``new_owner_user_id``, as ``POST
    /v1/orgs/{id}/transfer-owner`` calls it, works too.)"""


class UpdateApiKeyRequest(TypedDict):
    """Request body for PATCH /v1/keys/{id}, a JSON merge patch: a field left
    out stays as it is, ``None`` clears ``token_quota``, ``rpm_limit``,
    ``webhook_url`` and ``expires_at``, and a value sets it. ``name``,
    ``scopes`` and ``is_active`` can't be cleared: ``None`` leaves them as they
    are."""

    expires_at: NotRequired[str | None]
    """When the key stops working; ``None`` removes the expiry (it never
    expires)."""
    is_active: NotRequired[bool | None]
    """``False`` blocks the key, ``True`` unblocks it, as ``POST
    /v1/keys/{id}/block`` and ``POST /v1/keys/{id}/unblock`` do: a revoked key
    stays off (``409 key_revoked``), and you can't lift a block somebody else
    made on your own key (``403 blocked_by_another``), unless you are the
    organization's Owner."""
    name: NotRequired[str | None]
    """A name to tell the key by."""
    rpm_limit: NotRequired[int | None]
    """Requests-per-minute cap, at least 1 (``400 invalid_limits`` for 0: to
    stop a key, block it); ``None`` removes it (no limit). Asking how a job is
    doing doesn't count: a key may do that ten times as often."""
    scopes: NotRequired[list[Literal["generate", "read", "admin"]] | str]
    """Replace the key's scopes, as a list or as text, ``generate,read``: the
    same values and the same check as on create (an unknown scope is a 400, one
    the caller may not grant a 403)."""
    token_quota: NotRequired[float | None]
    """The most it may spend in its whole life, in USD: once it has, it stops
    for good. ``None`` takes that off. A budget that starts again, each month
    say, is in its limits (``PUT /v1/keys/{id}/limits``). What somebody else set
    of your own key, here and in ``rpm_limit``, ``expires_at`` and ``scopes``,
    you can only tighten (``403 limited_by_another``), unless you may write
    every key."""
    webhook_url: NotRequired[str | None]
    """The key's webhook URL, held to the same address rules as on create;
    ``None`` or ``""`` removes it (the key then shows ``webhook_url: null``)."""


class UpdateAppRequest(TypedDict):
    name: str
    """The app's new name."""


class UpdateEndUserRequest(TypedDict):
    """Request body for ``PATCH /v1/end-users/{id}``: a field left out stays as
    it is, ``None`` clears ``alias`` or ``metadata``, and a ``metadata`` given
    replaces the old one whole."""

    alias: NotRequired[str | None]
    """A name to tell them by; ``None`` takes it off."""
    blocked: NotRequired[bool | None]
    """``True`` refuses their requests (403 ``end_user_blocked``), ``False``
    lets them through."""
    metadata: NotRequired[Any]
    """Your own notes on it, as a JSON object of at most 16 KiB. litegen keeps
    them and reads nothing in them."""


class UpdateMemberRequest(TypedDict):
    role: Role
    """Their new role, which must be below your own."""


class UpdateOrgRequest(TypedDict):
    name: str
    """The organization's new name."""


UploadKind = Literal["image", "video", "model3d", "unknown"]
"""What an uploaded file is."""


class UploadReference(TypedDict):
    """How to name an upload as an input."""

    type: SourceKind
    """Always ``upload``."""
    value: str
    """The upload's id."""
    format: NotRequired[SourceFormat | None]
    """A clip's or a mesh's container, which a source names."""


class Upload(TypedDict):
    """A file litegen received through an upload link."""

    id: str
    object: str
    """Always ``upload``."""
    kind: UploadKind
    """What the file's first bytes say it is."""
    size_bytes: int
    expires_at: str
    """When litegen deletes the file: 24 hours after it arrived."""
    reference: UploadReference
    """Pass this as an entry of ``reference_images`` (add a ``role``), or as
    ``source_video`` or ``source_model``."""
    content_type: NotRequired[str | None]
    format: NotRequired[str | None]
    """Its container (``png``, ``mp4``, ``glb``, …) when litegen can tell. A
    mesh as text (``obj``, ``stl``, ``gltf``, ``dae``) can't be told apart: name
    its ``format`` yourself where you use it."""
    height: NotRequired[int | None]
    """An image's height in pixels."""
    width: NotRequired[int | None]
    """An image's width in pixels. Absent for one that says no size, and where
    litegen was too busy to measure it: the upload is as good without."""


class UploadLink(TypedDict):
    """A link that takes one file from your machine (``POST /v1/uploads``)."""

    id: str
    """The upload's id: what a reference of ``type`` ``upload`` names once the
    file has been sent."""
    object: str
    """Always ``upload``."""
    upload_url: str
    """``PUT`` the file here, raw: no JSON, base64 or multipart, and no
    ``Authorization`` header. The link is its own permission and takes one file.
    ``curl -T photo.png "<upload_url>"`` does it."""
    upload_url_expires_at: str
    """When the link stops working: 15 minutes after it was made."""
    max_bytes: int
    """The largest file it takes. An image may be at most 20 MiB."""


VideoCamera = Literal["fixed", "auto"]
"""A video's camera: ``fixed`` holds the shot still."""


class VideoGenerateParams(TypedDict, total=False):
    model: Required[str]
    """The model's id, as ``GET /v1/models`` lists it:
    ``openai/gpt-image-2.6-flare``."""
    extra: dict[str, Any]
    """Vendor fields with no canonical param, sent to the vendor as given: only
    the keys in the model's ``extra_allowlist`` (``GET /v1/models/{id}``), each
    of the type its ``extra_params`` entry gives, when it has one (a wrong value
    is refused in either mode, with ``param: "extra.<key>"``). Strict mode
    refuses any other key (``extra_key_unsupported``); ``strict: false`` drops
    it and names it in ``X-Litegen-Dropped-Params``. Where a job's result is
    sent or stored, and whether the vendor publishes it, are litegen's: it polls
    every job and fires your key's webhook. At most 64 KiB as JSON."""
    metadata: dict[str, str] | None
    """Your own labels for the job: a map of string values, keys of letters,
    digits, ``_``, ``.`` and ``-``, at most 1 KB as JSON. Sent back as
    ``metadata`` on the answers to this request and its polls, kept on the
    generation as ``metadata.request.metadata`` (in ``GET /v1/generations/{id}``
    and in the key's webhook), and filters ``GET /v1/logs`` and ``GET
    /v1/stats`` as ``metadata.<key>=<value>``."""
    negative_prompt: str | None
    """What to keep out of the result, in words, on a model that takes it."""
    prompt: str
    """What to make, in words. Whether a model needs a prompt is its
    ``prompt.required`` in ``GET /v1/models/{id}``: one left out is the same as
    ``""``, which an image-to-3D model with no prompt field (TRELLIS, Hunyuan3D
    v2) accepts and a text model answers with ``prompt_required``."""
    reference_images: list[ReferenceImage]
    """Images the model works from: one to edit, a mask, a style, the first
    frame of a clip. How many it takes, and in which roles, is its
    ``ref_inputs`` in ``GET /v1/models/{id}``."""
    seed: int | None
    """A number to start from, on a model that takes one: the same request with
    the same seed gives a like result."""
    strict: bool
    """``True`` (the default) refuses a field the request has no such name for,
    and a param the model does not take, with ``param_unsupported``; ``False``
    drops both and names them in ``X-Litegen-Dropped-Params``. A field inside
    one of the request's objects is named by its path, such as
    ``reference_images[0].weight``. A bad value for a param the model does take
    is refused either way. A top-level field the model passes through (its
    ``extra_allowlist`` in ``GET /v1/models/{id}``, such as OpenAI's ``user``)
    is sent on as if it were in ``extra``, in both modes."""
    aspect_ratio: str | None
    """Width to height, ``16:9``: one of the model's ``params.aspect_ratio``
    values."""
    audio: bool | None
    """``False`` for a silent clip, where the model can leave audio out
    (``supports_audio_toggle``)."""
    camera: VideoCamera | None
    """``fixed`` for a still camera, where the model takes one
    (``supports_fixed_camera``)."""
    direction: str | None
    """An ``extend``: add before (``backward``) or after (``forward``) the
    source."""
    duration_seconds: float | None
    """Seconds of video, above 0, as the model's ``params.duration_seconds``
    allows: within its range, and one of its ``values`` where it lists them; a
    whole-second model gets the nearest whole second. Absent means the model's
    own default. A model whose listing has no ``duration_seconds`` takes none:
    refused when ``strict``, dropped otherwise."""
    fps: int | None
    """Frames a second, as the model's ``params.fps`` allows."""
    loop: bool | None
    """``True`` for a clip whose last frame is its first (``supports_loop``)."""
    replace: str | None
    """A ``retake``'s track: ``video``, ``audio`` or ``both``."""
    resolution: str | None
    """The clip's size, ``720p`` or ``1080p``: one of the model's
    ``params.resolution`` values. The price often goes by it."""
    source_video: SourceRef | None
    """The clip an operation (``extend``, ``retake``, ``video_edit``) works on:
    a litegen generation id, an upload, a URL or base64, as ``source_model``. A
    model may price by it: see ``POST /v1/videos/cost``."""
    time_range: TimeRange | None
    """A ``retake``'s window, or a ``video_edit``'s where the model takes one."""


class VideoMedia(TypedDict):
    """What a finished video is, read from its bytes."""

    duration_s: NotRequired[float | None]
    fps: NotRequired[float | None]
    has_audio: NotRequired[bool | None]
    height: NotRequired[int | None]
    width: NotRequired[int | None]


class VideoSegment(TypedDict):
    """One stretch of a finished operation's clip, in its own seconds."""

    start_s: float
    end_s: float
    origin: SegmentOrigin


class VideoGenerationResponse(TypedDict):
    """Video generation can be async — this is the initial response."""

    id: str
    """Unique generation ID for polling."""
    status: GenerationStatus
    """Current status."""
    model: str
    """The model used."""
    provider: str
    """The provider."""
    progress: int
    """Progress percentage (0-100)."""
    created: int
    """Unix timestamp."""
    error: NotRequired[str | None]
    """Error message if failed."""
    files_deleted_at: NotRequired[str | None]
    """When litegen deleted the files, so that no link to one opens any more
    (``files_deleted_reason`` in ``GET /v1/generations/{id}`` says why). Absent
    while they are kept."""
    files_kept_until: NotRequired[str | None]
    """Until when litegen keeps the files: it deletes them after that. Absent
    where they stay until somebody deletes them, where it kept none, and once
    they are gone."""
    media: NotRequired[VideoMedia | None]
    """What came back, read from the finished video."""
    metadata: NotRequired[dict[str, str] | None]
    """The request's ``metadata``, as sent."""
    segments: NotRequired[list[VideoSegment] | None]
    """An operation's clip, stretch by stretch: from the source or generated.
    Absent on a plain generation."""
    usage: NotRequired[UsageInfo | None]
    """Cost information."""
    video_url: NotRequired[str | None]
    """Video URL when completed."""
    video_url_expires_at: NotRequired[str | None]
    """When ``video_url`` stops working, if it is a signed link
    (``docs/storage-access.md``); poll again for a fresh one."""


WebhookDeliveryStatus = Literal["pending", "delivered", "failed"]
"""Where a webhook delivery stands."""


class WebhookDeliveryState(TypedDict):
    """A key's webhook delivery: one terminal webhook of a job, sent until an
    attempt is answered 2xx or its retries run out (docs/management-api.md, "Key
    webhooks")."""

    delivery_id: str
    """``whd-`` and a UUID: the ``X-Litegen-Delivery-Id`` of every attempt."""
    generation_id: str
    """The job whose webhook this is."""
    status: WebhookDeliveryStatus
    attempts: int
    """The attempts sent in the current series; a redeliver starts a new series
    at 0."""
    next_attempt_at: str
    """When the next attempt is due, while ``pending``."""
    created_at: str
    finished_at: NotRequired[str | None]
    """When it ended (``delivered`` or ``failed``)."""
    last_error: NotRequired[str | None]
    """Why the latest attempt failed, or why the delivery can't be sent."""
    last_status_code: NotRequired[int | None]
    """The latest attempt's HTTP status, when it got an answer."""
    redelivered_at: NotRequired[str | None]
    """When it was last redelivered."""


class WebhookTestResult(TypedDict):
    delivered: bool
    error: NotRequired[str | None]
    status_code: NotRequired[int | None]

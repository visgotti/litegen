"""Unit tests for 3D generation (`client.models3d`), the shared `client.generations`
rows, the `media_type` filter on `client.models.list`, and the lax-mode
dropped-params report. Sync and async clients both; every HTTP call is mocked
with respx.
"""
from __future__ import annotations

import asyncio
import email.utils
import inspect
import json
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any

import pytest
import respx
from httpx import ReadTimeout, Response

from litegen import (
    MODEL3D_DEFAULT_TIMEOUT,
    AsyncLiteGenClient,
    AsyncModel3dJob,
    LiteGenAPIError,
    LiteGenClient,
    LiteGenPollingTimeoutError,
    LiteGenTimeoutError,
    LiteGenValidationError,
    Model3dJob,
    apoll_model3d,
    async_wait_for_model3d_completion,
    poll_model3d,
    wait_for_model3d_completion,
)
from litegen.async_client import _AsyncModels3d
from litegen._core import _parse_dropped_params, _retry_after_seconds
from litegen.client import _Models3dNamespace

from .clients import Both

BASE = "http://localhost:4000"
JOB_ID = "litegen-3d-abc123"
SUBMIT_URL = f"{BASE}/v1/models3d/generations"
STATUS_URL = f"{BASE}/v1/models3d/{JOB_ID}"

GLB = {
    "kind": "mesh",
    "url": "https://cdn.test/litegen/3d/abc/model.glb",
    "format": "glb",
    "size_bytes": 2048,
    "polycount": 12,
}
OBJ = {"kind": "mesh", "url": "https://cdn.test/litegen/3d/abc/model.obj", "format": "obj"}
PREVIEW = {
    "kind": "preview",
    "url": "https://cdn.test/litegen/3d/abc/preview.png",
    "format": "png",
    "width": 512,
    "height": 512,
}
COST = {
    "base_cost_usd": 0.4,
    "markup_usd": 0.0,
    "total_cost_usd": 0.4,
    "tokens_required": 400,
    "cost_source": "estimated",
}
ROW = {
    "id": JOB_ID,
    "model": "mock/mesh-3d",
    "provider": "mock",
    "media_type": "model3d",
    "status": "processing",
    "progress": 33,
    "cost_usd": 0.0,
    "created_at": "2026-10-12T00:00:00Z",
    "key_id": None,
    "provider_job_id": "mock-job-1",
    "result_url": None,
    "error_message": None,
    "completed_at": None,
    "metadata": None,
}
VALIDATION_400 = {
    "error": {
        "type": "validation_error",
        "code": "param_unsupported",
        "message": "rig not supported by 'mock/mesh-3d'",
        "param": "rig",
        "model": "mock/mesh-3d",
    }
}


def _job(status: str, progress: int, **extra: Any) -> dict[str, Any]:
    return {
        "id": JOB_ID,
        "status": status,
        "model": "mock/mesh-3d",
        "provider": "mock",
        "progress": progress,
        "created": 1,
        **extra,
    }


def _mock_job(*updates: dict[str, Any], headers: dict[str, str] | None = None):
    """Mock the submit (answers `pending`) and a status endpoint that walks `updates`."""
    submit = respx.post(SUBMIT_URL).mock(
        return_value=Response(200, json=_job("pending", 0), headers=headers or {})
    )
    status = respx.get(STATUS_URL).mock(
        side_effect=[Response(200, json=u) for u in updates]
    )
    return submit, status


# A full run: two in-flight polls, then completed with one mesh per requested
# container plus a preview.
RUN = (
    _job("processing", 33),
    _job("processing", 66),
    _job("completed", 100, assets=[GLB, OBJ, PREVIEW]),
)


# ─── dropped-params parsing ──────────────────────────────────────────────────


@pytest.mark.parametrize(
    ("value", "expected"),
    [
        (None, []),  # header absent: nothing was dropped
        ("", []),
        ("   ", []),
        ("rig", ["rig"]),
        (
            "rig,symmetry,reference_images[view-top]",
            ["rig", "symmetry", "reference_images[view-top]"],
        ),
        (" rig , symmetry ,, ", ["rig", "symmetry"]),
        # At most 32 names are listed, each 1-64 visible ASCII characters
        # without a comma; every other name is counted in a last "+N more",
        # kept as the last entry. A field inside an object is named by its path.
        (
            "fps,reference_images[0].weight,+2 more",
            ["fps", "reference_images[0].weight", "+2 more"],
        ),
        ("+1 more", ["+1 more"]),
    ],
)
def test_parse_dropped_params(value: str | None, expected: list[str]) -> None:
    assert _parse_dropped_params(value) == expected


# ─── sync ────────────────────────────────────────────────────────────────────


@respx.mock
def test_generate_posts_the_cleaned_body_without_the_polling_knobs() -> None:
    submit, _ = _mock_job(*RUN)
    job = LiteGenClient(api_key="lg-test").models3d.generate(
        model="mock/mesh-3d",
        prompt="a small cube",
        output_formats=["glb", "obj"],
        texture=True,
        seed=None,  # None means "the model's default": stripped, never sent as null
        reference_images=[{"type": "url", "value": "https://x.test/cat.png", "role": "init"}],
        interval=0.0,
        timeout=5.0,
    )
    assert isinstance(job, Model3dJob)
    assert not submit.called, "submission is lazy: nothing is sent before first use"

    assert job.submitted["status"] == "pending"
    sent = submit.calls[0].request
    assert sent.headers["authorization"] == "Bearer lg-test"
    assert json.loads(sent.content) == {
        "model": "mock/mesh-3d",
        "prompt": "a small cube",
        "output_formats": ["glb", "obj"],
        "texture": True,
        "reference_images": [{"type": "url", "value": "https://x.test/cat.png", "role": "init"}],
    }


@respx.mock
def test_an_image_only_request_needs_no_prompt() -> None:
    submit, _ = _mock_job(*RUN)
    LiteGenClient().models3d.generate(
        model="fal/trellis",
        reference_images=[{"type": "url", "value": "https://x.test/chair.png", "role": "init"}],
    ).submitted
    assert "prompt" not in json.loads(submit.calls[0].request.content)


@respx.mock
def test_result_polls_until_completed_and_returns_the_assets() -> None:
    submit, status = _mock_job(*RUN)
    job = LiteGenClient().models3d.generate(model="mock/mesh-3d", prompt="a cube", interval=0.0)
    final = job.result()

    assert final["status"] == "completed"
    assert status.call_count == 3
    assert submit.call_count == 1
    meshes = [a for a in final.get("assets", []) if a["kind"] == "mesh"]
    assert [m["format"] for m in meshes] == ["glb", "obj"]
    assert job.id == JOB_ID


@respx.mock
def test_iterating_the_job_yields_every_update_including_the_terminal_one() -> None:
    _mock_job(*RUN)
    updates = list(
        LiteGenClient().models3d.generate(model="mock/mesh-3d", prompt="a cube", interval=0.0)
    )
    assert [(u["status"], u["progress"]) for u in updates] == [
        ("processing", 33),
        ("processing", 66),
        ("completed", 100),
    ]


@pytest.mark.parametrize(
    "terminal",
    [
        _job("failed", 100, error="mock 3d generation failed (mock/fail-3d always fails)"),
        _job("cancelled", 33),
    ],
    ids=["failed", "cancelled"],
)
@respx.mock
def test_a_failed_or_cancelled_job_is_returned_not_raised(terminal: dict[str, Any]) -> None:
    _, status = _mock_job(_job("processing", 33), terminal, _job("completed", 100, assets=[GLB]))
    final = LiteGenClient().models3d.generate(
        model="mock/fail-3d", prompt="x", interval=0.0
    ).result()
    assert final == terminal
    assert "assets" not in final
    assert status.call_count == 2, "polling stops at the first terminal status"


@respx.mock
def test_estimate_cost_posts_the_same_body_to_the_cost_endpoint() -> None:
    route = respx.post(f"{BASE}/v1/models3d/cost").mock(return_value=Response(200, json=COST))
    est = LiteGenClient().models3d.estimate_cost(
        model="fal/hyper3d-rodin", prompt="a teapot", output_formats=["glb"], rig=None
    )
    assert est["total_cost_usd"] == 0.4
    assert json.loads(route.calls[0].request.content) == {
        "model": "fal/hyper3d-rodin",
        "prompt": "a teapot",
        "output_formats": ["glb"],
    }


@respx.mock
def test_get_status_and_wait_for_completion() -> None:
    respx.get(STATUS_URL).mock(
        side_effect=[
            Response(200, json=_job("processing", 40)),
            Response(200, json=_job("processing", 80)),
            Response(200, json=_job("completed", 100, assets=[GLB])),
        ]
    )
    client = LiteGenClient()
    assert client.models3d.get_status(JOB_ID)["progress"] == 40
    final = client.models3d.wait_for_completion(JOB_ID, interval=0.0)
    assert final["status"] == "completed"
    assert final.get("assets") == [GLB]


@respx.mock
def test_poll_streams_updates_for_an_existing_id() -> None:
    respx.get(STATUS_URL).mock(side_effect=[Response(200, json=u) for u in RUN])
    progress = [u["progress"] for u in LiteGenClient().models3d.poll(JOB_ID, interval=0.0)]
    assert progress == [33, 66, 100]


@respx.mock
def test_ids_are_url_encoded_into_the_path() -> None:
    status = respx.get(url__startswith=f"{BASE}/v1/models3d/").mock(
        return_value=Response(200, json=_job("processing", 1))
    )
    row = respx.get(url__startswith=f"{BASE}/v1/generations/").mock(
        return_value=Response(200, json=ROW)
    )
    client = LiteGenClient()
    client.models3d.get_status("odd/id ?x")
    client.generations.get("odd/id ?x")
    assert status.calls[0].request.url.raw_path == b"/v1/models3d/odd%2Fid%20%3Fx"
    assert row.calls[0].request.url.raw_path == b"/v1/generations/odd%2Fid%20%3Fx"


@respx.mock
def test_a_poll_timeout_names_a_3d_generation() -> None:
    _mock_job(*[_job("processing", 10)] * 1000)
    job = LiteGenClient().models3d.generate(
        model="mock/mesh-3d", prompt="x", interval=0.01, timeout=0.05
    )
    with pytest.raises(LiteGenPollingTimeoutError) as exc:
        job.result()
    err = exc.value
    assert str(err) == f"Polling for 3D generation '{JOB_ID}' timed out (last status: processing)"
    assert err.kind == "3D generation"
    assert err.job_id == JOB_ID
    assert err.video_id == JOB_ID  # back-compat alias
    assert err.last_status == "processing"


@respx.mock
def test_wait_for_completion_timeout_names_a_3d_generation() -> None:
    respx.get(STATUS_URL).mock(return_value=Response(200, json=_job("pending", 0)))
    with pytest.raises(LiteGenPollingTimeoutError) as exc:
        LiteGenClient().models3d.wait_for_completion(JOB_ID, interval=0.01, timeout=0.05)
    assert exc.value.kind == "3D generation"
    assert "3D generation" in str(exc.value)


@respx.mock
def test_a_rate_limited_status_read_is_retried_after_retry_after() -> None:
    # The per-key RPM limit covers status reads too; a 429 mid-wait must not
    # abandon a job that is still running.
    respx.post(SUBMIT_URL).mock(return_value=Response(200, json=_job("pending", 0)))
    status = respx.get(STATUS_URL).mock(
        side_effect=[
            Response(
                429,
                json={"error": {"message": "Rate limit exceeded. Retry after 0 seconds.", "type": "rate_limit_exceeded", "code": 429}},
                headers={"Retry-After": "0"},
            ),
            Response(503, headers={"Retry-After": "0"}),
            Response(200, json=_job("completed", 100, assets=[GLB])),
        ]
    )
    final = LiteGenClient().models3d.generate(
        model="mock/mesh-3d", prompt="x", interval=0.0, timeout=5.0
    ).result()
    assert final["status"] == "completed"
    assert status.call_count == 3


def test_a_rate_limit_error_carries_its_retry_after() -> None:
    assert _retry_after_seconds("2") == 2.0
    assert _retry_after_seconds(" 1.5 ") == 1.5
    assert _retry_after_seconds("-3") == 0.0
    assert _retry_after_seconds("Wed, 21 Oct 2015 07:28:00 GMT") == 0.0, "a date in the past"
    assert 50 < (_retry_after_seconds(_http_date_in(60)) or 0) <= 60
    assert _retry_after_seconds(None) is None
    assert _retry_after_seconds("") is None
    assert _retry_after_seconds("soon") is None


def _http_date_in(seconds: int) -> str:
    return email.utils.formatdate(time.time() + seconds, usegmt=True)


@respx.mock
def test_a_rejected_submit_raises_when_the_job_is_first_used() -> None:
    route = respx.post(SUBMIT_URL).mock(return_value=Response(400, json=VALIDATION_400))
    job = LiteGenClient().models3d.generate(model="mock/mesh-3d", prompt="x", rig=True)
    assert not route.called
    with pytest.raises(LiteGenValidationError) as exc:
        job.result()
    assert exc.value.status == 400
    assert exc.value.code == "param_unsupported"


@respx.mock
def test_a_submit_that_timed_out_is_never_sent_again() -> None:
    # The POST may still have reached the server and started (and billed) a
    # job, so using the handle afterwards must not submit a second one.
    route = respx.post(SUBMIT_URL).mock(side_effect=ReadTimeout("read timed out"))
    job = LiteGenClient().models3d.generate(model="mock/mesh-3d", prompt="x")
    with pytest.raises(LiteGenTimeoutError):
        job.result()
    for use in (lambda: job.id, lambda: job.submitted, lambda: job.dropped_params, job.result):
        with pytest.raises(LiteGenTimeoutError):
            use()
    assert route.call_count == 1


def test_threads_sharing_a_job_submit_it_once() -> None:
    calls = 0
    lined_up = threading.Barrier(4)

    def submit() -> tuple[dict[str, Any], dict[str, str]]:
        nonlocal calls
        calls += 1
        time.sleep(0.05)  # every other thread reaches first use meanwhile
        return _job("pending", 0), {}

    job = Model3dJob(submit, lambda _id: _job("completed", 100), interval=0.0, timeout=5.0)

    def first_use(_: int) -> str:
        lined_up.wait()
        return job.id

    with ThreadPoolExecutor(4) as pool:
        ids = list(pool.map(first_use, range(4)))
    assert ids == [JOB_ID] * 4
    assert calls == 1


@respx.mock
def test_the_job_reports_params_dropped_in_lax_mode() -> None:
    submit, _ = _mock_job(
        *RUN, headers={"X-Litegen-Dropped-Params": "rig,symmetry,reference_images[view-top]"}
    )
    job = LiteGenClient().models3d.generate(
        model="mock/mesh-3d", prompt="x", strict=False, rig=True, symmetry="on"
    )
    # Reading it submits the job, exactly once.
    assert job.dropped_params == ["rig", "symmetry", "reference_images[view-top]"]
    assert job.submitted["id"] == JOB_ID
    assert job.dropped_params == ["rig", "symmetry", "reference_images[view-top]"]
    assert submit.call_count == 1
    assert json.loads(submit.calls[0].request.content)["strict"] is False


@respx.mock
def test_nothing_dropped_means_an_empty_list() -> None:
    _mock_job(*RUN)
    assert LiteGenClient().models3d.generate(model="mock/mesh-3d", prompt="x").dropped_params == []


@respx.mock
def test_models_list_sends_media_type_only_when_given() -> None:
    route = respx.get(f"{BASE}/v1/models").mock(
        return_value=Response(200, json={"object": "list", "data": [{"id": "mock/mesh-3d"}]})
    )
    client = LiteGenClient()
    assert client.models.list(media_type="model3d") == [{"id": "mock/mesh-3d"}]
    client.models.list()
    assert dict(route.calls[0].request.url.params) == {"media_type": "model3d"}
    assert route.calls[1].request.url.query == b""


@respx.mock
def test_generations_list_get_and_cancel() -> None:
    page = {"data": [ROW], "total": 1, "page": 2, "per_page": 10, "total_pages": 1}
    listed = respx.get(f"{BASE}/v1/generations").mock(return_value=Response(200, json=page))
    respx.get(f"{BASE}/v1/generations/{JOB_ID}").mock(return_value=Response(200, json=ROW))
    cancel = respx.patch(f"{BASE}/v1/generations/{JOB_ID}").mock(
        return_value=Response(200, json={**ROW, "status": "cancelled"})
    )
    client = LiteGenClient()

    assert client.generations.list(page=2, per_page=10) == page
    assert dict(listed.calls[0].request.url.params) == {"page": "2", "per_page": "10"}
    assert client.generations.get(JOB_ID)["media_type"] == "model3d"
    assert client.generations.cancel(JOB_ID)["status"] == "cancelled"
    assert json.loads(cancel.calls[0].request.content) == {"status": "cancelled"}


@respx.mock
def test_cancelling_a_finished_job_is_an_api_error() -> None:
    respx.patch(f"{BASE}/v1/generations/{JOB_ID}").mock(
        return_value=Response(
            409,
            json={
                "error": {
                    "message": "Generation cannot be cancelled: not in pending or processing state",
                    "type": "api_error",
                    "code": 409,
                }
            },
        )
    )
    with pytest.raises(LiteGenAPIError) as exc:
        LiteGenClient().generations.cancel(JOB_ID)
    assert exc.value.status == 409
    assert not isinstance(exc.value, LiteGenValidationError)


def test_every_3d_path_defaults_to_the_job_timeout() -> None:
    # Past the server's 2-hour reap age (L19), like every job.
    assert MODEL3D_DEFAULT_TIMEOUT == 2 * 60 * 60 + 5 * 60
    for fn in (
        poll_model3d,
        apoll_model3d,
        wait_for_model3d_completion,
        async_wait_for_model3d_completion,
        Model3dJob.__init__,
        AsyncModel3dJob.__init__,
        _Models3dNamespace.generate,
        _Models3dNamespace.wait_for_completion,
        _Models3dNamespace.poll,
        _AsyncModels3d.generate,
        _AsyncModels3d.wait_for_completion,
        _AsyncModels3d.poll,
    ):
        default = inspect.signature(fn).parameters["timeout"].default
        assert default == MODEL3D_DEFAULT_TIMEOUT, fn.__qualname__


# ─── async ───────────────────────────────────────────────────────────────────


@respx.mock
async def test_async_generate_posts_the_cleaned_body_and_awaits_to_completion() -> None:
    submit, status = _mock_job(*RUN)
    async with AsyncLiteGenClient() as client:
        job = client.models3d.generate(
            model="mock/mesh-3d",
            prompt="a small cube",
            output_formats=["glb", "obj"],
            negative_prompt=None,
            interval=0.0,
            timeout=5.0,
        )
        assert isinstance(job, AsyncModel3dJob)
        assert not submit.called
        final = await job
    assert final["status"] == "completed"
    assert [a["format"] for a in final.get("assets", []) if a["kind"] == "mesh"] == ["glb", "obj"]
    assert status.call_count == 3
    assert json.loads(submit.calls[0].request.content) == {
        "model": "mock/mesh-3d",
        "prompt": "a small cube",
        "output_formats": ["glb", "obj"],
    }


@respx.mock
async def test_async_iteration_yields_every_update_including_the_terminal_one() -> None:
    _mock_job(*RUN)
    async with AsyncLiteGenClient() as client:
        updates = [
            u
            async for u in client.models3d.generate(
                model="mock/mesh-3d", prompt="a cube", interval=0.0
            )
        ]
    assert [u["progress"] for u in updates] == [33, 66, 100]
    assert updates[-1]["status"] == "completed"


@respx.mock
async def test_async_failed_job_is_returned_not_raised() -> None:
    failed = _job("failed", 100, error="mock 3d generation failed")
    _mock_job(_job("processing", 50), failed)
    async with AsyncLiteGenClient() as client:
        final = await client.models3d.generate(model="mock/fail-3d", prompt="x", interval=0.0)
    assert final["status"] == "failed"
    assert final.get("error") == "mock 3d generation failed"


@respx.mock
async def test_async_estimate_status_wait_and_poll() -> None:
    respx.post(f"{BASE}/v1/models3d/cost").mock(return_value=Response(200, json=COST))
    respx.get(STATUS_URL).mock(
        side_effect=[Response(200, json=u) for u in (_job("processing", 40), *RUN, *RUN)]
    )
    async with AsyncLiteGenClient() as client:
        assert (await client.models3d.estimate_cost(model="mock/mesh-3d", prompt="x"))[
            "cost_source"
        ] == "estimated"
        assert (await client.models3d.get_status(JOB_ID))["progress"] == 40
        final = await client.models3d.wait_for_completion(JOB_ID, interval=0.0)
        assert final["status"] == "completed"
        progress = [u["progress"] async for u in client.models3d.poll(JOB_ID, interval=0.0)]
    assert progress == [33, 66, 100]


@respx.mock
async def test_async_poll_timeout_names_a_3d_generation() -> None:
    _mock_job(*[_job("processing", 10)] * 1000)
    async with AsyncLiteGenClient() as client:
        with pytest.raises(LiteGenPollingTimeoutError) as exc:
            await client.models3d.generate(
                model="mock/mesh-3d", prompt="x", interval=0.01, timeout=0.05
            )
    assert str(exc.value) == (
        f"Polling for 3D generation '{JOB_ID}' timed out (last status: processing)"
    )
    assert (exc.value.kind, exc.value.job_id, exc.value.video_id) == (
        "3D generation",
        JOB_ID,
        JOB_ID,
    )


@respx.mock
async def test_async_rejected_submit_raises_when_the_job_is_first_used() -> None:
    respx.post(SUBMIT_URL).mock(return_value=Response(400, json=VALIDATION_400))
    async with AsyncLiteGenClient() as client:
        job = client.models3d.generate(model="mock/mesh-3d", prompt="x", rig=True)
        with pytest.raises(LiteGenValidationError):
            await job


@respx.mock
async def test_async_a_failed_submit_is_not_resent_by_the_next_waiter() -> None:
    route = respx.post(SUBMIT_URL).mock(side_effect=ReadTimeout("read timed out"))
    async with AsyncLiteGenClient() as client:
        job = client.models3d.generate(model="mock/mesh-3d", prompt="x")
        # The coroutines queued on the submit lock see the first one's failure
        # rather than sending the POST again.
        outcomes = await asyncio.gather(
            job.id(), job.dropped_params(), job.submitted, return_exceptions=True
        )
        assert all(isinstance(o, LiteGenTimeoutError) for o in outcomes), outcomes
        with pytest.raises(LiteGenTimeoutError):
            await job
    assert route.call_count == 1


@respx.mock
async def test_async_job_id_and_dropped_params_submit_exactly_once() -> None:
    submit, _ = _mock_job(*RUN, headers={"x-litegen-dropped-params": "rig, symmetry"})
    async with AsyncLiteGenClient() as client:
        job = client.models3d.generate(model="mock/mesh-3d", prompt="x", strict=False, rig=True)
        # Concurrent first use must not start (and bill) a second job.
        job_id, dropped, submitted = await asyncio.gather(
            job.id(), job.dropped_params(), job.submitted
        )
        assert await job.dropped_params() == ["rig", "symmetry"]
    assert (job_id, dropped, submitted["id"]) == (JOB_ID, ["rig", "symmetry"], JOB_ID)
    assert submit.call_count == 1


@respx.mock
async def test_async_models_list_and_generations() -> None:
    models = respx.get(f"{BASE}/v1/models").mock(
        return_value=Response(200, json={"object": "list", "data": [{"id": "mock/mesh-3d"}]})
    )
    page = {"data": [ROW], "total": 1, "page": 1, "per_page": 50, "total_pages": 1}
    listed = respx.get(f"{BASE}/v1/generations").mock(return_value=Response(200, json=page))
    respx.get(f"{BASE}/v1/generations/{JOB_ID}").mock(return_value=Response(200, json=ROW))
    cancel = respx.patch(f"{BASE}/v1/generations/{JOB_ID}").mock(
        return_value=Response(200, json={**ROW, "status": "cancelled"})
    )
    async with AsyncLiteGenClient() as client:
        assert await client.models.list(media_type="model3d") == [{"id": "mock/mesh-3d"}]
        await client.models.list()
        assert await client.generations.list() == page
        assert (await client.generations.get(JOB_ID))["id"] == JOB_ID
        assert (await client.generations.cancel(JOB_ID))["status"] == "cancelled"
    assert dict(models.calls[0].request.url.params) == {"media_type": "model3d"}
    assert models.calls[1].request.url.query == b""
    assert dict(listed.calls[0].request.url.params) == {"page": "1", "per_page": "50"}
    assert json.loads(cancel.calls[0].request.content) == {"status": "cancelled"}


# ─── Mesh conversion (`/v1/utils/models3d/*`) ────────────────────────────────

CONVERT_URL = f"{BASE}/v1/utils/models3d/convert"
FORMATS_URL = f"{BASE}/v1/utils/models3d/formats"
GLB_BYTES = b"glTF\x02\x00\x00\x00"  # magic + version 2: enough for a mocked server


def _obj_response(**headers: str) -> Response:
    return Response(200, content=b"o cube\nv 0.5 -0.5 0.5\n", headers={"content-type": "model/obj", **headers})


@respx.mock
def test_convert_posts_raw_bytes_with_from_and_to_in_the_query() -> None:
    route = respx.post(CONVERT_URL).mock(
        return_value=_obj_response(**{
            "content-disposition": 'attachment; filename="model.obj"',
            "x-litegen-conversion-losses": "materials,uvs",
        })
    )
    out = LiteGenClient().models3d.convert(GLB_BYTES, from_format="glb", to_format="obj")
    sent = route.calls[0].request
    assert dict(sent.url.params) == {"from": "glb", "to": "obj"}
    assert sent.headers["content-type"] == "application/octet-stream"
    assert sent.content == GLB_BYTES  # the file itself, never JSON
    assert out == {
        "content": b"o cube\nv 0.5 -0.5 0.5\n",
        "content_type": "model/obj",
        "filename": "model.obj",
        "format": "obj",
        "losses": ["materials", "uvs"],
        "warnings": [],
    }


@respx.mock
@pytest.mark.parametrize("as_text", [False, True], ids=["Path", "str"])
def test_convert_reads_the_file_a_path_names(both: Both, tmp_path: Path, as_text: bool):
    # `bytes()` of a Path is its name: that went out as the mesh, "not a glb file: 8 bytes".
    route = respx.post(f"{BASE}/v1/utils/models3d/convert").mock(return_value=Response(200, content=b"solid", headers={"content-type": "model/stl"}))
    mesh = tmp_path / "mesh.glb"
    mesh.write_bytes(GLB_BYTES)
    out = both(lambda c: c.models3d.convert(str(mesh) if as_text else mesh, from_format="glb", to_format="stl"))
    assert out["content"] == b"solid"
    assert route.calls.last.request.content == GLB_BYTES
    with pytest.raises(FileNotFoundError):
        both(lambda c: c.models3d.convert(tmp_path / "gone.glb", from_format="glb", to_format="stl"))
    assert route.call_count == 1


@respx.mock
def test_convert_without_loss_or_disposition_headers() -> None:
    # Losses are only sent when something was lost; the name falls back to the
    # server's own pattern.
    respx.post(CONVERT_URL).mock(return_value=_obj_response())
    out = LiteGenClient().models3d.convert(bytearray(GLB_BYTES), from_format="glb", to_format="stl")
    assert out["losses"] == [] and out["filename"] == "model.stl" and out["format"] == "stl"


@respx.mock
def test_convert_asks_for_a_zip_package_and_returns_it_unopened() -> None:
    zip_bytes = b"PK\x03\x04"
    route = respx.post(CONVERT_URL).mock(
        return_value=Response(
            200,
            content=zip_bytes,
            headers={"content-type": "application/zip", "content-disposition": 'attachment; filename="model.obj.zip"'},
        )
    )
    out = LiteGenClient().models3d.convert(GLB_BYTES, from_format="glb", to_format="obj", package="zip")
    assert dict(route.calls[0].request.url.params) == {"from": "glb", "to": "obj", "package": "zip"}
    assert out["content"] == zip_bytes
    assert out["content_type"] == "application/zip"
    assert out["filename"] == "model.obj.zip"
    assert out["format"] == "obj"


@respx.mock
def test_convert_names_a_zip_itself_without_a_disposition_header() -> None:
    respx.post(CONVERT_URL).mock(
        return_value=Response(200, content=b"PK", headers={"content-type": "application/zip"})
    )
    out = LiteGenClient().models3d.convert(GLB_BYTES, from_format="glb", to_format="obj", package="zip")
    assert out["filename"] == "model.obj.zip"


@respx.mock
async def test_async_convert_passes_package_through() -> None:
    route = respx.post(CONVERT_URL).mock(
        return_value=Response(200, content=b"PK", headers={"content-type": "application/zip"})
    )
    async with AsyncLiteGenClient() as client:
        out = await client.models3d.convert(GLB_BYTES, from_format="glb", to_format="obj", package="zip")
    assert route.calls[0].request.url.params["package"] == "zip"
    assert out["filename"] == "model.obj.zip"


@respx.mock
def test_convert_sends_a_frame_for_unitless_containers_only_when_asked() -> None:
    route = respx.post(CONVERT_URL).mock(return_value=_obj_response())
    LiteGenClient().models3d.convert(GLB_BYTES, from_format="glb", to_format="stl", units="mm", up="z")
    LiteGenClient().models3d.convert(GLB_BYTES, from_format="stl", to_format="glb", from_units="in", from_up="z")
    LiteGenClient().models3d.convert(GLB_BYTES, from_format="glb", to_format="obj")
    LiteGenClient().models3d.convert(GLB_BYTES, from_format="glb", to_format="fbx", fbx_color_space="linear")
    sent = [dict(c.request.url.params) for c in route.calls]
    assert sent == [
        {"from": "glb", "to": "stl", "units": "mm", "up": "z"},
        {"from": "stl", "to": "glb", "from_units": "in", "from_up": "z"},
        {"from": "glb", "to": "obj"},
        {"from": "glb", "to": "fbx", "fbx_color_space": "linear"},
    ]


@respx.mock
def test_convert_sends_what_to_do_with_ktx2_textures_only_when_asked() -> None:
    route = respx.post(CONVERT_URL).mock(return_value=_obj_response())
    LiteGenClient().models3d.convert(GLB_BYTES, from_format="glb", to_format="glb", ktx2_textures="keep")
    LiteGenClient().models3d.convert(GLB_BYTES, from_format="glb", to_format="obj", package="zip", ktx2_textures="png")
    LiteGenClient().models3d.convert(GLB_BYTES, from_format="glb", to_format="gltf")
    sent = [dict(c.request.url.params) for c in route.calls]
    assert sent == [
        {"from": "glb", "to": "glb", "ktx2_textures": "keep"},
        {"from": "glb", "to": "obj", "package": "zip", "ktx2_textures": "png"},
        {"from": "glb", "to": "gltf"},
    ]


@respx.mock
def test_convert_sends_light_units_only_when_asked() -> None:
    route = respx.post(CONVERT_URL).mock(return_value=_obj_response())
    LiteGenClient().models3d.convert(GLB_BYTES, from_format="glb", to_format="fbx", fbx_light_units="blender")
    LiteGenClient().models3d.convert(GLB_BYTES, from_format="usdz", to_format="glb", usd_light_units="blender")
    LiteGenClient().models3d.convert(GLB_BYTES, from_format="glb", to_format="fbx")
    sent = [dict(c.request.url.params) for c in route.calls]
    assert sent == [
        {"from": "glb", "to": "fbx", "fbx_light_units": "blender"},
        {"from": "usdz", "to": "glb", "usd_light_units": "blender"},
        {"from": "glb", "to": "fbx"},
    ]


@respx.mock
def test_convert_sends_the_encoding_of_a_written_fbx_only_when_asked() -> None:
    route = respx.post(CONVERT_URL).mock(return_value=_obj_response())
    LiteGenClient().models3d.convert(GLB_BYTES, from_format="glb", to_format="fbx", fbx_encoding="ascii")
    LiteGenClient().models3d.convert(GLB_BYTES, from_format="glb", to_format="fbx")
    sent = [dict(c.request.url.params) for c in route.calls]
    assert sent == [{"from": "glb", "to": "fbx", "fbx_encoding": "ascii"}, {"from": "glb", "to": "fbx"}]


@respx.mock
def test_convert_sends_the_collada_morph_choice_only_when_asked() -> None:
    route = respx.post(CONVERT_URL).mock(return_value=_obj_response())
    LiteGenClient().models3d.convert(GLB_BYTES, from_format="glb", to_format="dae", dae_morphs="keep")
    LiteGenClient().models3d.convert(GLB_BYTES, from_format="glb", to_format="dae", package="zip", dae_morphs="bake")
    LiteGenClient().models3d.convert(GLB_BYTES, from_format="glb", to_format="dae")
    sent = [dict(c.request.url.params) for c in route.calls]
    assert sent == [
        {"from": "glb", "to": "dae", "dae_morphs": "keep"},
        {"from": "glb", "to": "dae", "package": "zip", "dae_morphs": "bake"},
        {"from": "glb", "to": "dae"},
    ]


@respx.mock
async def test_async_convert_sends_the_collada_morph_choice() -> None:
    route = respx.post(CONVERT_URL).mock(return_value=_obj_response())
    async with AsyncLiteGenClient() as client:
        await client.models3d.convert(GLB_BYTES, from_format="glb", to_format="dae", dae_morphs="keep")
    assert route.calls[0].request.url.params["dae_morphs"] == "keep"


@respx.mock
def test_convert_sends_the_usd_choices_only_when_asked() -> None:
    route = respx.post(CONVERT_URL).mock(return_value=_obj_response())
    LiteGenClient().models3d.convert(GLB_BYTES, from_format="glb", to_format="usdz", usdz_root="usdc")
    LiteGenClient().models3d.convert(GLB_BYTES, from_format="glb", to_format="usda", usd_clips="all")
    LiteGenClient().models3d.convert(GLB_BYTES, from_format="glb", to_format="usdz", usdz_root="usda", usd_clips="first")
    LiteGenClient().models3d.convert(GLB_BYTES, from_format="glb", to_format="usdc")
    sent = [dict(c.request.url.params) for c in route.calls]
    assert sent == [
        {"from": "glb", "to": "usdz", "usdz_root": "usdc"},
        {"from": "glb", "to": "usda", "usd_clips": "all"},
        {"from": "glb", "to": "usdz", "usdz_root": "usda", "usd_clips": "first"},
        {"from": "glb", "to": "usdc"},
    ]


@respx.mock
async def test_async_convert_sends_the_usd_choices() -> None:
    route = respx.post(CONVERT_URL).mock(return_value=_obj_response())
    async with AsyncLiteGenClient() as client:
        await client.models3d.convert(GLB_BYTES, from_format="glb", to_format="usdz", usdz_root="usdc", usd_clips="all")
    params = route.calls[0].request.url.params
    assert (params["usdz_root"], params["usd_clips"]) == ("usdc", "all")


@respx.mock
async def test_async_convert_sends_light_units() -> None:
    route = respx.post(CONVERT_URL).mock(return_value=_obj_response())
    async with AsyncLiteGenClient() as client:
        await client.models3d.convert(GLB_BYTES, from_format="glb", to_format="usdz", usd_light_units="blender")
    assert route.calls[0].request.url.params["usd_light_units"] == "blender"


@respx.mock
async def test_async_convert_sends_what_to_do_with_ktx2_textures() -> None:
    route = respx.post(CONVERT_URL).mock(return_value=_obj_response())
    async with AsyncLiteGenClient() as client:
        await client.models3d.convert(GLB_BYTES, from_format="glb", to_format="glb", ktx2_textures="keep")
    assert route.calls[0].request.url.params["ktx2_textures"] == "keep"


@respx.mock
def test_convert_hands_back_what_reading_the_input_said() -> None:
    respx.post(CONVERT_URL).mock(
        return_value=_obj_response(**{
            "x-litegen-conversion-warnings": 'material library "m.mtl" was not supplied; 2 line and 0 point element(s) were skipped',
        })
    )
    out = LiteGenClient().models3d.convert(GLB_BYTES, from_format="obj", to_format="glb")
    assert out["warnings"] == ['material library "m.mtl" was not supplied', "2 line and 0 point element(s) were skipped"]


@respx.mock
def test_convert_rejection_names_the_param() -> None:
    respx.post(CONVERT_URL).mock(
        return_value=Response(
            400,
            json={"error": {
                "code": "format_unsupported",
                "message": "`to` 'fbx' cannot be converted; supported: glb, obj, stl, ply",
                "param": "to",
                "type": "validation_error",
            }},
        )
    )
    with pytest.raises(LiteGenValidationError) as exc:
        LiteGenClient().models3d.convert(GLB_BYTES, from_format="glb", to_format="fbx")
    assert (exc.value.status, exc.value.code, exc.value.param) == (400, "format_unsupported", "to")


@respx.mock
def test_convert_formats_reads_the_converter_capabilities() -> None:
    respx.get(FORMATS_URL).mock(
        return_value=Response(200, json={"formats": ["glb", "obj", "stl", "ply"], "max_input_bytes": 134217728})
    )
    caps = LiteGenClient().models3d.convert_formats()
    assert caps == {"formats": ["glb", "obj", "stl", "ply"], "max_input_bytes": 134217728}


@respx.mock
async def test_async_convert_and_formats() -> None:
    route = respx.post(CONVERT_URL).mock(return_value=_obj_response(**{"x-litegen-conversion-losses": "uvs"}))
    respx.get(FORMATS_URL).mock(return_value=Response(200, json={"formats": ["glb", "obj"], "max_input_bytes": 10}))
    async with AsyncLiteGenClient() as client:
        out = await client.models3d.convert(GLB_BYTES, from_format="glb", to_format="obj")
        caps = await client.models3d.convert_formats()
    assert route.calls[0].request.content == GLB_BYTES
    assert out["losses"] == ["uvs"] and out["filename"] == "model.obj"
    assert caps["formats"] == ["glb", "obj"]

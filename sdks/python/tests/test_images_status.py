"""An image that comes later, and what names a request afterwards."""
from __future__ import annotations

from typing import Any

import httpx
import pytest
import respx

from litegen import LiteGenAPIError, LiteGenPollingTimeoutError, is_accepted, response_meta

from .clients import Both

BASE = "http://localhost:4000"
ACCEPTED = {"id": "litegen-img-1", "object": "image.generation", "status": "processing", "model": "bfl/flux-pro-1.1", "created": 1}
RUNNING = {"id": "litegen-img-1", "status": "processing", "progress": 40, "model": "bfl/flux-pro-1.1", "provider": "bfl", "created": 1, "data": []}
DONE = {**RUNNING, "status": "completed", "progress": 100, "data": [{"index": 0, "url": "https://gw/a.png", "content_type": "image/png"}]}


@respx.mock
def test_it_is_waited_for_by_its_id_and_is_a_picture_like_any_other(both: Both) -> None:
    respx.post(f"{BASE}/v1/images/generations").mock(return_value=httpx.Response(202, json=ACCEPTED))
    reads = respx.get(f"{BASE}/v1/images/litegen-img-1").mock(side_effect=[httpx.Response(200, json=RUNNING), httpx.Response(200, json=DONE)])
    accepted = both(lambda c: c.images.submit(model="bfl/flux-pro-1.1", prompt="a lighthouse"))
    assert is_accepted(accepted)
    image = both(lambda c: c.images.wait_for_completion(accepted["id"], interval=0))
    assert image["data"][0]["url"] == "https://gw/a.png"
    assert reads.call_count == 2


@respx.mock
def test_it_tells_how_far_it_is_and_why_it_failed(both: Both) -> None:
    failed = {**RUNNING, "status": "failed", "error": "content policy"}
    respx.get(f"{BASE}/v1/images/a%2Fb").mock(side_effect=[httpx.Response(200, json=a) for a in (RUNNING, failed, failed)])
    updates: Any = both(lambda c: c.images.poll("a/b", interval=0))
    assert [(u["status"], u["progress"]) for u in updates] == [("processing", 40), ("failed", 40)]
    assert both(lambda c: c.images.get_status("a/b"))["error"] == "content policy"


@respx.mock
def test_a_wait_that_runs_out_calls_it_an_image(both: Both) -> None:
    respx.get(f"{BASE}/v1/images/i1").mock(return_value=httpx.Response(200, json=RUNNING))
    with pytest.raises(LiteGenPollingTimeoutError, match=r"^Polling for image 'i1' timed out"):
        both(lambda c: c.images.wait_for_completion("i1", interval=0.01, timeout=0.05))


@respx.mock
def test_an_error_names_the_generation_and_the_request(both: Both) -> None:
    late = {"error": {"message": "timed out", "type": "vendor_timeout", "code": "vendor_timeout", "retryable": False, "generation_id": "litegen-img-1"}}
    respx.route().mock(side_effect=[httpx.Response(504, json=late, headers={"x-request-id": "req-7"}), httpx.Response(400, json={"error": {}})])
    with pytest.raises(LiteGenAPIError) as exc:
        both(lambda c: c.images.generate(model="m", prompt="x"))
    assert (exc.value.generation_id, exc.value.request_id) == ("litegen-img-1", "req-7")
    with pytest.raises(LiteGenAPIError) as exc:
        both(lambda c: c.images.generate(model="m", prompt="x"))
    assert (exc.value.generation_id, exc.value.request_id) == (None, None)


def test_the_requests_id_is_in_what_the_headers_say() -> None:
    assert response_meta(httpx.Headers({"x-request-id": "order-77"}))["request_id"] == "order-77"
    assert response_meta(httpx.Headers())["request_id"] is None

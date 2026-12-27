"""What one call may say of how it is sent, and whom it is for."""
from __future__ import annotations

from typing import Any

import httpx
import pytest
import respx

from litegen import LiteGenTimeoutError

from .clients import Both

BASE = "http://localhost:4000"
REQUEST = {"model": "m", "prompt": "x"}
IMAGE = {"id": "litegen-img-1", "created": 1, "model": "m", "provider": "p", "data": []}
JOB = {"id": "litegen-job-1", "status": "completed", "progress": 100, "created": 1, "model": "m", "provider": "p"}

# Every call that makes something or prices it.
CALLS = [
    pytest.param(IMAGE, lambda c, **o: c.images.generate(**REQUEST, **o), id="images.generate"),
    pytest.param(IMAGE, lambda c, **o: c.images.submit(**REQUEST, **o), id="images.submit"),
    pytest.param(IMAGE, lambda c, **o: c.images.segment(model="m", image="x", prompts=[], **o), id="images.segment"),
    pytest.param(JOB, lambda c, **o: c.videos.generate(**REQUEST, interval=0, **o), id="videos.generate"),
    pytest.param(JOB, lambda c, **o: c.models3d.generate(**REQUEST, interval=0, **o), id="models3d.generate"),
    pytest.param({}, lambda c, **o: c.images.estimate_cost(**REQUEST, **o), id="images.estimate_cost"),
    pytest.param({}, lambda c, **o: c.videos.estimate_cost(**REQUEST, **o), id="videos.estimate_cost"),
    pytest.param({}, lambda c, **o: c.models3d.estimate_cost(**REQUEST, **o), id="models3d.estimate_cost"),
]


def sent(route: respx.Route, n: int = 0) -> httpx.Request:
    return route.calls[n].request


def raw(request: httpx.Request, name: str) -> bytes | None:
    """A header's bytes as they go out."""
    return next((value for key, value in request.headers.raw if key.lower() == name.encode()), None)


@respx.mock
@pytest.mark.parametrize(("answer", "call"), CALLS)
def test_a_call_says_whom_it_is_for_in_any_alphabet(both: Both, answer: Any, call: Any) -> None:
    route = respx.route().mock(return_value=httpx.Response(200, json=answer))
    both(lambda c: call(c, end_user="李雷 josé", tags=["summer", "été"]))
    assert raw(sent(route), "x-litegen-end-user") == "李雷 josé".encode()
    assert raw(sent(route), "x-litegen-tags") == "summer,été".encode()
    assert b"end_user" not in sent(route).content and b"tags" not in sent(route).content

    both(lambda c: call(c, tags=[]))
    assert raw(route.calls.last.request, "x-litegen-end-user") is None
    assert raw(route.calls.last.request, "x-litegen-tags") is None


@respx.mock
@pytest.mark.parametrize(("answer", "call"), CALLS)
def test_a_calls_own_headers_come_over_the_clients(both: Both, answer: Any, call: Any) -> None:
    route = respx.route().mock(return_value=httpx.Response(200, json=answer))
    both(
        lambda c: call(c, extra_headers={"x-trace": "call", "authorization": "Bearer sk_live_other"}),
        api_key="sk_live_shop", default_headers={"X-Trace": "client", "X-Kept": "yes"},
    )
    headers = sent(route).headers
    assert (headers["x-trace"], headers["x-kept"], headers["authorization"]) == ("call", "yes", "Bearer sk_live_other")
    assert b"extra_headers" not in sent(route).content


@respx.mock
@pytest.mark.parametrize(("answer", "call"), CALLS)
def test_a_call_may_take_less_time_than_the_client_would_give_it(both: Both, answer: Any, call: Any) -> None:
    route = respx.route().mock(return_value=httpx.Response(200, json=answer))
    both(lambda c: call(c, request_timeout=5), timeout=60)
    assert sent(route).extensions["timeout"]["read"] == 5
    assert b"timeout" not in sent(route).content
    both(lambda c: call(c), timeout=60)
    assert route.calls.last.request.extensions["timeout"]["read"] == 60


@respx.mock
def test_a_tag_that_would_come_as_two_is_refused_before_it_is_sent(both: Both) -> None:
    route = respx.route().mock(return_value=httpx.Response(200, json=IMAGE))
    with pytest.raises(ValueError, match="comma"):
        both(lambda c: c.images.generate(**REQUEST, tags=["red, blue"]))
    assert route.call_count == 0
    # One tag given bare isn't taken apart into letters.
    both(lambda c: c.images.generate(**REQUEST, tags="summer"))
    assert raw(sent(route), "x-litegen-tags") == b"summer"


@respx.mock
@pytest.mark.parametrize("family", ["videos", "models3d"])
def test_a_jobs_status_reads_go_as_its_submit_does_but_say_nothing_of_whom_it_is_for(both: Both, family: str) -> None:
    respx.post(f"{BASE}/v1/{family}/generations").mock(return_value=httpx.Response(200, json={**JOB, "status": "processing"}))
    reads = respx.get(f"{BASE}/v1/{family}/litegen-job-1").mock(
        side_effect=[httpx.Response(200, json={**JOB, "status": s}) for s in ("processing", "completed")]
    )
    both(
        lambda c: getattr(c, family).generate(
            **REQUEST, interval=0, end_user="alice", tags=["a"], idempotency_key="k", keep_outputs=False,
            extra_headers={"x-trace": "t"}, request_timeout=5,
        ),
        timeout=60,
    )
    assert reads.call_count == 2
    for call in reads.calls:
        assert call.request.headers["x-trace"] == "t"
        assert call.request.extensions["timeout"]["read"] <= 5
        for name in ("x-litegen-end-user", "x-litegen-tags", "idempotency-key", "x-litegen-keep-outputs"):
            assert name not in call.request.headers


@respx.mock
def test_a_clients_own_headers_never_come_twice(both: Both) -> None:
    route = respx.route().mock(return_value=httpx.Response(200, json={"data": []}))
    both(lambda c: c.models.list(), api_key="sk_live_shop", default_headers={"authorization": "Bearer mine", "content-type": "application/x-json"})
    names = [name.lower() for name, _ in sent(route).headers.raw]
    assert names.count(b"authorization") == names.count(b"content-type") == 1
    assert sent(route).headers["authorization"] == "Bearer mine"


@respx.mock
def test_a_timeout_says_how_long_and_by_which_option(both: Both) -> None:
    respx.route().mock(side_effect=httpx.ReadTimeout("timed out"))
    with pytest.raises(LiteGenTimeoutError, match=r"POST /v1/images/generations within 90 s \(`request_timeout`\).* may still .*billed"):
        both(lambda c: c.images.generate(**REQUEST, request_timeout=90))
    with pytest.raises(LiteGenTimeoutError, match=r"POST /v1/videos/generations within 690 s \(`timeout`\).* may still .*billed"):
        both(lambda c: c.videos.generate(**REQUEST))
    with pytest.raises(LiteGenTimeoutError, match=r"GET /v1/models within 0.5 s \(`timeout`\)\.$"):
        both(lambda c: c.models.list(), timeout=0.5)

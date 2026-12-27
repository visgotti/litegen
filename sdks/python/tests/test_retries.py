"""What is sent again when it fails for the moment, how often and when."""
from __future__ import annotations

import re
from typing import Any

import httpx
import pytest
import respx

from litegen import LiteGenAPIError, LiteGenTimeoutError

from .clients import Both

REQUEST = {"model": "m", "prompt": "x"}
IMAGE = {"id": "litegen-img-1", "created": 1, "model": "m", "provider": "p", "data": []}
JOB = {"id": "litegen-job-1", "status": "completed", "progress": 100, "created": 1, "model": "m", "provider": "p"}


def refusal(status: int, code: str, headers: dict[str, str] | None = None, **more: Any) -> httpx.Response:
    return httpx.Response(status, json={"error": {"message": f"{code}.", "type": "api_error", "code": code, **more}}, headers=headers)


def answers(*given: Any) -> respx.Route:
    """The next of ``given`` to each request, and the last one to all that follow."""
    left = list(given)

    def answer(_request: httpx.Request) -> httpx.Response:
        item = left.pop(0) if len(left) > 1 else left[0]
        if isinstance(item, Exception):
            raise item
        return item

    return respx.route().mock(side_effect=answer)


REFUSED = httpx.ConnectError("[Errno 61] Connection refused")
CUT = httpx.RemoteProtocolError("peer closed connection without sending complete message body")


# ─── Reads ───────────────────────────────────────────────────────────────────


@respx.mock
@pytest.mark.parametrize("failure", [refusal(s, "for_now") for s in (429, 502, 503, 504)] + [REFUSED, CUT, httpx.ReadError("")], ids=repr)
def test_a_read_that_fails_for_the_moment_is_sent_again_twice_at_most(both: Both, pauses: list[float], failure: Any) -> None:
    route = answers(failure, failure, httpx.Response(200, json={"id": "k1"}))
    assert both(lambda c: c.keys.get("k1")) == {"id": "k1"}
    assert route.call_count == 3
    respx.clear()
    route = answers(failure)
    with pytest.raises((LiteGenAPIError, httpx.TransportError)):
        both(lambda c: c.keys.get("k1"))
    assert route.call_count == 3


@respx.mock
@pytest.mark.parametrize("failure", [refusal(s, "no") for s in (400, 401, 403, 404, 409, 422, 500)], ids=lambda r: str(r.status_code))
def test_a_read_that_was_refused_is_not(both: Both, pauses: list[float], failure: httpx.Response) -> None:
    route = answers(failure)
    with pytest.raises(LiteGenAPIError):
        both(lambda c: c.keys.get("k1"))
    assert (route.call_count, pauses) == (1, [])


@respx.mock
@pytest.mark.parametrize(("failure", "times"), [
    (refusal(500, "odd", {"x-should-retry": "true"}), 3),
    (refusal(503, "odd", {"x-should-retry": "false"}), 1),
    (refusal(503, "odd", retryable=False), 1),
    (refusal(500, "odd", retryable=True), 3),
])
def test_what_the_server_says_of_a_failure_goes_over_its_status(both: Both, pauses: list[float], failure: httpx.Response, times: int) -> None:
    route = answers(failure)
    with pytest.raises(LiteGenAPIError):
        both(lambda c: c.keys.get("k1"))
    assert route.call_count == times


@respx.mock
def test_the_pause_is_what_the_server_asks_else_about_half_a_second_then_about_one(both: Both, pauses: list[float]) -> None:
    answers(refusal(429, "slow_down", {"retry-after": "7"}), httpx.Response(200, json={}))
    both(lambda c: c.keys.get("k1"))
    assert pauses == [7]
    respx.clear()
    pauses.clear()
    answers(refusal(503, "busy"))
    with pytest.raises(LiteGenAPIError):
        both(lambda c: c.keys.get("k1"), max_retries=7)
    assert len(pauses) == 7
    for pause, most in zip(pauses, (0.5, 1, 2, 4, 8, 8, 8)):
        assert most * 0.75 <= pause <= most


@respx.mock
def test_a_wait_of_more_than_a_minute_is_left_to_the_caller(both: Both, pauses: list[float]) -> None:
    route = answers(refusal(429, "locked_out", {"retry-after": "840"}))
    with pytest.raises(LiteGenAPIError) as exc:
        both(lambda c: c.keys.get("k1"))
    assert (exc.value.retry_after, route.call_count, pauses) == (840, 1, [])


@respx.mock
def test_a_read_that_took_longer_than_it_may_is_not_sent_again(both: Both, pauses: list[float]) -> None:
    route = answers(httpx.ReadTimeout("timed out"))
    with pytest.raises(LiteGenTimeoutError):
        both(lambda c: c.keys.get("k1"))
    assert route.call_count == 1


@respx.mock
@pytest.mark.parametrize(("max_retries", "times"), [(0, 1), (1, 2), (4, 5), (-1, 1)])
def test_max_retries_says_how_often(both: Both, pauses: list[float], max_retries: int, times: int) -> None:
    route = answers(refusal(503, "busy"))
    with pytest.raises(LiteGenAPIError):
        both(lambda c: c.keys.get("k1"), max_retries=max_retries)
    assert route.call_count == times


@respx.mock
@pytest.mark.parametrize("family", ["images", "videos", "models3d"])
def test_a_price_is_asked_for_as_a_read_is(both: Both, pauses: list[float], family: str) -> None:
    route = answers(refusal(503, "busy"), httpx.Response(200, json={"total_cost_usd": 1}))
    assert both(lambda c: getattr(c, family).estimate_cost(**REQUEST)) == {"total_cost_usd": 1}
    assert route.call_count == 2
    with pytest.raises(LiteGenAPIError):
        respx.clear()
        route = answers(refusal(503, "busy"))
        both(lambda c: getattr(c, family).estimate_cost(**REQUEST, max_retries=0))
    assert route.call_count == 1


@respx.mock
def test_how_the_server_is_now_is_asked_once(both: Both, pauses: list[float]) -> None:
    report = {"status": "degraded", "providers": [], "cache": {"enabled": True}}
    route = answers(httpx.Response(503, json=report))
    assert both(lambda c: c.health.check()) == report
    for probe in (lambda c: c.health.ready(), lambda c: c.health.live()):
        with pytest.raises(LiteGenAPIError):
            both(probe)
    assert route.call_count == 3


@respx.mock
@pytest.mark.parametrize("change", [
    lambda c: c.keys.create("ci"), lambda c: c.keys.revoke("k1"), lambda c: c.limits.set_key("k1", {"max_budget_usd": 5}),
    lambda c: c.generations.cancel("g1"),
])
def test_a_change_is_sent_once_whatever_max_retries_says(both: Both, pauses: list[float], change: Any) -> None:
    route = answers(refusal(503, "busy"))
    with pytest.raises(LiteGenAPIError):
        both(change, max_retries=5)
    assert route.call_count == 1


# ─── What is billed ──────────────────────────────────────────────────────────


def _submitted(job: Any) -> Any:
    return job.submitted


SUBMITS = [
    pytest.param(IMAGE, lambda c, **o: c.images.generate(**REQUEST, **o), id="images.generate"),
    pytest.param(IMAGE, lambda c, **o: c.images.submit(**REQUEST, **o), id="images.submit"),
    pytest.param(IMAGE, lambda c, **o: c.images.segment(model="m", image="x", prompts=[], **o), id="images.segment"),
    pytest.param(JOB, lambda c, **o: _submitted(c.videos.generate(**REQUEST, **o)), id="videos.generate"),
    pytest.param(JOB, lambda c, **o: _submitted(c.models3d.generate(**REQUEST, **o)), id="models3d.generate"),
]


def keys(route: respx.Route) -> list[str | None]:
    return [call.request.headers.get("idempotency-key") for call in route.calls]


@respx.mock
@pytest.mark.parametrize(("answer", "submit"), SUBMITS)
def test_what_is_billed_is_sent_once_unless_its_caller_asks_for_more(both: Both, pauses: list[float], answer: Any, submit: Any) -> None:
    for failure in (refusal(503, "server_at_capacity"), REFUSED, httpx.ReadTimeout("timed out")):
        respx.clear()
        route = answers(failure)
        with pytest.raises((LiteGenAPIError, LiteGenTimeoutError, httpx.TransportError)):
            both(submit)
        assert keys(route) == [None]


@respx.mock
@pytest.mark.parametrize(("answer", "submit"), SUBMITS)
def test_asked_it_is_sent_again_under_one_key_so_that_it_is_made_once(both: Both, pauses: list[float], answer: Any, submit: Any) -> None:
    failures = [refusal(429, "rate_limit_exceeded"), REFUSED, httpx.ReadTimeout("timed out"), refusal(502, "vendor_error", retryable=True)]
    route = answers(*failures, httpx.Response(200, json=answer))
    assert both(lambda c: submit(c, max_retries=4)) == answer
    assert len(keys(route)) == 5 and len(set(keys(route))) == 1
    first = keys(route)[0]
    assert first and re.fullmatch(r"[!-~]{16,255}", first)
    respx.clear()
    route = answers(*failures, httpx.Response(200, json=answer))
    assert both(submit, max_retries=4) == answer
    assert keys(route)[0] != first
    respx.clear()
    route = answers(failures[0])
    with pytest.raises(LiteGenAPIError):
        both(lambda c: submit(c, max_retries=0), max_retries=4)
    assert keys(route) == [None]


@respx.mock
@pytest.mark.parametrize(("answer", "submit"), SUBMITS)
def test_a_key_its_caller_gave_is_kept(both: Both, pauses: list[float], answer: Any, submit: Any) -> None:
    route = answers(refusal(503, "server_at_capacity"), httpx.Response(200, json=answer))
    both(lambda c: submit(c, max_retries=1, idempotency_key="order-77"))
    assert keys(route) == ["order-77", "order-77"]


@respx.mock
@pytest.mark.parametrize(("answer", "submit"), SUBMITS)
def test_one_that_is_still_running_is_waited_for(both: Both, pauses: list[float], answer: Any, submit: Any) -> None:
    running = refusal(409, "idempotency_request_in_progress", {"retry-after": "1"})
    route = answers(CUT, running, running, running, running, httpx.Response(200, json=answer, headers={"idempotent-replayed": "true"}))
    assert both(lambda c: submit(c, max_retries=1)) == answer
    assert route.call_count == 6 and len(set(keys(route))) == 1
    assert pauses[1:] == pytest.approx([2, 2, 2, 2], abs=0.1), "as a job is waited for"


@respx.mock
def test_and_not_without_end(both: Both) -> None:
    route = answers(refusal(409, "idempotency_request_in_progress", {"retry-after": "0"}))
    with pytest.raises(LiteGenAPIError) as exc:
        both(lambda c: c.images.generate(**REQUEST, max_retries=1, request_timeout=0.1))
    assert exc.value.code == "idempotency_request_in_progress"
    assert route.call_count == 4, "each try as long as a try may take"


@respx.mock
@pytest.mark.parametrize("failure", [
    pytest.param(refusal(504, "vendor_timeout", retryable=False), id="the vendor may still be making it"),
    pytest.param(refusal(503, "odd", {"x-should-retry": "false"}), id="the server says so"),
    pytest.param(refusal(400, "prompt_required"), id="refused as it stands"),
    pytest.param(refusal(402, "budget_exceeded"), id="no money for it"),
    pytest.param(refusal(409, "idempotency_key_reused"), id="another request's key"),
    pytest.param(refusal(502, "vendor_error", {"idempotent-replayed": "true", "x-should-retry": "true"}, retryable=True), id="its failure is on record"),
])
def test_it_is_not_sent_again_when(both: Both, pauses: list[float], failure: httpx.Response) -> None:
    route = answers(failure)
    with pytest.raises(LiteGenAPIError):
        both(lambda c: c.images.generate(**REQUEST), max_retries=5)
    assert route.call_count == 1

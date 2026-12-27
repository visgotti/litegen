"""Tests for the polling generators: the generic `poll_job` loop and the video
and 3D wrappers built on it."""
from __future__ import annotations

import enum
import math
import socket
import threading
import time
from collections.abc import Callable, Iterator
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, HTTPServer
from typing import Any

import httpx
import pytest
import respx

from litegen import AsyncLiteGenClient, LiteGenClient
from litegen.errors import LiteGenAPIError, LiteGenConnectionError, LiteGenPollingTimeoutError, LiteGenTimeoutError
from litegen.polling import (
    apoll_job,
    apoll_video,
    async_wait_for_job,
    async_wait_for_video_completion,
    poll_job,
    poll_video,
    wait_for_job,
    wait_for_video_completion,
)


def _sync_status(seq: list[dict[str, Any]]):
    state = {"i": 0}

    def get_status(_id: str) -> dict[str, Any]:
        item = seq[min(state["i"], len(seq) - 1)]
        state["i"] += 1
        return item

    return get_status


def test_poll_video_yields_each_update() -> None:
    seq = [
        {"status": "processing", "progress": 0},
        {"status": "processing", "progress": 50},
        {"status": "completed", "progress": 100},
    ]
    updates = list(poll_video("v1", _sync_status(seq), interval=0))
    assert [u["progress"] for u in updates] == [0, 50, 100]
    assert updates[-1]["status"] == "completed"


def test_wait_for_completion_returns_terminal() -> None:
    seq = [
        {"status": "processing", "progress": 20},
        {"status": "completed", "progress": 100},
    ]
    final = wait_for_video_completion("v1", _sync_status(seq), interval=0)
    assert final["status"] == "completed"
    assert final["progress"] == 100


@pytest.mark.asyncio
async def test_apoll_video_yields_each_update() -> None:
    seq = [
        {"status": "processing", "progress": 10},
        {"status": "completed", "progress": 100},
    ]
    state = {"i": 0}

    async def get_status(_id: str) -> dict[str, Any]:
        item = seq[min(state["i"], len(seq) - 1)]
        state["i"] += 1
        return item

    updates = [u async for u in apoll_video("v1", get_status, interval=0)]
    assert [u["progress"] for u in updates] == [10, 100]

    state["i"] = 0
    final = await async_wait_for_video_completion("v1", get_status, interval=0)
    assert final["status"] == "completed"


# ─── poll_job: the one loop behind every family ──────────────────────────────


@pytest.mark.parametrize("terminal", ["completed", "failed", "cancelled"])
def test_poll_job_stops_at_the_first_terminal_status(terminal: str) -> None:
    calls: list[str] = []
    seq = [{"status": "pending"}, {"status": terminal}, {"status": "processing"}]

    def get_status(job_id: str) -> dict[str, Any]:
        calls.append(job_id)
        return seq[len(calls) - 1]

    updates = list(poll_job("j1", get_status, interval=0))
    assert [u["status"] for u in updates] == ["pending", terminal]
    assert calls == ["j1", "j1"], "no poll after the terminal status"
    assert wait_for_job("j1", _sync_status(seq[:2]), interval=0)["status"] == terminal


def test_poll_job_reads_enum_statuses_too() -> None:
    # Generated-model statuses are Enums; the loop compares their `.value`.
    class Status(enum.Enum):
        COMPLETED = "completed"

    updates = list(poll_job("j1", _sync_status([{"status": Status.COMPLETED}]), interval=0))
    assert len(updates) == 1


def test_poll_job_timeout_names_the_kind() -> None:
    with pytest.raises(LiteGenPollingTimeoutError) as exc:
        list(
            poll_job(
                "j1",
                _sync_status([{"status": "processing"}]),
                interval=0.01,
                timeout=0.05,
                kind="3D generation",
            )
        )
    err = exc.value
    assert str(err) == "Polling for 3D generation 'j1' timed out (last status: processing)"
    assert (err.kind, err.job_id, err.video_id, err.last_status) == (
        "3D generation",
        "j1",
        "j1",
        "processing",
    )


def test_poll_job_defaults_to_the_neutral_word() -> None:
    with pytest.raises(LiteGenPollingTimeoutError, match=r"^Polling for job 'j1' timed out"):
        wait_for_job("j1", _sync_status([{"status": "pending"}]), interval=0.01, timeout=0.05)


class Clock:
    """A clock that only a pause moves on."""

    def __init__(self, monkeypatch: pytest.MonkeyPatch) -> None:
        self.now = 0.0

        async def asleep(seconds: float) -> None:
            self.now += seconds

        monkeypatch.setattr("time.monotonic", lambda: self.now)
        monkeypatch.setattr("time.sleep", lambda seconds: setattr(self, "now", self.now + seconds))
        monkeypatch.setattr("asyncio.sleep", asleep)


@pytest.mark.parametrize("kind", ["sync", "async"])
def test_a_job_is_asked_for_its_state_less_often_the_longer_it_runs(kind: str, monkeypatch: pytest.MonkeyPatch) -> None:
    clock = Clock(monkeypatch)

    def reads(**options: Any) -> list[float]:
        clock.now, at = 0.0, []

        def get_status(_id: str) -> dict[str, Any]:
            at.append(clock.now)
            return {"status": "processing"}

        async def aget_status(job_id: str) -> dict[str, Any]:
            return get_status(job_id)

        with pytest.raises(LiteGenPollingTimeoutError):
            if kind == "sync":
                wait_for_job("j", get_status, timeout=600, **options)
            else:
                # Driven by hand: an event loop would read the clock too.
                try:
                    async_wait_for_job("j", aget_status, timeout=600, **options).send(None)
                except StopIteration:
                    pass
        return at

    at = reads()
    assert at[:11] == [0, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20]
    for before, after in zip(at, at[1:]):
        if before < 580:
            assert after - before == pytest.approx(min(10, max(2, before / 10)))
    assert 70 < len(at) < 85
    assert 597 <= at[-1] <= 600, "just before the wait is over, rather than up to ten seconds after it"

    at = reads(interval=2.0)
    assert (len(at), at[-1]) == (301, 600)


async def test_apoll_job_and_async_wait_for_job() -> None:
    seq = [{"status": "processing", "progress": 50}, {"status": "failed", "progress": 100}]
    state = {"i": 0}

    async def get_status(_id: str) -> dict[str, Any]:
        item = seq[min(state["i"], len(seq) - 1)]
        state["i"] += 1
        return item

    updates = [u async for u in apoll_job("j1", get_status, interval=0, kind="widget")]
    assert [u["status"] for u in updates] == ["processing", "failed"]

    state["i"] = 0
    final = await async_wait_for_job("j1", get_status, interval=0)
    assert final["status"] == "failed"


async def test_apoll_job_timeout_names_the_kind() -> None:
    async def get_status(_id: str) -> dict[str, Any]:
        return {"status": "pending"}

    with pytest.raises(LiteGenPollingTimeoutError) as exc:
        await async_wait_for_job("j1", get_status, interval=0.01, timeout=0.05, kind="widget")
    assert str(exc.value) == "Polling for widget 'j1' timed out (last status: pending)"


# ─── the video wrappers behave exactly as before ─────────────────────────────


def test_video_timeouts_still_read_as_a_video() -> None:
    with pytest.raises(LiteGenPollingTimeoutError) as exc:
        wait_for_video_completion(
            "v1", _sync_status([{"status": "processing"}]), interval=0.01, timeout=0.05
        )
    err = exc.value
    assert str(err) == "Polling for video 'v1' timed out (last status: processing)"
    assert (err.kind, err.video_id, err.job_id) == ("video", "v1", "v1")

    with pytest.raises(LiteGenPollingTimeoutError, match=r"^Polling for video 'v1'"):
        list(poll_video("v1", _sync_status([{"status": "pending"}]), interval=0.01, timeout=0.05))


async def test_async_video_timeouts_still_read_as_a_video() -> None:
    async def get_status(_id: str) -> dict[str, Any]:
        return {"status": "processing"}

    with pytest.raises(LiteGenPollingTimeoutError) as exc:
        await async_wait_for_video_completion("v1", get_status, interval=0.01, timeout=0.05)
    assert str(exc.value) == "Polling for video 'v1' timed out (last status: processing)"

    with pytest.raises(LiteGenPollingTimeoutError, match=r"^Polling for video 'v1'"):
        _ = [u async for u in apoll_video("v1", get_status, interval=0.01, timeout=0.05)]


def test_polling_timeout_error_keeps_its_original_two_argument_form() -> None:
    err = LiteGenPollingTimeoutError("v1", "processing")
    assert str(err) == "Polling for video 'v1' timed out (last status: processing)"
    assert (err.video_id, err.job_id, err.kind, err.last_status) == (
        "v1",
        "v1",
        "video",
        "processing",
    )
    assert str(LiteGenPollingTimeoutError("v1")) == "Polling for video 'v1' timed out"
    # The keyword it shipped with still works.
    by_keyword = LiteGenPollingTimeoutError(video_id="v1", last_status="processing")
    assert str(by_keyword) == str(err)
    assert (by_keyword.video_id, by_keyword.job_id) == ("v1", "v1")
    with pytest.raises(TypeError):
        LiteGenPollingTimeoutError("v1", video_id="v2")
    with pytest.raises(TypeError):
        LiteGenPollingTimeoutError()


# ─── transient status-read failures are ridden out ───────────────────────────


def _flaky_status(seq: list[Any]):
    """A get_status that raises each exception in ``seq`` and returns each
    mapping, in order; the last item repeats."""
    state = {"calls": 0}

    def get_status(_id: str) -> dict[str, Any]:
        item = seq[min(state["calls"], len(seq) - 1)]
        state["calls"] += 1
        if isinstance(item, Exception):
            raise item
        return item

    return get_status, state


def _transient() -> list[Exception]:
    return [
        LiteGenAPIError(429, "Rate limit exceeded", retry_after=0.0),
        LiteGenAPIError(503, "at capacity"),
        LiteGenTimeoutError("read timed out"),
        httpx.ConnectError("connection refused"),
    ]


def test_poll_job_rides_out_a_rate_limit_a_503_a_timeout_and_a_dropped_connection() -> None:
    # Over a 30-minute 3D wait one of these is likely, and raising it would
    # abandon a job that keeps running (and billing) on the server.
    seq = [*_transient(), {"status": "processing"}, *_transient(), {"status": "completed"}]
    get_status, state = _flaky_status(seq)
    updates = list(poll_job("j1", get_status, interval=0, timeout=5))
    assert [u["status"] for u in updates] == ["processing", "completed"]
    assert state["calls"] == len(seq)


@pytest.mark.parametrize("status", [400, 401, 403, 404, 409])
def test_poll_job_raises_a_client_error_at_once(status: int) -> None:
    get_status, state = _flaky_status([LiteGenAPIError(status, "no")])
    with pytest.raises(LiteGenAPIError) as exc:
        list(poll_job("j1", get_status, interval=0, timeout=5))
    assert exc.value.status == status
    assert state["calls"] == 1


def test_poll_job_gives_up_after_five_failures_in_a_row() -> None:
    get_status, state = _flaky_status([LiteGenAPIError(502, "bad gateway")])
    with pytest.raises(LiteGenAPIError) as exc:
        list(poll_job("j1", get_status, interval=0, timeout=5))
    assert exc.value.status == 502
    assert state["calls"] == 6, "the first read and five retries"


def test_poll_job_waits_out_retry_after_only_until_its_deadline() -> None:
    limited = LiteGenAPIError(429, "Rate limit exceeded", retry_after=30.0)
    get_status, _ = _flaky_status([{"status": "processing"}, limited])
    started = time.monotonic()
    with pytest.raises(LiteGenPollingTimeoutError) as exc:
        list(poll_job("j1", get_status, interval=0, timeout=0.2))
    assert time.monotonic() - started < 2, "slept the full Retry-After past the deadline"
    assert exc.value.last_status == "processing"
    assert exc.value.__cause__ is limited


async def test_apoll_job_rides_out_transient_failures_and_gives_up_on_a_run() -> None:
    seq = [*_transient(), {"status": "completed"}]
    state = {"calls": 0}

    async def get_status(_id: str) -> dict[str, Any]:
        item = seq[min(state["calls"], len(seq) - 1)]
        state["calls"] += 1
        if isinstance(item, Exception):
            raise item
        return item

    final = await async_wait_for_job("j1", get_status, interval=0, timeout=5)
    assert final["status"] == "completed"

    async def always_down(_id: str) -> dict[str, Any]:
        state["calls"] += 1
        raise LiteGenAPIError(500, "boom")

    state["calls"] = 0
    with pytest.raises(LiteGenAPIError):
        await async_wait_for_job("j1", always_down, interval=0, timeout=5)
    assert state["calls"] == 6


# ─── on a real connection ────────────────────────────────────────────────────


@contextmanager
def _server(*answers: Callable[[BaseHTTPRequestHandler], None]) -> Iterator[str]:
    """A server that gives each request the next of ``answers``."""
    left = iter(answers)

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self) -> None:
            next(left)(self)

        def log_message(self, *_args: Any) -> None:
            pass

    with HTTPServer(("127.0.0.1", 0), Handler) as server:
        threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.01}, daemon=True).start()
        yield f"http://127.0.0.1:{server.server_port}"
        server.shutdown()


def _says(body: bytes, *, status: int = 200, length: int | None = None) -> Callable[[BaseHTTPRequestHandler], None]:
    """Answers ``body``, and breaks off when ``length`` promises more of it."""

    def answer(request: BaseHTTPRequestHandler) -> None:
        request.send_response(status)
        request.send_header("content-type", "application/json")
        request.send_header("content-length", str(length or len(body)))
        request.end_headers()
        request.wfile.write(body)

    return answer


BROKEN_OFF = [_says(b'{"id":"v1","sta', status=status, length=100) for status in (200, 503)]
COMPLETED = _says(b'{"id":"v1","status":"completed"}')


def test_a_status_read_whose_body_breaks_off_is_a_dropped_connection() -> None:
    with _server(*BROKEN_OFF, COMPLETED) as base_url, LiteGenClient(base_url=base_url, max_retries=0) as client:
        with pytest.raises(LiteGenConnectionError) as exc:
            client.videos.get_status("v1")
        assert isinstance(exc.value.__cause__, httpx.RemoteProtocolError)
    with _server(*BROKEN_OFF, COMPLETED) as base_url, LiteGenClient(base_url=base_url) as client:
        assert client.videos.wait_for_completion("v1", interval=0)["status"] == "completed"


async def test_async_a_status_read_whose_body_breaks_off_is_a_dropped_connection() -> None:
    with _server(*BROKEN_OFF, COMPLETED) as base_url:
        async with AsyncLiteGenClient(base_url=base_url) as client:
            assert (await client.videos.wait_for_completion("v1", interval=0))["status"] == "completed"


def test_a_wait_may_be_without_end() -> None:
    # No limit of the client's either: a socket takes no infinite timeout.
    with _server(COMPLETED) as base_url, LiteGenClient(base_url=base_url, timeout=None) as client:
        assert client.videos.wait_for_completion("v1", timeout=math.inf)["status"] == "completed"


async def test_async_a_wait_may_be_without_end() -> None:
    with _server(COMPLETED) as base_url:
        async with AsyncLiteGenClient(base_url=base_url, timeout=None) as client:
            assert (await client.videos.wait_for_completion("v1", timeout=math.inf))["status"] == "completed"


# ─── a poll's own timeout bounds each status read ────────────────────────────


@pytest.fixture
def silent_server() -> Iterator[str]:
    """A server that takes a connection and never answers."""
    with socket.create_server(("127.0.0.1", 0)) as listening:
        yield f"http://127.0.0.1:{listening.getsockname()[1]}"


def test_a_poll_ends_at_its_timeout_though_a_status_read_hangs(silent_server: str) -> None:
    # One read could take the client's whole request timeout, 11.5
    # minutes by default (3 s here, so a failure is quick to see).
    client = LiteGenClient(base_url=silent_server, timeout=3)
    started = time.monotonic()
    with pytest.raises(LiteGenPollingTimeoutError):
        client.videos.wait_for_completion("v1", interval=0, timeout=0.3)
    assert time.monotonic() - started < 2


async def test_async_a_poll_ends_at_its_timeout_though_a_status_read_hangs(silent_server: str) -> None:
    async with AsyncLiteGenClient(base_url=silent_server, timeout=3) as client:
        started = time.monotonic()
        with pytest.raises(LiteGenPollingTimeoutError):
            await client.models3d.wait_for_completion("g1", interval=0, timeout=0.3)
        assert time.monotonic() - started < 2


@respx.mock
def test_a_read_outside_a_poll_keeps_the_clients_own_timeout() -> None:
    route = respx.get("http://localhost:4000/v1/videos/v1").mock(
        return_value=httpx.Response(200, json={"id": "v1", "status": "completed"})
    )
    client = LiteGenClient(timeout=60)
    client.videos.wait_for_completion("v1", interval=0, timeout=5)
    assert route.calls.last.request.extensions["timeout"]["read"] <= 5
    client.videos.get_status("v1")
    assert route.calls.last.request.extensions["timeout"]["read"] == 60
    # A poll with more time than a request may take never lengthens the request.
    client.videos.wait_for_completion("v1", interval=0, timeout=7500)
    assert route.calls.last.request.extensions["timeout"]["read"] == 60


@respx.mock
def test_what_runs_between_two_updates_keeps_the_clients_own_timeout() -> None:
    status = respx.get("http://localhost:4000/v1/videos/v1").mock(
        side_effect=[httpx.Response(200, json={"id": "v1", "status": s}) for s in ("processing", "completed")]
    )
    live = respx.get("http://localhost:4000/health/live").mock(return_value=httpx.Response(200, json={}))
    client = LiteGenClient(timeout=60)
    for _ in client.videos.poll("v1", interval=0, timeout=5):
        client.health.live()
    assert status.call_count == 2
    assert {c.request.extensions["timeout"]["read"] for c in live.calls} == {60}

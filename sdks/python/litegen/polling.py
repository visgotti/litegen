"""Polling helpers for LiteGen's async jobs (video and 3D generation).

There is no SSE on the wire: a job is submitted, then its status endpoint is
polled until the job reaches a terminal status. :func:`poll_job` and its async
twin :func:`apoll_job` are that loop, and :class:`_Wait` everything they decide:
they differ only in how they read and sleep. The per-family
helpers (``poll_video``, ``poll_model3d``, …) are thin instantiations of it that
fix only the word a timeout reports and, for 3D, the default timeout, so a new
async media family gets polling by wrapping it the same way.
"""
from __future__ import annotations

import asyncio
import math
import time
from contextlib import contextmanager
from contextvars import ContextVar
from typing import (
    Any,
    AsyncIterator,
    Awaitable,
    Callable,
    Generic,
    Iterator,
    Mapping,
    TypeVar,
    cast,
)

import httpx

from ._waits import SHORTEST_PAUSE, pause_after
from .errors import LiteGenAPIError, LiteGenPollingTimeoutError, LiteGenTimeoutError
from .types import Model3dGenerationResponse, VideoGenerationResponse

_TERMINAL = {"completed", "failed", "cancelled"}

# Any job response will do: the loop only ever reads its "status" key.
_JobT = TypeVar("_JobT", bound=Mapping[str, Any])

# What a 3D timeout calls itself, shared so every 3D path (the poll generator
# and the blocking wait) reports the same word.
_MODEL3D_KIND = "3D generation"

# Default client-side timeout for any job, in seconds: 2 hours 5 minutes. The
# server fails a job still running after 2 hours itself (MAX_ACTIVE_AGE_SECS in
# litegen-core/src/proxy/poller.rs), so a wait this long always ends on a
# terminal status. Giving up sooner buys nothing: a client-side timeout does not
# stop the server-side job, which goes on to complete (and be billed) with
# nobody waiting for it.
JOB_DEFAULT_TIMEOUT = 2 * 60 * 60 + 5 * 60.0

# A 3D job's: the same as every job's.
MODEL3D_DEFAULT_TIMEOUT = JOB_DEFAULT_TIMEOUT

# Consecutive failed status reads a poll rides out before raising the last one.
# A status read is a GET, safe to repeat, and over a 30-minute 3D wait a
# rate-limit 429, a 503 while the proxy sheds load, or a dropped connection is
# likely; giving up on one throws away a job that keeps running, and billing,
# on the server.
_MAX_POLL_RETRIES = 5
_MAX_RETRY_DELAY = 30.0


def _retry_delay(err: Exception, failures: int, interval: float) -> float | None:
    """Seconds to wait before reading the status again after ``err``, the
    ``failures``-th failure in a row, or ``None`` when ``err`` is final."""
    if isinstance(err, LiteGenAPIError):
        if err.status != 429 and err.status < 500:
            return None
        if err.retry_after is not None:
            return err.retry_after
    elif not isinstance(err, (LiteGenTimeoutError, httpx.TransportError)):
        return None
    return min(interval * 2 ** (failures - 1), _MAX_RETRY_DELAY)


# When the poll that is reading a status now ends (`time.monotonic`).
_READING_UNTIL: ContextVar[float | None] = ContextVar("litegen_reading_until", default=None)


def reading_for_a_poll() -> bool:
    """Whether a poll's status read is under way: the poll reads again itself
    when it fails, so the client doesn't."""
    return _READING_UNTIL.get() is not None


def time_left() -> float | None:
    """Seconds left to the poll whose status read is under way, or ``None``
    outside one and in one without end. The clients cut the read's own timeout
    to it, so that a read which hangs can't outlast the poll."""
    until = _READING_UNTIL.get()
    return None if until is None or until == math.inf else max(0.0, until - time.monotonic())


class _Wait(Generic[_JobT]):
    """One wait for a job: when it ends, its last update, and the status reads
    that failed in a row."""

    def __init__(self, job_id: str, *, interval: float | None, timeout: float, kind: str) -> None:
        self._job_id = job_id
        self._interval = interval
        self._kind = kind
        self._began = time.monotonic()
        self._ends = self._began + timeout
        self._last: _JobT | None = None
        self._failures = 0
        self._last_error: Exception | None = None

    @contextmanager
    def reading(self) -> Iterator[None]:
        """Around one status read: raises when the time is up, and gives the
        read no longer than what is left."""
        if time.monotonic() > self._ends:
            raise LiteGenPollingTimeoutError(
                self._job_id, _status_value(self._last), kind=self._kind
            ) from self._last_error
        token = _READING_UNTIL.set(self._ends)
        try:
            yield
        finally:
            _READING_UNTIL.reset(token)

    def failed(self, err: Exception) -> float:
        """Seconds to wait before the next read, after one that raised ``err``;
        raises ``err`` when another read wouldn't help."""
        self._failures += 1
        delay = _retry_delay(err, self._failures, SHORTEST_PAUSE if self._interval is None else self._interval)
        if delay is None or self._failures > _MAX_POLL_RETRIES:
            raise err
        self._last_error = err
        return min(delay, max(0.0, self._ends - time.monotonic()))

    def got(self, update: _JobT) -> bool:
        """Keep an update; whether it is the job's last."""
        self._last, self._failures, self._last_error = update, 0, None
        return _status_value(update) in _TERMINAL

    def pause(self) -> float:
        """Seconds until the next read, after one that found the job still running."""
        if self._interval is not None:
            return self._interval
        now = time.monotonic()
        return pause_after(now - self._began, self._ends - now)


def poll_job(
    job_id: str,
    get_status: Callable[[str], _JobT],
    *,
    interval: float | None = None,
    timeout: float = JOB_DEFAULT_TIMEOUT,
    kind: str = "job",
) -> Iterator[_JobT]:
    """Yield each status update for any async job, including the terminal one.

    ``get_status`` fetches the job's current state by id; anything that returns
    a mapping with a ``status`` key works. ``progress`` is LiteGen's unified
    0-100 value across every provider and modality, so this loop behaves the
    same for video and 3D: providers that don't report fine-grained progress
    simply step toward 100. Iteration stops after the first terminal status
    (``completed`` / ``failed`` / ``cancelled``), which is the last value
    yielded. A ``failed`` job is yielded like any other update, never raised.

    A status read that fails transiently (a 429 or 5xx, a timeout, a dropped
    connection) is retried, after the server's ``Retry-After`` when it sent
    one, up to five times in a row; any other error is raised at once.

    Raises :class:`~litegen.errors.LiteGenPollingTimeoutError`, naming ``kind``
    in its message, once ``timeout`` seconds pass without a terminal status.
    That stops the polling, not the job. A client's status read is given no
    longer than what is left of ``timeout``.

    ``interval`` is how many seconds pass between two reads. Left out, they are
    2 for the first 20 seconds, and then a tenth of the time waited so far, at
    most 10: a job of ten minutes is read some 77 times.
    """
    wait: _Wait[_JobT] = _Wait(job_id, interval=interval, timeout=timeout, kind=kind)
    done = False
    while not done:
        try:
            with wait.reading():
                update = get_status(job_id)
        except Exception as e:
            time.sleep(wait.failed(e))
            continue
        done = wait.got(update)
        yield update
        if not done:
            time.sleep(wait.pause())


async def apoll_job(
    job_id: str,
    get_status: Callable[[str], Awaitable[_JobT]],
    *,
    interval: float | None = None,
    timeout: float = JOB_DEFAULT_TIMEOUT,
    kind: str = "job",
) -> AsyncIterator[_JobT]:
    """Async version of :func:`poll_job`: drive it with ``async for``."""
    wait: _Wait[_JobT] = _Wait(job_id, interval=interval, timeout=timeout, kind=kind)
    done = False
    while not done:
        try:
            with wait.reading():
                update = await get_status(job_id)
        except Exception as e:
            await asyncio.sleep(wait.failed(e))
            continue
        done = wait.got(update)
        yield update
        if not done:
            await asyncio.sleep(wait.pause())


def wait_for_job(
    job_id: str,
    get_status: Callable[[str], _JobT],
    *,
    interval: float | None = None,
    timeout: float = JOB_DEFAULT_TIMEOUT,
    kind: str = "job",
) -> _JobT:
    """Poll until the job reaches a terminal status, then return that final update."""
    last: _JobT | None = None
    for last in poll_job(
        job_id, get_status, interval=interval, timeout=timeout, kind=kind
    ):
        pass
    # poll_job yields at least once before it can finish without raising.
    return cast(_JobT, last)


async def async_wait_for_job(
    job_id: str,
    get_status: Callable[[str], Awaitable[_JobT]],
    *,
    interval: float | None = None,
    timeout: float = JOB_DEFAULT_TIMEOUT,
    kind: str = "job",
) -> _JobT:
    """Async version of :func:`wait_for_job`."""
    last: _JobT | None = None
    async for last in apoll_job(
        job_id, get_status, interval=interval, timeout=timeout, kind=kind
    ):
        pass
    # apoll_job yields at least once before it can finish without raising.
    return cast(_JobT, last)


# ─── Video ───────────────────────────────────────────────────────────────────


def poll_video(
    video_id: str,
    get_status: Callable[[str], VideoGenerationResponse],
    *,
    interval: float | None = None,
    timeout: float = JOB_DEFAULT_TIMEOUT,
) -> Iterator[VideoGenerationResponse]:
    """Yield each status update for a video job, including the terminal one.

    Drive it with a ``for`` loop::

        for update in client.videos.poll(job["id"]):
            print(update["status"], update["progress"])

    ``progress`` is LiteGen's unified 0-100 value; providers that don't report
    fine-grained progress simply step toward 100, so this loop behaves the same
    across every provider. Iteration stops after the first terminal status
    (``completed`` / ``failed`` / ``cancelled``).
    """
    return poll_job(video_id, get_status, interval=interval, timeout=timeout, kind="video")


def apoll_video(
    video_id: str,
    get_status: Callable[[str], Awaitable[VideoGenerationResponse]],
    *,
    interval: float | None = None,
    timeout: float = JOB_DEFAULT_TIMEOUT,
) -> AsyncIterator[VideoGenerationResponse]:
    """Async version of :func:`poll_video` — drive with ``async for``."""
    return apoll_job(video_id, get_status, interval=interval, timeout=timeout, kind="video")


def wait_for_video_completion(
    video_id: str,
    get_status: Callable[[str], VideoGenerationResponse],
    *,
    interval: float | None = None,
    timeout: float = JOB_DEFAULT_TIMEOUT,
) -> VideoGenerationResponse:
    """Synchronously poll until the video reaches a terminal status."""
    return wait_for_job(video_id, get_status, interval=interval, timeout=timeout, kind="video")


async def async_wait_for_video_completion(
    video_id: str,
    get_status: Callable[[str], Awaitable[VideoGenerationResponse]],
    *,
    interval: float | None = None,
    timeout: float = JOB_DEFAULT_TIMEOUT,
) -> VideoGenerationResponse:
    """Async version of `wait_for_video_completion`."""
    return await async_wait_for_job(
        video_id, get_status, interval=interval, timeout=timeout, kind="video"
    )


# ─── 3D ──────────────────────────────────────────────────────────────────────


def poll_model3d(
    generation_id: str,
    get_status: Callable[[str], Model3dGenerationResponse],
    *,
    interval: float | None = None,
    timeout: float = MODEL3D_DEFAULT_TIMEOUT,
) -> Iterator[Model3dGenerationResponse]:
    """Yield each status update for a 3D generation, including the terminal one::

        for update in client.models3d.poll(job["id"]):
            print(update["status"], update["progress"])

    This is :func:`poll_job` with the 3D defaults: a timeout of 2 hours 5
    minutes (:data:`MODEL3D_DEFAULT_TIMEOUT`), reported as a "3D generation"
    when hit.
    """
    return poll_job(
        generation_id, get_status, interval=interval, timeout=timeout, kind=_MODEL3D_KIND
    )


def apoll_model3d(
    generation_id: str,
    get_status: Callable[[str], Awaitable[Model3dGenerationResponse]],
    *,
    interval: float | None = None,
    timeout: float = MODEL3D_DEFAULT_TIMEOUT,
) -> AsyncIterator[Model3dGenerationResponse]:
    """Async version of :func:`poll_model3d`: drive it with ``async for``."""
    return apoll_job(
        generation_id, get_status, interval=interval, timeout=timeout, kind=_MODEL3D_KIND
    )


def wait_for_model3d_completion(
    generation_id: str,
    get_status: Callable[[str], Model3dGenerationResponse],
    *,
    interval: float | None = None,
    timeout: float = MODEL3D_DEFAULT_TIMEOUT,
) -> Model3dGenerationResponse:
    """Poll until the 3D generation reaches a terminal status; return the final update."""
    return wait_for_job(
        generation_id, get_status, interval=interval, timeout=timeout, kind=_MODEL3D_KIND
    )


async def async_wait_for_model3d_completion(
    generation_id: str,
    get_status: Callable[[str], Awaitable[Model3dGenerationResponse]],
    *,
    interval: float | None = None,
    timeout: float = MODEL3D_DEFAULT_TIMEOUT,
) -> Model3dGenerationResponse:
    """Async version of :func:`wait_for_model3d_completion`."""
    return await async_wait_for_job(
        generation_id, get_status, interval=interval, timeout=timeout, kind=_MODEL3D_KIND
    )


def _status_value(payload: Mapping[str, Any] | None) -> str | None:
    if payload is None:
        return None
    status = payload.get("status")
    return getattr(status, "value", status if isinstance(status, str) else None)

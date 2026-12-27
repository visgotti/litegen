"""The handles ``videos.generate`` and ``models3d.generate`` return.

A job is submitted on first use, by one POST however many threads or coroutines
get there together, and never by a second: a POST that failed, or that its
caller stopped waiting for, may still have started the job, and another one
would start, and bill, another job.
"""
from __future__ import annotations

import asyncio
import threading
from typing import Any, AsyncIterator, Awaitable, Callable, Generator, Generic, Iterator, Mapping, TypeVar

from ._core import _DROPPED_PARAMS_HEADER, _parse_dropped_params
from .errors import LiteGenError
from .polling import _MODEL3D_KIND, JOB_DEFAULT_TIMEOUT, apoll_job, poll_job
from .types import Model3dGenerationResponse, VideoGenerationResponse

_JobT = TypeVar("_JobT", bound=Mapping[str, Any])


class _Job(Generic[_JobT]):
    _kind = "job"

    def __init__(
        self,
        submit: Callable[[], tuple[_JobT, Mapping[str, str]]],
        get_status: Callable[[str], _JobT],
        *,
        interval: float | None = None,
        timeout: float = JOB_DEFAULT_TIMEOUT,
    ) -> None:
        # `submit` returns the response headers alongside the body because the
        # dropped-params report travels in a header.
        self._submit = submit
        self._get_status = get_status
        self._interval = interval
        self._timeout = timeout
        self._submit_lock = threading.Lock()
        self._submitted: _JobT | None = None
        self._submit_error: Exception | None = None
        self._dropped_params: list[str] = []

    def _ensure_submitted(self) -> _JobT:
        with self._submit_lock:
            if self._submit_error is not None:
                raise self._submit_error
            if self._submitted is None:
                try:
                    body, headers = self._submit()
                except Exception as e:
                    self._submit_error = e
                    raise
                except BaseException:
                    # Ctrl-C, say: the server may have the request already.
                    self._submit_error = LiteGenError(
                        "the request that submits this job was interrupted, and may have started it: "
                        "look for it with generations.list(), or call generate() again for another job"
                    )
                    raise
                self._dropped_params = _parse_dropped_params(headers.get(_DROPPED_PARAMS_HEADER))
                self._submitted = body
            return self._submitted

    @property
    def submitted(self) -> _JobT:
        """The initial submit response (id, status) — does not wait for completion."""
        return self._ensure_submitted()

    @property
    def id(self) -> str:
        """The generation id. Submits the job first if it hasn't been yet."""
        return str(self._ensure_submitted()["id"])

    @property
    def dropped_params(self) -> list[str]:
        """What the server dropped rather than refused, because the request set
        ``strict=False``: params the model does not take and fields the request
        has no such name for (one inside an object by its path,
        ``animations[0].duration``); ``[]`` when nothing was dropped. A last
        ``+N more`` counts names past the 32 the header lists. Submits the job
        first if it hasn't been yet."""
        self._ensure_submitted()
        return list(self._dropped_params)

    def __iter__(self) -> Iterator[_JobT]:
        return poll_job(
            self._ensure_submitted()["id"], self._get_status,
            interval=self._interval, timeout=self._timeout, kind=self._kind,
        )

    def result(self) -> _JobT:
        """Block until the job reaches a terminal status; return the final job."""
        last = self._ensure_submitted()
        for last in self:
            pass
        return last


class VideoJob(_Job[VideoGenerationResponse]):
    """Handle returned by ``client.videos.generate``.

    Video generation is asynchronous on the server, so this handle lets you
    either block for the finished job or stream progress as it runs::

        # block until the video is done (or failed) — returns the final job
        video = client.videos.generate(prompt="...", model="...").result()
        print(video["video_url"])

        # …or stream progress (each update carries the unified 0-100 progress)
        for update in client.videos.generate(prompt="...", model="..."):
            print(update["status"], update["progress"])

    There's no SSE on the wire — it submits then polls under the hood.
    ``job.submitted`` returns the initial submit response (id, status) without
    waiting, and ``job.id`` its id (e.g. for ``client.generations.cancel``).
    Submission is lazy and memoized: the POST fires on first use.
    ``job.dropped_params`` names any params lax mode (``strict=False``) dropped.
    """

    _kind = "video"


class Model3dJob(_Job[Model3dGenerationResponse]):
    """Handle returned by ``client.models3d.generate``.

    3D generation is always asynchronous on the server, so, like
    :class:`VideoJob`, this handle lets you block for the finished job or
    stream progress as it runs::

        # block until the job is terminal; returns the final state
        final = client.models3d.generate(model="fal/hyper3d-rodin", prompt="a teapot").result()
        meshes = [a for a in final.get("assets", []) if a["kind"] == "mesh"]

        # …or stream progress (each update carries the unified 0-100 progress)
        for update in client.models3d.generate(model="...", prompt="..."):
            print(update["status"], update["progress"])

    A ``failed`` or ``cancelled`` job is returned like a completed one, not
    raised: check ``final["status"]``, and ``final.get("error")`` for why.

    ``job.submitted`` returns the initial submit response without waiting,
    ``job.id`` its id (e.g. for ``client.generations.cancel``), and
    ``job.dropped_params`` the params lax mode dropped. Submission is lazy and
    memoized: the POST fires on first use, which is also where a rejected
    request raises (e.g. :class:`~litegen.errors.LiteGenValidationError`).
    """

    _kind = _MODEL3D_KIND


# Submits whose waiter was cancelled run on; an event loop keeps no reference
# of its own to a task.
_SENDING: set[asyncio.Future[Any]] = set()


class _AsyncJob(Generic[_JobT]):
    _kind = "job"

    def __init__(
        self,
        submit: Callable[[], Awaitable[tuple[_JobT, Mapping[str, str]]]],
        get_status: Callable[[str], Awaitable[_JobT]],
        *,
        interval: float | None = None,
        timeout: float = JOB_DEFAULT_TIMEOUT,
    ) -> None:
        self._submit = submit
        self._get_status = get_status
        self._interval = interval
        self._timeout = timeout
        self._sending: asyncio.Future[_JobT] | None = None
        self._dropped_params: list[str] = []

    async def _send(self) -> _JobT:
        body, headers = await self._submit()
        self._dropped_params = _parse_dropped_params(headers.get(_DROPPED_PARAMS_HEADER))
        return body

    async def _ensure_submitted(self) -> _JobT:
        if self._sending is None:
            self._sending = asyncio.ensure_future(self._send())
            _SENDING.add(self._sending)
            self._sending.add_done_callback(_sent)
        # Shielded: cancelling a waiter (`asyncio.wait_for(job.submitted, 5)`)
        # ends its wait, not the request, whose answer the next use gets.
        return await asyncio.shield(self._sending)

    @property
    def submitted(self) -> Awaitable[_JobT]:
        """Awaitable resolving to the initial submit response (id, status)."""
        return self._ensure_submitted()

    async def id(self) -> str:
        """The generation id. Submits the job first if it hasn't been yet."""
        return str((await self._ensure_submitted())["id"])

    async def dropped_params(self) -> list[str]:
        """What the server dropped rather than refused, because the request set
        ``strict=False``: params the model does not take and fields the request
        has no such name for (one inside an object by its path,
        ``animations[0].duration``); ``[]`` when nothing was dropped. A last
        ``+N more`` counts names past the 32 the header lists. A method, not a
        property, because it submits the job first if it hasn't been yet."""
        await self._ensure_submitted()
        return list(self._dropped_params)

    def __await__(self) -> Generator[Any, None, _JobT]:
        return self._result().__await__()

    async def _result(self) -> _JobT:
        last = await self._ensure_submitted()
        async for last in self._stream():
            pass
        return last

    def __aiter__(self) -> AsyncIterator[_JobT]:
        return self._stream()

    async def _stream(self) -> AsyncIterator[_JobT]:
        job = await self._ensure_submitted()
        async for update in apoll_job(
            job["id"], self._get_status, interval=self._interval, timeout=self._timeout, kind=self._kind
        ):
            yield update


def _sent(sending: asyncio.Future[Any]) -> None:
    _SENDING.discard(sending)
    # Read here, since nobody else may be left to read a failure.
    if not sending.cancelled():
        sending.exception()


class AsyncVideoJob(_AsyncJob[VideoGenerationResponse]):
    """Awaitable, async-iterable handle returned by ``client.videos.generate``.

    Video generation is asynchronous on the server, so this handle mirrors the
    sync :class:`~litegen.client.VideoJob`::

        # await → the final completed / failed job (submits + polls under the hood)
        video = await client.videos.generate(prompt="...", model="...")
        print(video["video_url"])

        # …or stream progress (each update carries the unified 0-100 progress)
        async for update in client.videos.generate(prompt="...", model="..."):
            print(update["status"], update["progress"])

    There's no SSE on the wire. ``await job.submitted`` returns the initial
    submit response (id, status) without waiting, and ``await job.id()`` its id.
    Submission is lazy and memoized: the POST fires on first use. ``await
    job.dropped_params()`` names any params lax mode (``strict=False``) dropped.
    """

    _kind = "video"


class AsyncModel3dJob(_AsyncJob[Model3dGenerationResponse]):
    """Awaitable, async-iterable handle returned by ``client.models3d.generate``.

    3D generation is always asynchronous on the server, so this handle mirrors
    the sync :class:`~litegen.client.Model3dJob`::

        # await → the final job (submits + polls under the hood)
        final = await client.models3d.generate(model="fal/hyper3d-rodin", prompt="a teapot")
        meshes = [a for a in final.get("assets", []) if a["kind"] == "mesh"]

        # …or stream progress (each update carries the unified 0-100 progress)
        async for update in client.models3d.generate(model="...", prompt="..."):
            print(update["status"], update["progress"])

    A ``failed`` or ``cancelled`` job is returned, not raised. ``await
    job.submitted`` returns the initial submit response without waiting, ``await
    job.id()`` its id, and ``await job.dropped_params()`` what lax mode dropped.
    Submission is lazy and memoized: the POST fires on first use.
    """

    _kind = _MODEL3D_KIND

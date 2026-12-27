"""Public error types raised by the LiteGen SDK."""
from __future__ import annotations

from typing import Any, Mapping

import httpx


class LiteGenError(Exception):
    """Base class for all SDK errors."""


class LiteGenAPIError(LiteGenError):
    """Raised when the API returns a non-2xx response.

    On a validation error, ``param`` names the request field at fault
    (``"output_formats"``, ``"reference_images"``, ``"prompt"``, …) and ``model``
    the model the request named. Branch on ``code`` and ``param`` rather than
    parsing the message. ``retry_after`` is the wait, in seconds, the server's
    ``Retry-After`` header asked for (a 429 or 503), else ``None``; on a 503
    ``circuit_open`` it is when the first deployment's breaker closes.

    When a vendor refused or failed the request (``type`` ``vendor_rejected``
    or ``vendor_error``), ``provider_error`` is the vendor's own answer —
    ``{"status", "code", "message"}``. ``retryable`` says whether the same
    request may work later: a vendor's 5xx, 429 or timeout, or a model route
    whose deployments were passed over (503 ``circuit_open``: every circuit
    breaker open), but not a refusal. The server sends it on every vendor and
    router error; ``None`` when it did not say. ``headers`` are the error
    response's — the rate limit a 429 reports, for one (see
    :func:`litegen.response_meta`). ``body`` is the error response's body
    parsed as JSON, when it was JSON (what the server answered with the
    status), else ``None``.

    ``request_id`` is this request's id, from the answer's ``X-Request-Id``:
    every line the server logged about it has the same one, so name it when you
    ask whoever runs the gateway. ``generation_id`` is the generation the
    request made, when it came as far as a vendor: its row is
    ``logs.get(generation_id)``. On an image's 504 ``vendor_timeout`` whose job
    runs on, it is the picture to come:
    ``images.wait_for_completion(generation_id)``. Either is ``None`` when the
    server didn't say.
    """

    def __init__(
        self,
        status: int,
        message: str,
        *,
        type: str = "api_error",
        code: str | None = None,
        provider_error: Any = None,
        param: str | None = None,
        model: str | None = None,
        retry_after: float | None = None,
        retryable: bool | None = None,
        headers: Mapping[str, str] | None = None,
        body: Any = None,
        generation_id: str | None = None,
    ) -> None:
        super().__init__(message)
        self.status = status
        self.type = type
        self.code = code
        self.provider_error = provider_error
        self.param = param
        self.model = model
        self.retry_after = retry_after
        self.retryable = retryable
        self.headers = headers
        self.body = body
        self.request_id = headers.get("x-request-id") if headers is not None else None
        self.generation_id = generation_id


class LiteGenValidationError(LiteGenAPIError):
    """Raised when the server refuses the request as it stands: a 400, 404, 410
    or 422 of ``type`` ``validation_error``. Sending it again won't help. Any
    other status is a plain :class:`LiteGenAPIError`, whatever its type."""


class LiteGenConnectionError(LiteGenError, httpx.TransportError):
    """Raised when a request got no answer, or only the beginning of one: nobody
    listens at ``base_url``, or the connection was cut. ``__cause__`` is what
    httpx raised. A request cut off after it was sent may have run all the same.
    """


class LiteGenTimeoutError(LiteGenError):
    """Raised when a request took longer than its ``timeout``. A billed one may
    still finish on the server."""


class LiteGenPollingTimeoutError(LiteGenError):
    """Raised when polling an async job (a video, a 3D generation, …) exceeds its timeout.

    Only the client gave up: the job itself keeps running on the server, and it
    can still complete — and be billed — after this is raised. Resume with the
    family's ``wait_for_completion(job_id)``, or stop it with
    ``client.generations.cancel(job_id)``.
    """

    def __init__(
        self,
        job_id: str | None = None,
        last_status: str | None = None,
        kind: str = "video",
        *,
        video_id: str | None = None,
    ) -> None:
        # `kind` is what timed out, as it reads in the message: "video",
        # "3D generation", or "job" from the generic poller. It is a trailing
        # argument defaulting to "video" because this error shipped as
        # `(video_id, last_status)`, and those callers must keep producing the
        # exact message they always did — `video_id=` by keyword included.
        if video_id is not None:
            if job_id is not None:
                raise TypeError("pass the id once: job_id, or its older name video_id")
            job_id = video_id
        if job_id is None:
            raise TypeError("LiteGenPollingTimeoutError needs the id of the job that timed out")
        suffix = f" (last status: {last_status})" if last_status else ""
        super().__init__(f"Polling for {kind} '{job_id}' timed out{suffix}")
        self.job_id = job_id
        self.kind = kind
        self.last_status = last_status
        # Back-compat alias from when only videos could time out. It holds the
        # id of whatever was polled, 3D generations included.
        self.video_id = job_id

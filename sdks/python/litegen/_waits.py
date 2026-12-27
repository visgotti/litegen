"""How long the clients wait before they ask again, and when they do."""
from __future__ import annotations

import math
import random
import time
import uuid

from .errors import LiteGenAPIError, LiteGenConnectionError, LiteGenError, LiteGenTimeoutError

# ─── Something that takes its time ───────────────────────────────────────────

# The pause between two reads of a job that has just begun, in seconds.
SHORTEST_PAUSE = 2.0
_LONGEST_PAUSE = 10.0


def pause_after(waited: float, left: float = math.inf) -> float:
    """How long to pause between two reads of something that has been waited for
    ``waited`` seconds: ever longer, since what has taken minutes may take
    minutes more, and each read counts against the key's rate limit. A wait that
    ends in ``left`` seconds has its last read shortly before then, not after."""
    pause = min(_LONGEST_PAUSE, max(SHORTEST_PAUSE, waited / 10))
    return min(pause, max(SHORTEST_PAUSE, left - SHORTEST_PAUSE))


# ─── A request that failed ───────────────────────────────────────────────────

# How often a read is sent again when ``max_retries`` doesn't say.
READ_RETRIES = 2

_FIRST_RETRY = 0.5
_LONGEST_RETRY = 8.0

# The longest ``Retry-After`` waited out. A server that asks for more is heard
# by the caller, who may have better to do.
_LONGEST_ASKED = 60.0

# What says that the server, or a proxy before it, can't answer now but may in
# a moment.
_PASSING = {429, 502, 503, 504}


def _is_still_running(err: LiteGenError) -> bool:
    """Whether the server says that the request under this Idempotency-Key is still running."""
    return isinstance(err, LiteGenAPIError) and err.status == 409 and err.code == "idempotency_request_in_progress"


def _may_pass(err: LiteGenAPIError) -> bool:
    """Whether the same request may work when it is sent again: by what the
    server says of it, else by the status."""
    headers = err.headers or {}
    if headers.get("idempotent-replayed") == "true":
        return False  # a failure on record under its key is the answer to that key from now on
    said = headers.get("x-should-retry")
    if said in ("true", "false"):
        return said == "true"
    if err.retryable is not None:
        return err.retryable
    return err.status in _PASSING or _is_still_running(err)


class Tries:
    """The tries of one request: whether it is sent again after one that failed, and when.

    What is ``billed`` goes under one Idempotency-Key, so it is made once
    however often it is sent, and whoever asks under the key gets its answer.
    """

    def __init__(self, max_retries: int, *, timeout: float | None, billed: bool) -> None:
        self._left = max_retries
        self._retries = max_retries
        self._timeout = math.inf if timeout is None else timeout
        self._billed = billed
        self._since = time.monotonic()

    def failed(self, err: LiteGenError) -> float:
        """Seconds to wait before sending the request again, after a try that
        raised ``err``; raises ``err`` when it isn't to be."""
        if self._retries > 0 and _is_still_running(err):
            # The server is at work on what an earlier try brought it. Its
            # answer is this try's too, waited for as long as a try may take.
            waited = time.monotonic() - self._since
            if waited < self._timeout:
                asked = err.retry_after if isinstance(err, LiteGenAPIError) else None
                return max(asked or 0.0, min(pause_after(waited), self._timeout - waited))
        pause = self._pause(err) if self._left > 0 else None
        if pause is None:
            raise err
        self._left -= 1
        self._since = time.monotonic() + pause
        return pause

    def _pause(self, err: LiteGenError) -> float | None:
        if isinstance(err, LiteGenAPIError):
            if not _may_pass(err):
                return None
            if err.retry_after is not None:
                return err.retry_after if err.retry_after <= _LONGEST_ASKED else None
        elif isinstance(err, LiteGenTimeoutError):
            # The caller said how long to wait. What is billed is made all the
            # same, and is there for whoever asks under its key.
            if not self._billed:
                return None
        elif not isinstance(err, LiteGenConnectionError):
            return None
        pause = min(_FIRST_RETRY * 2 ** (self._retries - self._left), _LONGEST_RETRY)
        # Up to a quarter less, so that clients cut off together don't all come back at once.
        return pause * (1 - random.random() / 4)


def new_idempotency_key() -> str:
    """An ``Idempotency-Key`` nobody has used."""
    return f"litegen-sdk-{uuid.uuid4()}"

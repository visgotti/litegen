"""What both clients share that isn't a route: headers, queries, reading an
answer and raising an error.

The routes are in ``async_client.py``, and ``client.py`` is generated from it."""
from __future__ import annotations

import asyncio
import email.utils
import os
import re
import time
from contextlib import contextmanager
from pathlib import Path
from typing import TYPE_CHECKING, Any, Callable, Iterator, Literal, Mapping, NoReturn, Sequence, Union
from urllib.parse import quote

import httpx

from .errors import LiteGenAPIError, LiteGenConnectionError, LiteGenError, LiteGenTimeoutError, LiteGenValidationError
from .polling import time_left
from .types import ImageGenerationAccepted, Model3dConversion, Model3dFormat, RateLimit, ResponseMeta

if TYPE_CHECKING:
    from typing_extensions import TypeIs

# How long a request may take by default, in seconds: 11.5 minutes. A
# synchronous call can keep the server busy for three vendor attempts of up to
# 120 s each (``server.vendor_timeout_secs``), after fetching a 3D operation's
# URL source for up to 300 s, and a client that gives up first loses an answer
# the server is still producing, and billing.
DEFAULT_TIMEOUT = 300 + 3 * 120 + 30.0


# ─── The connection ──────────────────────────────────────────────────────────


def _base_url(given: str | None) -> str:
    """The address, without the ``/v1`` that OpenAI's client is given with it:
    every path here begins with one."""
    return (given or os.environ.get("LITEGEN_BASE_URL") or "http://localhost:4000").rstrip("/").removesuffix("/v1")


def _api_key(given: str | None, default_headers: Mapping[str, str] | None) -> str | None:
    """The key a client signs with: the one given, else ``LITEGEN_API_KEY``, but
    none beside a person's session. The server reads a key first, so it would
    act for the key."""
    cookies = (value for name, value in (default_headers or {}).items() if name.lower() == "cookie")
    if given or any(re.search(r"(?:^|;)\s*litegen_session=", cookie) for cookie in cookies):
        return given or None
    return os.environ.get("LITEGEN_API_KEY")


def _headers(*given: Mapping[str, str] | None) -> httpx.Headers:
    """These headers, a later one in place of an earlier of the same name,
    whatever case the two are written in. Values are sent in UTF-8, which is
    how litegen reads them."""
    headers = httpx.Headers()
    for some in given:
        headers.update(httpx.Headers(some, encoding="utf-8"))
    return headers


def _client_headers(api_key: str | None, default_headers: Mapping[str, str] | None) -> httpx.Headers:
    key = {"Authorization": f"Bearer {api_key}"} if api_key else None
    return _headers({"Content-Type": "application/json"}, key, default_headers)


# ``on_response`` sees every response, errors included, before it is read: for
# the headers no method returns (``response_meta``).
OnResponse = Callable[[httpx.Response], None]


def _hooks(on_response: OnResponse | None) -> dict[str, list[Callable[..., Any]]] | None:
    return {"response": [on_response]} if on_response else None


def _async_hooks(on_response: OnResponse | None) -> dict[str, list[Callable[..., Any]]] | None:
    if on_response is None:
        return None

    async def seen(resp: httpx.Response) -> None:
        on_response(resp)

    return {"response": [seen]}


def _reason(err: Exception) -> str:
    """What the system says of a connection that failed, from under the layers
    that report it: the async client's own words are "All connection attempts
    failed"."""
    under: BaseException | None = err if isinstance(err, httpx.NetworkError) else None
    for _ in range(8):  # an error raised twice can be its own context
        if under is None:
            break
        if isinstance(under, OSError) and under.errno is not None:
            return f"{type(under).__name__}: {under}"
        first = next(iter(getattr(under, "exceptions", ())), None)  # of the addresses a name stands for
        under = first or under.__cause__ or under.__context__
    return str(err) or type(err).__name__


# What a billed request that got no whole answer may have come to.
_MADE_ALL_THE_SAME = "may still be made there, and billed: its row is in `logs.list()`."
# What an address is, more often than not, that answers and isn't the API's.
_THE_DASHBOARDS = "the dashboard's, beside which the API is often at /api"


@contextmanager
def _connection(base_url: str, method: str, path: str, timeout: httpx.Timeout, *, option: str, billed: bool) -> Iterator[None]:
    """Says of a connection that failed what it was for: to which address, or
    how long it was given (``timeout``, which ``option`` sets)."""
    try:
        yield
    except httpx.LocalProtocolError:
        raise  # a request nobody could send, such as a header with a line break in it
    except httpx.TransportError as e:
        # httpx times each part of a request by itself.
        longest = max((part for part in timeout.as_dict().values() if part is not None), default=0)
        cant_reach = f"Can't reach LiteGen at {base_url} (`base_url`)"
        if isinstance(e, (httpx.ConnectTimeout, httpx.PoolTimeout)):
            raise LiteGenTimeoutError(f"{cant_reach}: no connection came about within {longest:g} s (`{option}`)") from e
        if isinstance(e, (httpx.ConnectError, httpx.ProxyError, httpx.UnsupportedProtocol)):
            raise LiteGenConnectionError(f"{cant_reach}: {_reason(e)}") from e
        # From here on the request may have arrived.
        made_all_the_same = f". It {_MADE_ALL_THE_SAME}" if billed else ""
        if isinstance(e, httpx.TimeoutException):
            late = f"LiteGen didn't answer {method} {path.partition('?')[0]} within {longest:g} s (`{option}`)"
            raise LiteGenTimeoutError(f"{late}{made_all_the_same or '.'}") from e
        reason = _reason(e)
        raise LiteGenConnectionError(
            f"The connection to LiteGen at {base_url} was cut: {reason.rstrip('.') if billed else reason}{made_all_the_same}"
        ) from e


def _within_the_poll(timeout: httpx.Timeout) -> httpx.Timeout:
    """``timeout``, cut to what the poll reading a status now has left."""
    left = time_left()
    if left is None:
        return timeout
    return httpx.Timeout(**{part: left if allowed is None else min(allowed, left) for part, allowed in timeout.as_dict().items()})


# ─── Reading an answer ───────────────────────────────────────────────────────


# What a route answers with: ``json``, which is parsed, a ``csv`` file, or a
# ``file`` of whatever kind.
Gives = Literal["json", "csv", "file"]


def _read_answer(
    resp: httpx.Response, answer_on: tuple[int, ...] = (), *, gives: Gives = "json", base_url: str = "", billed: bool = False
) -> tuple[Any, httpx.Headers]:
    """The body, as the route ``gives`` it, and the headers of an answer;
    anything but a 2xx raises. ``answer_on`` names error statuses whose body may
    be the route's documented answer (see :func:`_is_answer`), returned instead."""
    if not resp.is_success and not (resp.status_code in answer_on and _is_answer(resp)):
        _raise_for_status(resp, base_url, billed)
    page = "html" in resp.headers.get("content-type", "")
    # An answer with no body (204) is none, whatever the route.
    if gives == "file" or not resp.content or (gives == "csv" and not page):
        return resp.content, resp.headers
    asked = f"{resp.request.method} {resp.request.url.path}"
    not_the_apis = f"{asked} was answered with a web page, not with {gives.upper()}: {base_url} (`base_url`) isn't the API's address. It may be {_THE_DASHBOARDS}."
    if gives == "csv":
        raise LiteGenError(not_the_apis)
    try:
        return resp.json(), resp.headers
    except ValueError as e:
        if not page:
            not_the_apis = f"{asked} wasn't answered with JSON, so {base_url} (`base_url`) may not be the API's address: {_plain_text(resp)!r}"
        raise LiteGenError(not_the_apis) from e


def _is_answer(resp: httpx.Response) -> bool:
    """Whether an error status carries the route's documented answer rather
    than an error: a JSON object that isn't litegen's ``{"error": …}``, such as
    the report ``GET /health`` sends with its 503."""
    if not resp.headers.get("content-type", "").startswith("application/json"):
        return False
    try:
        body = resp.json()
    except ValueError:
        return False
    return isinstance(body, dict) and "error" not in body


def _raise_for_status(resp: httpx.Response, base_url: str = "", billed: bool = False) -> NoReturn:
    body: Any = None
    try:
        body = resp.json()
    except ValueError:
        pass  # a framework's or a proxy's own answer
    said = body.get("error") if isinstance(body, dict) else None
    detail: dict[str, Any] = said if isinstance(said, dict) else {}
    message = detail.get("message") or _plain_text(resp) or f"HTTP {resp.status_code} {resp.reason_phrase}".strip()
    if resp.has_redirect_location:
        # Something in front of litegen answered (a proxy sending http:// to
        # https://, usually), so nothing the call asked for was done.
        message = (
            f"HTTP {resp.status_code}: redirected to {resp.headers['location']}, which is not followed, "
            "so the request did nothing: set base_url to the address that answers"
        )
    elif not isinstance(said, dict) and resp.status_code in (404, 405) and not resp.history:
        message = f"{message.rstrip('.')}, and not in LiteGen's words: {base_url} (`base_url`) may not be the API's address, but {_THE_DASHBOARDS}."
    elif not isinstance(said, dict) and billed and resp.status_code > 500 and resp.status_code != 503:
        # A proxy that waited less long than litegen takes. One that is at its
        # own limits (503) passes nothing on.
        message = f"{message.rstrip('.')}. If the request arrived, it {_MADE_ALL_THE_SAME}"
    err_type = detail.get("type") or "api_error"
    code = detail.get("code")
    provider_error = detail.get("provider_error")
    # The validator names the offending field and the model alongside the code.
    param = detail.get("param")
    model = detail.get("model")
    # By the status too: a server at capacity has answered 503 with this type.
    refused = err_type == "validation_error" and resp.status_code in (400, 404, 410, 422)
    cls = LiteGenValidationError if refused else LiteGenAPIError
    raise cls(
        resp.status_code,
        message,
        type=err_type,
        code=str(code) if code is not None else None,
        provider_error=provider_error,
        param=param if isinstance(param, str) else None,
        model=model if isinstance(model, str) else None,
        retry_after=_retry_after_seconds(resp.headers.get("retry-after")),
        retryable=detail.get("retryable") if isinstance(detail.get("retryable"), bool) else None,
        headers=resp.headers,
        body=body,
        generation_id=detail.get("generation_id") if isinstance(detail.get("generation_id"), str) else None,
    )


def _plain_text(resp: httpx.Response) -> str:
    """An error body's own words: a proxy's web page says nothing its status doesn't."""
    if "html" in resp.headers.get("content-type", ""):
        return ""
    text = resp.text.strip()
    return f"{text[:500]}…" if len(text) > 500 else text


def _retry_after_seconds(value: str | None) -> float | None:
    """A ``Retry-After`` header (delta-seconds or an HTTP date) in seconds."""
    if not value:
        return None
    try:
        return max(0.0, float(value))
    except ValueError:
        pass
    try:
        at = email.utils.parsedate_to_datetime(value)
    except (TypeError, ValueError):
        return None
    return max(0.0, at.timestamp() - time.time())


def _id(row: Mapping[str, Any]) -> Any:
    """What tells the rows of most lists apart."""
    return row.get("id")


def _rows(body: Any) -> Any:
    """The list a ``{"data": […]}`` answer holds."""
    return body["data"] if isinstance(body, dict) and "data" in body else body


def _pages(body: Any, headers: Mapping[str, str]) -> int:
    """How many pages a list has. Most say so in their answer. One whose answer has
    nothing but rows brings 10,000 at once unless it is asked for fewer, and says
    while there are more (``X-Litegen-Truncated: 10000 of 12345``): those are its
    next pages. An answer that says neither is all of it."""
    if isinstance(body, dict) and "total_pages" in body:
        return int(body["total_pages"])
    total = headers.get("x-litegen-truncated", "").rpartition(" of ")[2]
    return -(-int(total) // 10_000) if total.isdigit() else 1


def is_accepted(resp: Mapping[str, Any]) -> TypeIs[ImageGenerationAccepted]:
    """Whether ``images.submit`` answered with the generation to come
    (``object: "image.generation"``, status ``processing``) rather than the
    image; ``images.wait_for_completion(resp["id"])`` waits for it."""
    return resp.get("object") == "image.generation"


# With `strict=False` (lax mode) the server drops params the model does not take,
# and fields the request has no such name for (one inside an object by its path,
# "reference_images[0].weight"), instead of refusing the request, and names them
# in this header, comma-joined: "rig,symmetry,reference_images[view-top]". The
# generation POSTs send it (the image 202 included), and so do the three /cost
# quotes and the segmentation. At most 32 names are listed; a last "+N more"
# counts the rest. It is absent when nothing was dropped (litegen-core's
# validator `dropped_header`).
_DROPPED_PARAMS_HEADER = "x-litegen-dropped-params"


def _parse_dropped_params(value: str | None) -> list[str]:
    """Split an ``X-Litegen-Dropped-Params`` value into its entries (``[]`` if absent).

    The server lists at most 32 names, each 1-64 visible ASCII characters
    without a comma, and counts every other name in a last entry, ``+N more``,
    kept here as it came (it holds a space, so it is never a name)."""
    if not value:
        return []
    return [name.strip() for name in value.split(",") if name.strip()]


def response_meta(headers: Mapping[str, str]) -> ResponseMeta:
    """What litegen's headers say about one response: what lax mode dropped,
    the key's rate limit, whether an ``Idempotency-Key`` replayed the first
    answer, ``Retry-After`` in seconds, and the request's id."""

    def number(name: str) -> int | None:
        value = (headers.get(name) or "").strip()
        return int(value) if value.isdigit() else None

    limit, remaining = number("x-ratelimit-limit"), number("x-ratelimit-remaining")
    rate_limit: RateLimit | None = None
    if limit is not None and remaining is not None:
        rate_limit = {"limit": limit, "remaining": remaining, "reset_at": number("x-ratelimit-reset")}
    return {
        "dropped_params": _parse_dropped_params(headers.get(_DROPPED_PARAMS_HEADER)),
        "rate_limit": rate_limit,
        "idempotent_replayed": (headers.get("idempotent-replayed") or "").strip().lower() == "true",
        "retry_after": _retry_after_seconds(headers.get("retry-after")),
        "request_id": headers.get("x-request-id"),
    }


# ─── Building a request ──────────────────────────────────────────────────────


def _q(value: str) -> str:
    """Percent-encode one path segment."""
    return quote(value, safe="")


def _drop_none(req: Mapping[str, Any]) -> dict[str, Any]:
    """Without the ``None`` values, so that the server's defaults apply."""
    return {k: v for k, v in req.items() if v is not None}


def _metadata_params(metadata: Mapping[str, str] | None) -> dict[str, str]:
    """``metadata.<key>=<value>`` for each pair a request's metadata must hold."""
    return {f"metadata.{k}": v for k, v in (metadata or {}).items()}


def _filters(known: Any, given: Mapping[str, Any]) -> dict[str, Any]:
    """What narrows a list, as its query says it. ``known`` is the TypedDict of
    its filters: one that isn't among them is refused, since the server would
    answer every row, as if nothing had been asked."""
    names = sorted(known.__optional_keys__)
    for name in given:
        if name not in names:
            raise TypeError(f"there is no filter {name!r}: there are {', '.join(names)}")
    return {name.rstrip("_"): value for name, value in given.items() if value is not None}


def _prefer_async(wait_seconds: float | None) -> str:
    """The ``Prefer`` header (RFC 7240) of an image request that won't wait
    for a slow vendor job: ``respond-async``, with ``wait=N`` when the server
    may wait that long first."""
    if wait_seconds is None:
        return "respond-async"
    return f"respond-async, wait={max(0, int(wait_seconds))}"


def _names(given: str | Sequence[str] | None) -> list[str]:
    """One name or several, as a list: ``"spring"`` is one, not six letters."""
    return [given] if isinstance(given, str) else list(given or ())


def _attribution(end_user: str | None, tags: Sequence[str] | None) -> dict[str, str]:
    """The headers that say which of the caller's customers a request is for
    (``X-Litegen-End-User``), whose budget, block and spend it then counts for,
    and how it is tagged (``X-Litegen-Tags``)."""
    given = _names(tags)
    split = next((tag for tag in given if "," in tag), None)
    if split is not None:
        raise ValueError(f"the tag {split!r} holds a comma, which would make two of it")
    return {
        **({"X-Litegen-End-User": str(end_user)} if end_user else {}),
        **({"X-Litegen-Tags": ",".join(given)} if given else {}),
    }


def _billed(
    end_user: str | None,
    tags: Sequence[str] | None,
    idempotency_key: str | None,
    keep_outputs: bool | None,
    request_timeout: float | None,
    max_retries: int | None,
    extra_headers: Mapping[str, str] | None,
    prefer: str | None = None,
) -> dict[str, Any]:
    """How a request is sent that is billed once it runs, by the options of its call."""
    return {
        "headers": _headers(
            _attribution(end_user, tags), _idempotency(idempotency_key, keep_outputs), {"Prefer": prefer} if prefer else None, extra_headers
        ),
        "request_timeout": request_timeout,
        "max_retries": max_retries,
        "billed": True,
    }


def _idempotency(key: str | None, keep_outputs: bool | None = None) -> dict[str, str] | None:
    """The headers of a paid request: ``Idempotency-Key``, when a key is given,
    and ``X-Litegen-Keep-Outputs: false`` for ``keep_outputs=False``.

    The same key with the same request within 24 hours gets the first
    response back (``Idempotent-Replayed: true``) and is billed nothing; the
    same key with a different request is a 409 ``idempotency_key_reused``.
    ``keep_outputs=False`` keeps nothing for this request: no copy of the
    output is stored, and the answer carries the image itself or the vendor's
    own link. A request can keep less than its app does, never more, so
    ``True`` is refused.
    """
    if keep_outputs is True:
        raise ValueError("keep_outputs takes only False: a request can keep less than its app does, never more")
    headers: dict[str, str] = {}
    if key:
        headers["Idempotency-Key"] = key
    if keep_outputs is False:
        headers["X-Litegen-Keep-Outputs"] = "false"
    return headers or None


_OCTET_STREAM = {"Content-Type": "application/octet-stream"}


def _sleep(seconds: float) -> None:
    time.sleep(seconds)


async def _async_sleep(seconds: float) -> None:
    await asyncio.sleep(seconds)


# A file: its bytes, or the path that it is at.
File = Union[bytes, bytearray, memoryview, str, "os.PathLike[str]"]


def _read_file(file: File) -> bytes:
    return bytes(file) if isinstance(file, (bytes, bytearray, memoryview)) else Path(file).read_bytes()


async def _async_read_file(file: File) -> bytes:
    return bytes(file) if isinstance(file, (bytes, bytearray, memoryview)) else await asyncio.to_thread(_read_file, file)


# ─── Mesh conversion ─────────────────────────────────────────────────────────

# Mesh conversion names what the file lost (uvs, materials, …) in this header,
# comma-joined, on its 200 — and omits it when nothing was lost.
_CONVERSION_LOSSES_HEADER = "x-litegen-conversion-losses"
# What reading the input said, "; "-joined; absent when the reader had nothing to say.
_CONVERSION_WARNINGS_HEADER = "x-litegen-conversion-warnings"


def _disposition_filename(value: str | None) -> str | None:
    """``model.obj`` out of ``attachment; filename="model.obj"``, if present."""
    match = re.search(r'filename="?([^";]+)"?', value or "", re.IGNORECASE)
    return match.group(1) if match else None


def _conversion(
    body: Any, headers: Mapping[str, str], to_format: Model3dFormat, package: str | None = None
) -> Model3dConversion:
    """The converted file and what its response headers say about it."""
    return {
        "content": body,
        "content_type": headers.get("content-type", "application/octet-stream"),
        "filename": _disposition_filename(headers.get("content-disposition"))
        or (f"model.{to_format}.zip" if package == "zip" else f"model.{to_format}"),
        "format": to_format,
        # Same comma-joined shape as the dropped-params header, same parser.
        "losses": _parse_dropped_params(headers.get(_CONVERSION_LOSSES_HEADER)),
        "warnings": [w for w in headers.get(_CONVERSION_WARNINGS_HEADER, "").split("; ") if w],
    }

"""Asynchronous LiteGen SDK client.

This is the client written by hand. The sync one, ``client.py``, is generated
from it by ``sdks/scripts/python-sync-client.py``: edit this file, then run that
script (``tests/test_sync_client.py`` fails until you do). What isn't a route
is in ``_core.py``, ``_jobs.py`` and ``polling.py``."""
from __future__ import annotations

from typing import Any, AsyncIterator, Awaitable, Callable, Literal, Mapping, Sequence
from urllib.parse import urlsplit

import httpx
from typing_extensions import Unpack

from ._core import (
    DEFAULT_TIMEOUT,
    _OCTET_STREAM,
    File,
    Gives,
    OnResponse,
    _api_key,
    _async_hooks,
    _async_read_file,
    _async_sleep,
    _attribution,
    _base_url,
    _billed,
    _client_headers,
    _connection,
    _conversion,
    _drop_none,
    _filters,
    _headers,
    _id,
    _metadata_params,
    _names,
    _prefer_async,
    _pages,
    _q,
    _read_answer,
    _rows,
    _within_the_poll,
    is_accepted,
    response_meta,
)
from ._jobs import AsyncModel3dJob, AsyncVideoJob
from ._waits import READ_RETRIES, Tries, new_idempotency_key
from .errors import LiteGenError
from .polling import (
    JOB_DEFAULT_TIMEOUT,
    MODEL3D_DEFAULT_TIMEOUT,
    apoll_job,
    apoll_model3d,
    apoll_video,
    async_wait_for_job,
    async_wait_for_model3d_completion,
    async_wait_for_video_completion,
    reading_for_a_poll,
)
from .types import (
    AccountUser,
    AdminModelView,
    ApiKeyCreatedResponse,
    ApiKeyDetail,
    ApiKeyInfo,
    AppAccessSettings,
    AuditFilters,
    AuditLogEntry,
    AuditLogPage,
    CacheClearedResponse,
    CancelledGeneration,
    ConnectedApp,
    ConnectionStart,
    CostEstimate,
    DeletedResponse,
    EndUserListResponse,
    EndUserView,
    EntityLimits,
    EntityType,
    GatewaySettings,
    GatewaySettingsView,
    Generation,
    GenerationAssetList,
    GenerationFilters,
    GenerationPage,
    HealthResponse,
    ImageGenerateParams,
    ImageGenerationAccepted,
    ImageGenerationResponse,
    ImageGenerationState,
    ImageSegmentationResponse,
    ImageSegmentParams,
    ImportProviderKeysRequest,
    ImportProviderKeysResponse,
    InviteResponse,
    KeyActiveResponse,
    KeyIdentity,
    LimitsInput,
    LimitsListResponse,
    LinksRevoked,
    LivenessResponse,
    LogFilters,
    MediaType,
    Model3dConversion,
    Model3dConvertFormats,
    Model3dFormat,
    Model3dGenerateParams,
    Model3dGenerationResponse,
    ModelInfo,
    ModelSchema,
    ModelSource,
    ModelTask,
    OAuthRedirect,
    OAuthRequestView,
    OrgCapListResponse,
    OrgSummary,
    OrgView,
    PasswordResetLink,
    PatchProviderConfigRequest,
    PendingInvitation,
    ProviderConfigView,
    ProxyStats,
    PutProviderConfigRequest,
    ReadinessResponse,
    RequestLog,
    RequestLogPage,
    RevokedGrant,
    RevokeKeyResponse,
    Role,
    RotatedKeyResponse,
    RoutesDocument,
    RouteSpec,
    SessionInfo,
    SpendFilters,
    SpendGroupBy,
    SpendLogEntry,
    SpendLogFilters,
    SpendLogPage,
    SpendReportResponse,
    StoredKeyCheck,
    UpdateApiKeyRequest,
    UpdateEndUserRequest,
    Upload,
    UploadLink,
    VideoGenerateParams,
    VideoGenerationResponse,
    WebhookDelivery,
    WebhookDeliveryPage,
    WebhookDeliveryState,
    WebhookTestResult,
)

__all__ = ["DEFAULT_TIMEOUT", "AsyncLiteGenClient", "AsyncModel3dJob", "AsyncVideoJob", "is_accepted", "response_meta"]


class AsyncLiteGenClient:
    """Asynchronous client for the LiteGen HTTP API.

    Example:
        >>> async with AsyncLiteGenClient(api_key="sk_live_...", base_url="http://localhost:4000") as client:
        ...     image = await client.images.generate(prompt="a cat", model="openai/gpt-image-2.6-flare")

    ``api_key`` and ``base_url`` left out are ``LITEGEN_API_KEY`` and
    ``LITEGEN_BASE_URL`` of the environment. The address may end in ``/v1``, as
    the one OpenAI's client is given does.

    ``timeout`` is how many seconds a request may take, 690 unless you say.

    ``max_retries`` is how often a request is sent again that failed for the
    moment: a 429, 502, 503 or 504, or a connection that was refused or cut. It
    waits as long as the server's ``Retry-After`` says, else half a second, then
    twice as long each time. Left out, a read or a price (``estimate_cost``) is
    sent again, twice at most, and nothing else is. Set, it holds for what is
    billed too (``images.generate``, ``submit`` and ``segment``,
    ``videos.generate``, ``models3d.generate``). Those then carry one
    ``Idempotency-Key`` for all their tries, yours or one made here, so each is
    made and billed once, and a try cut off in the middle is answered with what
    the server made of it. For that the server keeps a keyed answer for 24
    hours. Every other change (a key made, a limit set) is sent once. 0 turns
    all of it off.

    What is billed also takes, each call for itself: ``end_user``, which of your
    own customers it is for, and ``tags`` to split spend by (a customer's
    budget, block and spend, ``end_users`` and ``spend.report``, count only what
    names them); ``request_timeout`` and ``max_retries`` in place of the
    client's; and ``extra_headers`` over the client's own.
    """

    def __init__(
        self,
        *,
        api_key: str | None = None,
        base_url: str | None = None,
        timeout: float = DEFAULT_TIMEOUT,
        max_retries: int | None = None,
        default_headers: Mapping[str, str] | None = None,
        on_response: OnResponse | None = None,
    ) -> None:
        self._api_key = _api_key(api_key, default_headers)
        self._base_url = _base_url(base_url)
        self._timeout = timeout
        self._max_retries = max_retries
        self._http = httpx.AsyncClient(
            base_url=self._base_url,
            headers=_client_headers(self._api_key, default_headers),
            timeout=timeout,
            event_hooks=_async_hooks(on_response),
        )

        self.images = _AsyncImages(self)
        self.videos = _AsyncVideos(self)
        self.models3d = _AsyncModels3d(self)
        self.generations = _AsyncGenerations(self)
        self.uploads = _AsyncUploads(self)
        self.models = _AsyncModels(self)
        self.health = _AsyncHealth(self)
        self.stats = _AsyncStats(self)
        self.logs = _AsyncLogs(self)
        self.keys = _AsyncKeys(self)
        self.audit = _AsyncAudit(self)
        self.cache = _AsyncCache(self)
        self.limits = _AsyncLimits(self)
        self.file_access = _AsyncFileAccess(self)
        self.end_users = _AsyncEndUsers(self)
        self.spend = _AsyncSpend(self)
        self.users = _AsyncUsers(self)
        self.account = _AsyncAccount(self)
        self.orgs = _AsyncOrgs(self)
        self.admin = _AsyncAdmin(self)
        self.oauth = _AsyncOAuth(self)

    async def close(self) -> None:
        await self._http.aclose()

    async def __aenter__(self) -> "AsyncLiteGenClient":
        return self

    async def __aexit__(self, *_exc: object) -> None:
        await self.close()

    async def _request(self, method: str, path: str, **sent: Any) -> Any:
        """The body of the answer; ``sent`` as :meth:`_request_with_headers` takes it."""
        body, _ = await self._request_with_headers(method, path, **sent)
        return body

    async def _each_row(self, path: str, params: Mapping[str, Any], row_id: Callable[[Any], Any]) -> AsyncIterator[Any]:
        """Every row of a list the server answers in pages, each page asked for
        when it is come to. Rows are told apart by ``row_id``: one made meanwhile
        moves the others down, so one could come twice."""
        seen: set[Any] = set()
        page = last = 1
        while page <= last:
            body, headers = await self._request_with_headers("GET", path, params={**params, "page": page} if page > 1 else params)
            last = _pages(body, headers)
            for row in _rows(body):
                if row_id(row) not in seen:
                    seen.add(row_id(row))
                    yield row
            page += 1

    async def _every_page(self, path: str, params: Mapping[str, Any], row_id: Callable[[Any], Any]) -> list[Any]:
        """Every row of such a list at once."""
        return [row async for row in self._each_row(path, params, row_id)]

    async def _quote(self, method: str, path: str, req: Mapping[str, Any], *, max_retries: int | None, **sent: Any) -> CostEstimate:
        """The price of a request: a POST, though it changes nothing, so it is
        sent again as a read is."""
        retries = self._read_retries() if max_retries is None else max_retries
        return await self._request(method, path, json=_drop_none(req), max_retries=retries, **sent)

    def _state(
        self, path: str, request_timeout: float | None = None, extra_headers: Mapping[str, str] | None = None
    ) -> Callable[[str], Awaitable[Any]]:
        """Reads the state of a job under ``path``, for a poll."""

        async def read(job_id: str) -> Any:
            return await self._request("GET", f"{path}/{_q(job_id)}", request_timeout=request_timeout, headers=_headers(extra_headers))

        return read

    def _read_retries(self) -> int:
        """How often what changes nothing is sent again. A poll reads again itself."""
        if reading_for_a_poll():
            return 0
        return READ_RETRIES if self._max_retries is None else self._max_retries

    async def _request_with_headers(
        self,
        method: str,
        path: str,
        *,
        json: Any = None,
        params: Any = None,
        content: bytes | None = None,
        headers: Mapping[str, str] | None = None,
        follow_redirects: bool = False,
        answer_on: tuple[int, ...] = (),
        gives: Gives = "json",
        request_timeout: float | None = None,
        max_retries: int | None = None,
        billed: bool = False,
    ) -> tuple[Any, httpx.Headers]:
        """:meth:`_request`, plus the response headers: a job's submit reads
        what lax mode dropped from them, and a mesh conversion, which also sends
        raw ``content`` instead of JSON, what the file lost. ``answer_on`` names
        error statuses whose body may be the route's documented answer,
        returned instead of raised, and ``gives`` what the route answers with.

        A request that failed for the moment is sent again up to ``max_retries``
        times: what is ``billed`` only when asked, and then under one
        Idempotency-Key, so that the server makes it once and gives every try
        the same answer; another change never."""
        if max_retries is None:
            max_retries = self._read_retries() if method == "GET" else (self._max_retries or 0) if billed else 0
        headers = _headers(headers)
        if billed and max_retries > 0:
            headers.setdefault("Idempotency-Key", new_idempotency_key())
        timeout = _within_the_poll(self._http.timeout if request_timeout is None else httpx.Timeout(request_timeout))
        option = "timeout" if request_timeout is None else "request_timeout"
        tries = Tries(max_retries, timeout=timeout.read, billed=billed)
        while True:
            try:
                with _connection(self._base_url, method, path, timeout, option=option, billed=billed):
                    resp = await self._http.request(
                        method,
                        path,
                        json=json,
                        params=params,
                        content=content,
                        headers=headers,
                        follow_redirects=follow_redirects,
                        timeout=timeout,
                    )
                return _read_answer(resp, answer_on, gives=gives, base_url=self._base_url, billed=billed)
            except LiteGenError as e:
                pause = tries.failed(e)
            await _async_sleep(pause)


class _AsyncImages:
    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def generate(
        self,
        *,
        end_user: str | None = None,
        tags: Sequence[str] | None = None,
        idempotency_key: str | None = None,
        keep_outputs: bool | None = None,
        request_timeout: float | None = None,
        max_retries: int | None = None,
        extra_headers: Mapping[str, str] | None = None,
        **req: Unpack[ImageGenerateParams],
    ) -> ImageGenerationResponse:
        """Generate an image (``POST /v1/images/generations``)::

            image = await client.images.generate(model="fal/flux-schnell", prompt="a red panda")
            print(image["data"][0].get("url"))

        ``idempotency_key`` is sent as the ``Idempotency-Key`` header, never in
        the body: for 24 hours the same key with the same request replays the
        first answer, billed once. A failure that may pass (``retryable``)
        doesn't use it up. ``keep_outputs=False`` keeps nothing for this
        request. The rest is what every billed call takes
        (:class:`AsyncLiteGenClient`)."""
        return await self._c._request(
            "POST", "/v1/images/generations", json=_drop_none(req),
            **_billed(end_user, tags, idempotency_key, keep_outputs, request_timeout, max_retries, extra_headers),
        )

    async def submit(
        self,
        *,
        wait_seconds: float | None = None,
        end_user: str | None = None,
        tags: Sequence[str] | None = None,
        idempotency_key: str | None = None,
        keep_outputs: bool | None = None,
        request_timeout: float | None = None,
        max_retries: int | None = None,
        extra_headers: Mapping[str, str] | None = None,
        **req: Unpack[ImageGenerateParams],
    ) -> ImageGenerationResponse | ImageGenerationAccepted:
        """Generate an image without waiting for a slow vendor job
        (``Prefer: respond-async``; docs/async-images.md). The answer is the
        image when the job beat ``wait_seconds`` (or the model's vendor
        answers at once), else the generation it will be delivered to::

            answer = await client.images.submit(model="bfl/flux-pro-1.1", prompt="a lighthouse")
            image = answer if "data" in answer else await client.images.wait_for_completion(answer["id"])
            print(image["data"][0].get("url"))
        """
        return await self._c._request(
            "POST", "/v1/images/generations", json=_drop_none(req),
            **_billed(
                end_user, tags, idempotency_key, keep_outputs, request_timeout, max_retries, extra_headers, prefer=_prefer_async(wait_seconds)
            ),
        )

    async def estimate_cost(
        self,
        *,
        end_user: str | None = None,
        tags: Sequence[str] | None = None,
        request_timeout: float | None = None,
        max_retries: int | None = None,
        extra_headers: Mapping[str, str] | None = None,
        **req: Unpack[ImageGenerateParams],
    ) -> CostEstimate:
        """Price an image request without running it (``POST
        /v1/images/cost``). It runs the generation's own validation and calls
        no vendor: a request this refuses, ``generate`` refuses too."""
        return await self._c._quote(
            "POST", "/v1/images/cost", req,
            headers=_headers(_attribution(end_user, tags), extra_headers), request_timeout=request_timeout, max_retries=max_retries,
        )

    async def segment(
        self,
        *,
        end_user: str | None = None,
        tags: Sequence[str] | None = None,
        idempotency_key: str | None = None,
        keep_outputs: bool | None = None,
        request_timeout: float | None = None,
        max_retries: int | None = None,
        extra_headers: Mapping[str, str] | None = None,
        **req: Unpack[ImageSegmentParams],
    ) -> ImageSegmentationResponse:
        """Masks for what ``prompts`` select in ``image`` (``POST
        /v1/images/segmentations``), answered at once. Points and boxes
        together select one object; a text prompt every instance of what it
        names. Like a generation, ``strict=False`` drops a field the request
        has no such name for instead of refusing it, and names it in
        ``X-Litegen-Dropped-Params`` (``on_response`` and
        :func:`response_meta` read it)."""
        return await self._c._request(
            "POST", "/v1/images/segmentations", json=_drop_none(req),
            **_billed(end_user, tags, idempotency_key, keep_outputs, request_timeout, max_retries, extra_headers),
        )

    async def get_status(self, image_id: str) -> ImageGenerationState:
        """An image that ``submit`` didn't wait for, or whose ``generate`` ran
        out of time, and how far it is (``GET /v1/images/{id}``)."""
        return await self._c._request("GET", f"/v1/images/{_q(image_id)}")

    async def wait_for_completion(
        self,
        image_id: str,
        *,
        interval: float | None = None,
        timeout: float = JOB_DEFAULT_TIMEOUT,
        request_timeout: float | None = None,
        extra_headers: Mapping[str, str] | None = None,
    ) -> ImageGenerationState:
        """Wait for such an image until it is there, failed or cancelled: one
        that failed is returned, with its ``error``."""
        state = self._c._state("/v1/images", request_timeout, extra_headers)
        return await async_wait_for_job(image_id, state, interval=interval, timeout=timeout, kind="image")

    def poll(
        self,
        image_id: str,
        *,
        interval: float | None = None,
        timeout: float = JOB_DEFAULT_TIMEOUT,
        request_timeout: float | None = None,
        extra_headers: Mapping[str, str] | None = None,
    ) -> AsyncIterator[ImageGenerationState]:
        """The same wait, read by read::

            async for update in client.images.poll(r["id"]):
                print(update["status"], update["progress"])
        """
        state = self._c._state("/v1/images", request_timeout, extra_headers)
        return apoll_job(image_id, state, interval=interval, timeout=timeout, kind="image")


class _AsyncVideos:
    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    def generate(
        self,
        *,
        interval: float | None = None,
        timeout: float = JOB_DEFAULT_TIMEOUT,
        end_user: str | None = None,
        tags: Sequence[str] | None = None,
        idempotency_key: str | None = None,
        keep_outputs: bool | None = None,
        request_timeout: float | None = None,
        max_retries: int | None = None,
        extra_headers: Mapping[str, str] | None = None,
        **req: Unpack[VideoGenerateParams],
    ) -> AsyncVideoJob:
        """Submit a video job (``POST /v1/videos/generations``), returning its
        :class:`AsyncVideoJob`, which waits for the finished video or streams its
        progress. ``interval`` and ``timeout`` (seconds) are how it waits: how
        long between two reads of its state (more and more, unless you say), and
        how long in all, 2 hours 5 minutes by default; hitting that stops the
        waiting, not the job. The rest is what every billed call takes
        (:class:`AsyncLiteGenClient`); ``request_timeout`` and ``extra_headers``
        hold for the reads too."""
        body = _drop_none(req)
        sent = _billed(end_user, tags, idempotency_key, keep_outputs, request_timeout, max_retries, extra_headers)

        async def submit() -> tuple[VideoGenerationResponse, httpx.Headers]:
            return await self._c._request_with_headers("POST", "/v1/videos/generations", json=body, **sent)

        return AsyncVideoJob(submit, self._c._state("/v1/videos", request_timeout, extra_headers), interval=interval, timeout=timeout)

    async def estimate_cost(
        self,
        *,
        end_user: str | None = None,
        tags: Sequence[str] | None = None,
        request_timeout: float | None = None,
        max_retries: int | None = None,
        extra_headers: Mapping[str, str] | None = None,
        **req: Unpack[VideoGenerateParams],
    ) -> CostEstimate:
        """Price a video request without running it (``POST
        /v1/videos/cost``). It runs the generation's own validation and calls
        no vendor: a request this refuses, ``generate`` refuses too."""
        return await self._c._quote(
            "POST", "/v1/videos/cost", req,
            headers=_headers(_attribution(end_user, tags), extra_headers), request_timeout=request_timeout, max_retries=max_retries,
        )

    async def get_status(self, video_id: str) -> VideoGenerationResponse:
        """Current state of a video job (``GET /v1/videos/{id}``)."""
        return await self._c._request("GET", f"/v1/videos/{_q(video_id)}")

    async def wait_for_completion(
        self,
        video_id: str,
        *,
        interval: float | None = None,
        timeout: float = JOB_DEFAULT_TIMEOUT,
        request_timeout: float | None = None,
        extra_headers: Mapping[str, str] | None = None,
    ) -> VideoGenerationResponse:
        """Poll ``GET /v1/videos/{id}`` until the job is terminal; return the final state."""
        state = self._c._state("/v1/videos", request_timeout, extra_headers)
        return await async_wait_for_video_completion(video_id, state, interval=interval, timeout=timeout)

    def poll(
        self,
        video_id: str,
        *,
        interval: float | None = None,
        timeout: float = JOB_DEFAULT_TIMEOUT,
        request_timeout: float | None = None,
        extra_headers: Mapping[str, str] | None = None,
    ) -> AsyncIterator[VideoGenerationResponse]:
        """Stream status updates::

            async for update in client.videos.poll(job["id"]):
                print(update["status"], update["progress"])

        ``progress`` is the unified 0-100 value (providers without fine-grained
        reporting step toward 100). Yields the terminal update last.
        """
        state = self._c._state("/v1/videos", request_timeout, extra_headers)
        return apoll_video(video_id, state, interval=interval, timeout=timeout)


class _AsyncModels3d:
    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    def generate(
        self,
        *,
        interval: float | None = None,
        timeout: float = MODEL3D_DEFAULT_TIMEOUT,
        end_user: str | None = None,
        tags: Sequence[str] | None = None,
        idempotency_key: str | None = None,
        keep_outputs: bool | None = None,
        request_timeout: float | None = None,
        max_retries: int | None = None,
        extra_headers: Mapping[str, str] | None = None,
        **req: Unpack[Model3dGenerateParams],
    ) -> AsyncModel3dJob:
        """Submit a 3D job (``POST /v1/models3d/generations``), returning its
        :class:`AsyncModel3dJob`, which waits for the finished job or streams
        its progress. ``interval`` and ``timeout`` (seconds) are how it waits:
        how long between two reads of its state (more and more, unless you say),
        and how long in all, 2 hours 5 minutes by default; hitting that stops
        the waiting, not the job. The rest is what every billed call takes
        (:class:`AsyncLiteGenClient`); ``request_timeout`` and ``extra_headers``
        hold for the reads too."""
        body = _drop_none(req)
        sent = _billed(end_user, tags, idempotency_key, keep_outputs, request_timeout, max_retries, extra_headers)

        async def submit() -> tuple[Model3dGenerationResponse, httpx.Headers]:
            return await self._c._request_with_headers("POST", "/v1/models3d/generations", json=body, **sent)

        return AsyncModel3dJob(submit, self._c._state("/v1/models3d", request_timeout, extra_headers), interval=interval, timeout=timeout)

    async def estimate_cost(
        self,
        *,
        end_user: str | None = None,
        tags: Sequence[str] | None = None,
        request_timeout: float | None = None,
        max_retries: int | None = None,
        extra_headers: Mapping[str, str] | None = None,
        **req: Unpack[Model3dGenerateParams],
    ) -> CostEstimate:
        """Price a 3D request without running it (``POST
        /v1/models3d/cost``). It runs the generation's own validation and calls
        no vendor: a request this refuses, ``generate`` refuses too."""
        return await self._c._quote(
            "POST", "/v1/models3d/cost", req,
            headers=_headers(_attribution(end_user, tags), extra_headers), request_timeout=request_timeout, max_retries=max_retries,
        )

    async def get_status(self, generation_id: str) -> Model3dGenerationResponse:
        """Current state of a 3D job (``GET /v1/models3d/{id}``)."""
        return await self._c._request("GET", f"/v1/models3d/{_q(generation_id)}")

    async def wait_for_completion(
        self,
        generation_id: str,
        *,
        interval: float | None = None,
        timeout: float = MODEL3D_DEFAULT_TIMEOUT,
        request_timeout: float | None = None,
        extra_headers: Mapping[str, str] | None = None,
    ) -> Model3dGenerationResponse:
        """Poll ``GET /v1/models3d/{id}`` until the job is terminal; return the final state."""
        state = self._c._state("/v1/models3d", request_timeout, extra_headers)
        return await async_wait_for_model3d_completion(generation_id, state, interval=interval, timeout=timeout)

    def poll(
        self,
        generation_id: str,
        *,
        interval: float | None = None,
        timeout: float = MODEL3D_DEFAULT_TIMEOUT,
        request_timeout: float | None = None,
        extra_headers: Mapping[str, str] | None = None,
    ) -> AsyncIterator[Model3dGenerationResponse]:
        """Stream status updates from ``GET /v1/models3d/{id}``::

            async for update in client.models3d.poll(job_id):
                print(update["status"], update["progress"])

        Yields the terminal update last.
        """
        state = self._c._state("/v1/models3d", request_timeout, extra_headers)
        return apoll_model3d(generation_id, state, interval=interval, timeout=timeout)

    async def convert(
        self,
        data: File,
        *,
        from_format: Model3dFormat,
        to_format: Model3dFormat,
        units: str | None = None,
        up: str | None = None,
        from_units: str | None = None,
        from_up: str | None = None,
        fbx_color_space: str | None = None,
        package: str | None = None,
        ktx2_textures: str | None = None,
        fbx_light_units: str | None = None,
        usd_light_units: str | None = None,
        fbx_encoding: str | None = None,
        dae_morphs: str | None = None,
        usdz_root: str | None = None,
        usd_clips: str | None = None,
    ) -> Model3dConversion:
        """Convert a mesh file you already have, a path or its bytes, to another
        container (``POST /v1/utils/models3d/convert``). A standalone utility: no
        provider, no generation, nothing billed::

            out = await client.models3d.convert("mesh.glb", from_format="glb", to_format="stl")
            Path(out["filename"]).write_bytes(out["content"])

        A model that comes with other files (an OBJ's ``.mtl`` and textures, a
        glTF's ``.bin``) goes in as one zip of them, ``from_format`` being the
        model's own.

        STL, OBJ and PLY carry no units or up axis and are written in glTF's
        frame (metres, +Y up). ``units`` (``"m"``, ``"cm"``, ``"mm"``, ``"in"``,
        ``"ft"``) and ``up`` (``"y"`` or ``"z"``) say otherwise for such a
        ``to_format`` — ``units="mm", up="z"`` is what a slicer expects — and
        ``from_units``/``from_up`` how to read such a ``from_format``. When either
        end is FBX, ``fbx_color_space`` (``"srgb"``, the default, or
        ``"linear"``) says how its material and light colours are stored.
        ``package="zip"`` answers with a zip (``application/zip``,
        ``model.<to>.zip``) holding the main file first and anything that goes
        beside it, such as an OBJ's ``.mtl`` and textures; the SDK returns it
        unopened. The default, ``"file"``, is the converted file alone.
        ``ktx2_textures`` says what happens to a KTX2 (Basis Universal)
        texture: ``"png"`` (the default) re-encodes it as PNG, so no container
        drops it and no glTF requires ``KHR_texture_basisu``, and one that
        cannot be decoded, or that would pass the 64 MiB texture budget, is
        left out and named as an ``image_formats`` loss; ``"keep"`` leaves it
        byte for byte when ``to_format`` is ``"glb"`` or ``"gltf"``, which then
        require that extension, so a reader with no KTX2 support may refuse the
        file (it suits viewers that upload KTX2 to the GPU: three.js with
        KTX2Loader, Babylon.js, Godot), and every other ``to_format`` gets PNG
        either way. ``fbx_light_units`` (when either end is FBX) and
        ``usd_light_units`` (when either end is USDZ, USDA or USDC) say what units
        light strengths are stored in at that end:
        ``"photometric"`` (the default; glTF's candela and lux, as three.js
        and ufbx read FBX and the UsdLux schema defines USD) or ``"blender"``
        (Blender's own, so the lights open in Blender as bright as the glTF
        does). ``fbx_encoding`` (when ``to_format`` is ``"fbx"``) is
        ``"binary"`` (the default) or ``"ascii"``, the same model as text, for a
        person or a diff to read; Blender's importer before 4.5 refuses that one.
        ``dae_morphs`` (when ``to_format`` is ``"dae"``) says how
        Collada's morph targets (blend shapes) are written: ``"bake"`` (the
        default) applies the targets at each node's weights and drops their
        weight animation, which every Collada reader opens; ``"keep"`` writes
        them as ``<morph>`` controllers with their weight animation, which
        SceneKit (and so Xcode) and Godot read, while three.js's ColladaLoader
        and assimp refuse the whole file, so choose it only for a reader that
        opens controllers. ``usdz_root`` (when ``to_format`` is ``"usdz"``)
        says what the package's root layer, its first entry, is: ``"usda"``
        (the default) is USDA text, which ``usdchecker --arkit`` accepts and
        which ``<model-viewer>`` hands to AR Quick Look as it is; ``"usdc"`` is
        the binary crate, as Apple's own packagers write it, the package being
        ``model.usdc`` and its textures. The two read back as one scene.
        ``usd_clips`` (when ``to_format`` is ``"usda"``, ``"usdc"`` or
        ``"usdz"``) says which animation clips the USD file holds: ``"all"``
        keeps every clip as an alternative, a variant set ``Animation`` on the
        default prim with one variant per clip, the first selected, so a reader
        that composes variants can switch between them and one that does not
        plays the first (every clip's skeletal and blend-shape animation is
        kept; rigid, node motion is the first clip's only, the other clips' is
        named in the losses, and a scene whose clips are all rigid writes as
        ``"first"``); ``"first"`` keeps the first clip alone. The default is
        all for ``"usda"`` and ``"usdc"``, the first for ``"usdz"`` until AR
        Quick Look's behaviour with variants is checked on a device.

        Raises :class:`~litegen.errors.LiteGenValidationError` for a pair the
        converter does not support (``format_unsupported``; ``err.param`` says
        which side), a unit or axis option for a container with its own
        (``param_unsupported``) or a value it does not take (``param_invalid``),
        or a file that is not a ``from_format`` file (``format_mismatch``), and
        :class:`~litegen.errors.LiteGenAPIError` for one over the size cap (413),
        a mesh it cannot read or convert (422), or a 503 ``server_at_capacity``
        (``retry_after`` set) while every conversion slot is busy or too many
        uploads are arriving at once.
        """
        body, headers = await self._c._request_with_headers(
            "POST", "/v1/utils/models3d/convert",
            params=_drop_none({
                "from": from_format, "to": to_format, "units": units, "up": up, "from_units": from_units,
                "from_up": from_up, "fbx_color_space": fbx_color_space, "package": package,
                "ktx2_textures": ktx2_textures, "fbx_light_units": fbx_light_units,
                "usd_light_units": usd_light_units, "fbx_encoding": fbx_encoding, "dae_morphs": dae_morphs,
                "usdz_root": usdz_root, "usd_clips": usd_clips,
            }),
            content=await _async_read_file(data),
            headers=_OCTET_STREAM,
            gives="file",
        )
        return _conversion(body, headers, to_format, package)

    async def convert_formats(self) -> Model3dConvertFormats:
        """What the converter accepts (``GET /v1/utils/models3d/formats``): the
        containers usable as both ``from_format`` and ``to_format``, and the
        largest input it takes. Read it rather than hard-coding a list."""
        return await self._c._request("GET", "/v1/utils/models3d/formats")


class _AsyncUploads:
    """Files from your machine, to use as inputs."""

    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def send(self, file: File) -> Upload:
        """Send a file (a path, or its bytes) to use as an input: makes a link
        (:meth:`create`) and puts the file on it (:meth:`put`). A reference
        image, a source clip or a source mesh names it by its id::

            photo = await client.uploads.send("photo.png")
            await client.images.generate(
                model="openai/gpt-image-2.6-flare",
                prompt="make it night",
                reference_images=[{"type": "upload", "value": photo["id"], "role": "init"}],
            )

        For a clip or a mesh the answer's ``reference`` has its ``format`` too:
        ``source_video=clip["reference"]``.

        Only your own app can use it, and litegen deletes it 24 hours later.
        """
        content = await _async_read_file(file)
        return await self.put(await self.create(), content)

    async def create(self) -> UploadLink:
        """Make a link that takes one file within 15 minutes
        (``POST /v1/uploads``), to send it from elsewhere."""
        return await self._c._request("POST", "/v1/uploads")

    async def put(self, link: UploadLink, file: File) -> Upload:
        """Send ``file``, raw, to a link :meth:`create` made
        (``PUT /v1/uploads/{id}``), at the address this client reaches the
        server by. A try that failed can be made again; a link that has taken
        its file raises a 409 ``upload_already_used``."""
        upload_id, query = _q(link["id"]), urlsplit(link["upload_url"]).query
        return await self._c._request(
            "PUT", f"/v1/uploads/{upload_id}?{query}", content=await _async_read_file(file), headers=_OCTET_STREAM
        )


class _AsyncGenerations:
    """Generation rows, shared by every media type (image, video and 3D)."""

    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def list(self, *, page: int = 1, per_page: int = 50, **filters: Unpack[GenerationFilters]) -> GenerationPage:
        """One page of generation rows (``GET /v1/generations``), newest first:
        all, or those that every filter leaves (:class:`~litegen.types.GenerationFilters`:
        ``status="failed"``, ``media_type="video"``, ``end_user="customer-42"``)."""
        params = {"page": page, "per_page": per_page, **_filters(GenerationFilters, filters)}
        return await self._c._request("GET", "/v1/generations", params=params)

    def iterate(self, *, per_page: int = 100, **filters: Unpack[GenerationFilters]) -> AsyncIterator[Generation]:
        """Every generation row that the filters of ``list`` leave, newest
        first, each once, with the pages asked for as they are come to::

            async for generation in client.generations.iterate(status="completed"):
                print(generation["id"], generation["cost_usd"])
        """
        return self._c._each_row("/v1/generations", {"per_page": per_page, **_filters(GenerationFilters, filters)}, _id)

    async def get(self, generation_id: str) -> Generation:
        """One generation row (``GET /v1/generations/{id}``)."""
        return await self._c._request("GET", f"/v1/generations/{_q(generation_id)}")

    async def wait_for_completion(
        self,
        generation_id: str,
        *,
        interval: float | None = None,
        timeout: float = JOB_DEFAULT_TIMEOUT,
        request_timeout: float | None = None,
        extra_headers: Mapping[str, str] | None = None,
    ) -> Generation:
        """Poll one generation's row until it is completed, failed or cancelled,
        whatever it makes. The picture, clip or mesh itself is what the
        ``wait_for_completion`` of ``images``, ``videos`` and ``models3d``
        returns."""
        state = self._c._state("/v1/generations", request_timeout, extra_headers)
        return await async_wait_for_job(generation_id, state, interval=interval, timeout=timeout, kind="generation")

    async def assets(self, generation_id: str) -> GenerationAssetList:
        """Every file litegen kept for a generation (``GET /v1/generations/{id}/assets``):
        its images, video, meshes, textures and previews, each with its URL, size
        and SHA-256. They are there whatever the vendor's URLs do, and
        ``files_kept_until`` says how long."""
        return await self._c._request("GET", f"/v1/generations/{_q(generation_id)}/assets")

    async def download_asset(self, generation_id: str, index: int) -> bytes:
        """The bytes of one kept file (``GET /v1/generations/{id}/assets/{index}``),
        with only a litegen key. ``index`` is the asset's ``index`` in :meth:`assets`.
        A signed-mode app answers with a redirect to its bucket, which is followed;
        httpx drops the litegen key on the way to another host."""
        return await self._c._request(
            "GET", f"/v1/generations/{_q(generation_id)}/assets/{int(index)}", follow_redirects=True, gives="file"
        )

    async def download_thumbnail(self, generation_id: str, index: int) -> bytes:
        """The same picture small, for the row of a list: at most 96 pixels wide
        and high, a JPEG, or a PNG where part of it is transparent. What has
        none (a clip, a mesh, a picture as small already) comes as it is."""
        return await self._c._request(
            "GET", f"/v1/generations/{_q(generation_id)}/assets/{int(index)}?thumbnail=true", follow_redirects=True, gives="file"
        )

    async def cancel(self, generation_id: str) -> CancelledGeneration:
        """Cancel a pending or processing job (``PATCH /v1/generations/{id}``).

        Works for any async job, video or 3D, and returns the row as settled —
        a cancelled job is refunded, so ``cost_usd`` is 0 — with
        ``vendor_cancelled``, whether the vendor took the cancel. A 3D
        job's polls report ``cancelled`` from then on, so a :class:`AsyncModel3dJob`
        being waited on returns it. A job that already finished cannot be
        cancelled: the server answers 409, raised as
        :class:`~litegen.errors.LiteGenAPIError`.
        """
        return await self._c._request(
            "PATCH",
            f"/v1/generations/{_q(generation_id)}",
            json={"status": "cancelled"},
        )

    async def delete(self, generation_id: str) -> Generation:
        """Delete a finished generation's kept files and its request (prompt and
        params), keeping its billing record (``DELETE /v1/generations/{id}``).
        Returns the row with ``files_deleted_at`` set; a job still running is a
        409 (cancel it first)."""
        return await self._c._request("DELETE", f"/v1/generations/{_q(generation_id)}")

    async def revoke_links(self, generation_id: str) -> LinksRevoked:
        """End every link litegen signed to this generation's files
        (``POST /v1/generations/{id}/revoke-links``). A bucket's own presigned
        links work until they expire."""
        return await self._c._request("POST", f"/v1/generations/{_q(generation_id)}/revoke-links")

    async def download_signed(self, generation_id: str, index: int, query: str) -> bytes:
        """The bytes behind a link litegen signed
        (``GET /v1/generations/{id}/assets/{index}/signed?…``), which needs no
        credentials. ``query`` is the link's own query string, as it came."""
        return await self._c._request(
            "GET", f"/v1/generations/{_q(generation_id)}/assets/{int(index)}/signed?{query.lstrip('?')}", follow_redirects=True, gives="file"
        )


class _AsyncModels:
    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def list(
        self,
        *,
        media_type: MediaType | None = None,
        provider: str | None = None,
        supports: str | Sequence[str] | None = None,
        task: ModelTask | None = None,
        all: bool = False,
        available: bool = False,
    ) -> list[ModelInfo]:
        """The models the caller may use (``GET /v1/models``), optionally of one
        ``media_type`` or one ``provider`` (its name in an id: ``"fal"``), those
        that can do what ``supports`` names, or all of it
        (``["transparent_background", "image_to_image"]``: the ``supports_…`` of
        ``capabilities``), or those of one ``task`` (``"generate"``,
        ``"extend"``, ``"rig"``).
        ``available=True`` leaves out the ones whose provider isn't set up.
        ``all=True`` lists every model the gateway serves, not only the ones the
        org pool, app access and limits allow (generations still enforce all
        three)."""
        params = _drop_none({
            "media_type": media_type, "provider": provider, "supports": ",".join(_names(supports)) or None, "task": task,
            "all": "true" if all else None, "available": "true" if available else None,
        })
        return _rows(await self._c._request("GET", "/v1/models", params=params or None))

    async def get(self, model_id: str) -> ModelSchema:
        """One model's full schema (``GET /v1/models/{id}``): its ``params`` with
        their allowed values, the fields litegen applies to it itself
        (``litegen_params``, in the same shape), prompt rules, reference roles,
        and the passthrough keys with their types (``extra_allowlist``,
        ``extra_params``)."""
        return await self._c._request("GET", f"/v1/models/{model_id}")


class _AsyncHealth:
    """How the server is right now: a question asked once, whatever ``max_retries`` says."""

    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def check(self) -> HealthResponse:
        """Each provider set up with the gateway's own keys, checked side by
        side (``GET /health``): one entry per provider and ``modality``. It
        reports on the deployment's own keys, so it takes the master key, or in
        single-tenant mode the ``read`` scope in the deployment's org; other
        credentials get a 403. When a provider answered unhealthy, the server
        answers 503 with the same report (``status`` ``"degraded"``), returned
        here as the 200's is; any other error raises."""
        return await self._c._request("GET", "/health", answer_on=(503,), max_retries=0)

    async def live(self) -> LivenessResponse:
        return await self._c._request("GET", "/health/live", max_retries=0)

    async def ready(self) -> ReadinessResponse:
        """The readiness probe (``GET /health/ready``, no auth): ready when the
        database answers, as ``{"status", "checks": {"db", "providers"}}``. No
        vendor is called; ``checks.providers`` names the providers set up with
        the gateway's own keys, which :meth:`check` checks. Not ready is a
        503, raised as :class:`~litegen.LiteGenAPIError` like any error."""
        return await self._c._request("GET", "/health/ready", max_retries=0)


class _AsyncStats:
    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def get(self, *, days: int | None = None, metadata: Mapping[str, str] | None = None, org_id: str | None = None) -> ProxyStats:
        """Usage stats for the caller's org (and app) over the last ``days`` (1
        to 365; 30 when left out), from ``since`` on. ``metadata`` narrows them
        to the requests whose metadata holds every pair: spend per project or
        asset. The master key names another organization with ``org_id``."""
        params = {**_drop_none({"days": days, "org_id": org_id}), **_metadata_params(metadata)}
        return await self._c._request("GET", "/v1/stats", params=params or None)


class _AsyncLogs:
    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def list(
        self, *, page: int = 1, per_page: int = 50, metadata: Mapping[str, str] | None = None, **filters: Unpack[LogFilters]
    ) -> RequestLogPage:
        """One page of the request log (``GET /v1/logs``), newest first: every
        request, or those that every filter leaves (:class:`~litegen.types.LogFilters`:
        ``status="failed"``, ``end_user="customer-42"``, ``from_="2026-12-01"``)
        and whose metadata holds every pair of ``metadata``. A cache hit has a
        row of its own, with ``cache_hit`` true."""
        params = {"page": page, "per_page": per_page, **_filters(LogFilters, filters), **_metadata_params(metadata)}
        return await self._c._request("GET", "/v1/logs", params=params)

    def iterate(
        self, *, per_page: int = 100, metadata: Mapping[str, str] | None = None, **filters: Unpack[LogFilters]
    ) -> AsyncIterator[RequestLog]:
        """Every row of the request log that the filters of ``list`` leave,
        newest first, each once, with the pages asked for as they are come to."""
        return self._c._each_row("/v1/logs", {"per_page": per_page, **_filters(LogFilters, filters), **_metadata_params(metadata)}, _id)

    async def export_csv(
        self, *, page: int | None = None, metadata: Mapping[str, str] | None = None, **filters: Unpack[LogFilters]
    ) -> bytes:
        """The request log as a CSV file (``GET /v1/logs?format=csv``), with the
        filters of ``list``. A file holds 10,000 rows, ``page`` 1 (the default)
        the newest. One that isn't all of them says so in the answer's
        ``X-Litegen-Truncated`` header (``10000 of 12345``), which
        ``on_response`` sees."""
        params = {"format": "csv", "page": page, **_filters(LogFilters, filters), **_metadata_params(metadata)}
        return await self._c._request("GET", "/v1/logs", params=_drop_none(params), gives="csv")

    async def get(self, request_id: str, *, org_id: str | None = None) -> RequestLog:
        """One request's row (``GET /v1/logs/{id}``), as ``list`` shows it. Its
        id is the generation's when the request made one. The master key names
        another organization with ``org_id``."""
        return await self._c._request("GET", f"/v1/logs/{_q(request_id)}", params=_drop_none({"org_id": org_id}))


class _AsyncKeys:
    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def create(
        self,
        name: str,
        *,
        scopes: str | Sequence[str] | None = None,
        token_quota: float | None = None,
        rpm_limit: int | None = None,
        webhook_url: str | None = None,
        expires_at: str | None = None,
        limits: LimitsInput | None = None,
    ) -> ApiKeyCreatedResponse:
        """Make a key (``POST /v1/keys``). Its secret, ``key``, is shown only in
        this answer. ``scopes`` are ``["generate", "read"]`` when left out (see
        ``docs/management-api.md``), ``token_quota`` caps what it may ever spend
        in USD, ``rpm_limit`` its requests a minute, ``webhook_url`` gets a
        signed ``POST`` when one of its video or 3D jobs ends (check it with
        :func:`litegen.verify_webhook`), and after ``expires_at`` (RFC 3339) it
        stops working. ``limits`` is what ``limits.set_key`` takes, a budget for
        each month say: the key is made with them, or not at all. A 400 names an
        unknown scope or is ``invalid_webhook_url``; a 403 says you may not grant
        a scope."""
        body = _drop_none({
            "name": name, "scopes": scopes if scopes is None or isinstance(scopes, str) else list(scopes),
            "token_quota": token_quota, "rpm_limit": rpm_limit, "webhook_url": webhook_url, "expires_at": expires_at, "limits": limits,
        })
        return await self._c._request("POST", "/v1/keys", json=body)

    async def list(
        self, *, q: str | None = None, status: Literal["active", "blocked", "expired", "revoked"] | None = None
    ) -> list[ApiKeyInfo]:
        """Every key of the application the caller acts in, newest first, or
        those with ``q`` in the name, the public id or the shown beginning of
        the secret, and those of one ``status``."""
        return await self._c._every_page("/v1/keys", _drop_none({"q": q, "status": status}), _id)

    async def current(self) -> KeyIdentity:
        """The key this client acts with: whose it is, where it acts and what
        it may do (``GET /v1/auth/key``)."""
        return await self._c._request("GET", "/v1/auth/key")

    async def rotate(self, key_id: str) -> RotatedKeyResponse:
        """Give a key a new secret, ``key``, shown only in this answer
        (``POST /v1/keys/{id}/rotate``). The old one stops working at once;
        the key keeps its id and settings, and its webhooks are signed with the
        new secret."""
        return await self._c._request("POST", f"/v1/keys/{_q(key_id)}/rotate")

    async def revoke(self, key_id: str) -> RevokeKeyResponse:
        return await self._c._request("DELETE", f"/v1/keys/{_q(key_id)}")

    async def get(self, key_id: str) -> ApiKeyDetail:
        return await self._c._request("GET", f"/v1/keys/{_q(key_id)}")

    async def block(self, key_id: str) -> KeyActiveResponse:
        """Refuse every request made with this key until unblocked."""
        return await self._c._request("POST", f"/v1/keys/{_q(key_id)}/block")

    async def unblock(self, key_id: str) -> KeyActiveResponse:
        return await self._c._request("POST", f"/v1/keys/{_q(key_id)}/unblock")

    async def patch(self, key_id: str, **fields: Unpack[UpdateApiKeyRequest]) -> ApiKeyDetail:
        """Edit a key (``PATCH /v1/keys/{id}``), as a JSON merge patch: a field
        given is set, and a field left out stays as it is. ``None`` is sent as
        ``null``, which clears ``token_quota``, ``rpm_limit``, ``webhook_url``
        (``""`` clears it too) and ``expires_at``; ``name``, ``scopes`` and
        ``is_active`` can't be cleared. A 400 names an unknown scope or is
        ``invalid_webhook_url``; a 403 ``forbidden_permission`` says the caller
        may not edit this key, and a 403 ``forbidden`` that they may not grant
        a scope it lists, or that the key's owner can't hold one.
        ``is_active=True`` is a 409 ``key_revoked`` for a key that was revoked,
        and a 403 ``blocked_by_another`` for your own key when somebody else
        blocked it, unless you are the org's Owner. Returns the key as it now
        is."""
        return await self._c._request("PATCH", f"/v1/keys/{_q(key_id)}", json=dict(fields))

    async def list_webhook_deliveries(self, key_id: str, *, page: int = 1, per_page: int = 50) -> WebhookDeliveryPage:
        """The key's webhook delivery attempts, newest first
        (``GET /v1/keys/{id}/webhook-deliveries``). Every attempt of one delivery
        has the same ``delivery_id``, the ``X-Litegen-Delivery-Id`` its receiver
        got, and shows the payload of the delivery's latest attempt."""
        return await self._c._request(
            "GET", f"/v1/keys/{_q(key_id)}/webhook-deliveries", params={"page": page, "per_page": per_page}
        )

    def iterate_webhook_deliveries(self, key_id: str, *, per_page: int = 100) -> AsyncIterator[WebhookDelivery]:
        """Every delivery attempt of :meth:`list_webhook_deliveries`, each once,
        with the pages asked for as they are come to."""
        return self._c._each_row(f"/v1/keys/{_q(key_id)}/webhook-deliveries", {"per_page": per_page}, _id)

    async def get_webhook_delivery(self, key_id: str, attempt_id: str) -> WebhookDelivery:
        """One attempt of a webhook delivery, all of it
        (``GET /v1/keys/{id}/webhook-deliveries/{attempt_id}``): what its row in
        :meth:`list_webhook_deliveries` leaves out because it is long, and names
        in ``left_out``. ``attempt_id`` is the row's own ``id``, not its
        ``delivery_id``."""
        return await self._c._request("GET", f"/v1/keys/{_q(key_id)}/webhook-deliveries/{_q(attempt_id)}")

    async def redeliver_webhook_delivery(self, key_id: str, delivery_id: str) -> WebhookDeliveryState:
        """Send one of the key's webhook deliveries again
        (``POST /v1/keys/{id}/webhook-deliveries/{delivery_id}/redeliver``). A
        delivery that ended, ``delivered`` or ``failed``, is due again: a fresh
        series of attempts under the same ``delivery_id`` (a receiver that still
        holds it treats it as a repeat), to the key's ``webhook_url`` of that
        moment. Returns the delivery's state. A 409 ``delivery_pending`` while it
        is still being sent; a 429 ``redeliver_too_soon`` within a minute of its
        last redeliver (``retry_after`` says when to ask again); a 400
        ``no_webhook_configured`` or ``invalid_webhook_url``; a 404 for an
        unknown key or delivery. An ``admin``-scope key may, in the key's org;
        among people, an Owner or Admin for any key, a Member for their own."""
        return await self._c._request("POST", f"/v1/keys/{_q(key_id)}/webhook-deliveries/{_q(delivery_id)}/redeliver")


class _AsyncAudit:
    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def list(self, *, page: int = 1, per_page: int = 50, **filters: Unpack[AuditFilters]) -> AuditLogPage:
        """One page of the audit log (``GET /v1/audit``, ``audit:read``), newest
        first: every entry of the org the caller acts in, or those that every
        filter leaves (:class:`~litegen.types.AuditFilters`: what one
        ``actor`` did, one ``action``, what was done to one ``target_id``). The
        master key reads another org's with ``org_id`` (anyone else may name
        only their own, else a 403). Without it, the hosted master key reads the
        entries filed under no org, which have no ``org_id``."""
        params = {"page": page, "per_page": per_page, **_filters(AuditFilters, filters)}
        return await self._c._request("GET", "/v1/audit", params=params)

    def iterate(self, *, per_page: int = 100, **filters: Unpack[AuditFilters]) -> AsyncIterator[AuditLogEntry]:
        """Every entry of the audit log that the filters of ``list`` leave,
        newest first, each once, with the pages asked for as they are come to."""
        return self._c._each_row("/v1/audit", {"per_page": per_page, **_filters(AuditFilters, filters)}, _id)

    async def get(self, entry_id: str, *, org_id: str | None = None) -> AuditLogEntry:
        """One entry, all of it (``GET /v1/audit/{id}``). In a list, what is
        over 16 KiB is left out, and ``left_out`` names it. The master key names
        the organization the entry is filed under, as in ``list``."""
        return await self._c._request("GET", f"/v1/audit/{_q(entry_id)}", params=_drop_none({"org_id": org_id}))

    async def export_csv(self, *, page: int | None = None, **filters: Unpack[AuditFilters]) -> bytes:
        """The audit log as a CSV file (``GET /v1/audit?format=csv``), with the
        filters of ``list``, in the pages of ``logs.export_csv``."""
        params = {"format": "csv", "page": page, **_filters(AuditFilters, filters)}
        return await self._c._request("GET", "/v1/audit", params=_drop_none(params), gives="csv")


class _AsyncCache:
    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def clear(self) -> CacheClearedResponse:
        """Empty the response cache (``DELETE /v1/cache``). With Redis, a 503
        ``cache_clear_incomplete`` (``retry_after`` 1 s) says only this
        replica's cache was emptied and the shared one was not, so the other
        replicas keep their answers: call it again once Redis answers."""
        return await self._c._request("DELETE", "/v1/cache")


# ─── Management: limits, end users, spend, gateway admin ─────────────────────


class _AsyncLimits:
    """Budgets and limits (``/v1/limits``, ``…/limits`` on keys, orgs, apps, members).

    A limits body (``LimitsInput``) takes ``max_budget_usd``, ``soft_budget_usd``,
    ``budget_duration`` (``30s``/``30m``/``12h``/``30d``/``1w``/``1mo``),
    ``allowed_models``, ``max_parallel_requests``, ``rpm_limit`` and ``metadata``.
    ``set_*`` replaces every field; ``reset_*`` zeroes the current window's spend.
    """

    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    # Above `list`, below which that word is the method and no type.
    async def me(self) -> list[EntityLimits]:
        """The limits set for the caller: its key, org, app and member rows, and what
        the gateway's operator lets its org use (``org_cap``). What its key was given
        itself, such as a quota, has no row: ``mine`` has that too."""
        return _rows(await self.mine())

    async def mine(self) -> LimitsListResponse:
        """Everything that limits the caller: the rows of ``me`` (``data``), its key's own
        quota, what it has spent and its requests a minute (``key``), and whether its org
        or app allows some models only (``models_restricted_by``)."""
        return await self._c._request("GET", "/v1/limits/me")

    async def list(self, *, entity_type: EntityType | None = None, org_id: str | None = None) -> list[EntityLimits]:
        """Every limits row in the org you act in, optionally of one entity
        type (``key``, ``org``, ``app``, ``member``, ``end_user``, or ``org_cap``, what
        the gateway's operator lets the org use): page after page."""
        params = _drop_none({"entity_type": entity_type, "org_id": org_id})
        return await self._c._every_page("/v1/limits", params, lambda row: (row.get("entity_type"), row.get("entity_id")))

    async def list_page(
        self, *, page: int = 1, per_page: int = 50, entity_type: EntityType | None = None, org_id: str | None = None
    ) -> LimitsListResponse:
        """One page of ``list`` (at most 500 rows), with the totals."""
        params = _drop_none({"entity_type": entity_type, "org_id": org_id})
        return await self._c._request("GET", "/v1/limits", params={**params, "page": page, "per_page": per_page})

    async def get_key(self, key_id: str) -> EntityLimits:
        return await self._c._request("GET", f"/v1/keys/{_q(key_id)}/limits")

    async def set_key(self, key_id: str, limits: LimitsInput) -> EntityLimits:
        return await self._c._request("PUT", f"/v1/keys/{_q(key_id)}/limits", json=dict(limits))

    async def delete_key(self, key_id: str) -> DeletedResponse:
        return await self._c._request("DELETE", f"/v1/keys/{_q(key_id)}/limits")

    async def reset_key(self, key_id: str) -> EntityLimits:
        return await self._c._request("POST", f"/v1/keys/{_q(key_id)}/limits/reset")

    async def get_org(self, org_id: str) -> EntityLimits:
        return await self._c._request("GET", f"/v1/orgs/{_q(org_id)}/limits")

    async def set_org(self, org_id: str, limits: LimitsInput) -> EntityLimits:
        return await self._c._request("PUT", f"/v1/orgs/{_q(org_id)}/limits", json=dict(limits))

    async def delete_org(self, org_id: str) -> DeletedResponse:
        return await self._c._request("DELETE", f"/v1/orgs/{_q(org_id)}/limits")

    async def reset_org(self, org_id: str) -> EntityLimits:
        return await self._c._request("POST", f"/v1/orgs/{_q(org_id)}/limits/reset")

    async def get_app(self, app_id: str) -> EntityLimits:
        return await self._c._request("GET", f"/v1/apps/{_q(app_id)}/limits")

    async def set_app(self, app_id: str, limits: LimitsInput) -> EntityLimits:
        return await self._c._request("PUT", f"/v1/apps/{_q(app_id)}/limits", json=dict(limits))

    async def delete_app(self, app_id: str) -> DeletedResponse:
        return await self._c._request("DELETE", f"/v1/apps/{_q(app_id)}/limits")

    async def reset_app(self, app_id: str) -> EntityLimits:
        return await self._c._request("POST", f"/v1/apps/{_q(app_id)}/limits/reset")

    async def get_member(self, org_id: str, user_id: str) -> EntityLimits:
        return await self._c._request("GET", f"/v1/orgs/{_q(org_id)}/members/{_q(user_id)}/limits")

    async def set_member(self, org_id: str, user_id: str, limits: LimitsInput) -> EntityLimits:
        return await self._c._request(
            "PUT", f"/v1/orgs/{_q(org_id)}/members/{_q(user_id)}/limits", json=dict(limits)
        )

    async def delete_member(self, org_id: str, user_id: str) -> DeletedResponse:
        return await self._c._request("DELETE", f"/v1/orgs/{_q(org_id)}/members/{_q(user_id)}/limits")

    async def reset_member(self, org_id: str, user_id: str) -> EntityLimits:
        return await self._c._request("POST", f"/v1/orgs/{_q(org_id)}/members/{_q(user_id)}/limits/reset")


class _AsyncFileAccess:
    """Who may open an app's stored files (``/v1/apps/{id}/access``; see
    ``docs/storage-access.md``).

    ``set_app`` replaces the app's own settings: ``mode`` (``"public"``,
    ``"signed"`` or ``"private"``), ``owner_scope`` (``"key"``, ``"app"`` or
    ``"org"``) and ``signed_url_ttl_seconds`` (60 to 604800). One left out uses
    the gateway's value; ``set_app(app_id)`` clears them all. Both answer the
    app's own settings and the ones its files follow (``effective``).
    """

    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def get_app(self, app_id: str) -> AppAccessSettings:
        return await self._c._request("GET", f"/v1/apps/{_q(app_id)}/access")

    async def set_app(
        self,
        app_id: str,
        *,
        mode: str | None = None,
        owner_scope: str | None = None,
        signed_url_ttl_seconds: int | None = None,
        keep_outputs: bool | None = None,
        retention_days: int | None = None,
        signed_links: str | None = None,
    ) -> AppAccessSettings:
        body = {
            "mode": mode,
            "owner_scope": owner_scope,
            "signed_url_ttl_seconds": signed_url_ttl_seconds,
            "keep_outputs": keep_outputs,
            "retention_days": retention_days,
            "signed_links": signed_links,
        }
        return await self._c._request(
            "PUT", f"/v1/apps/{_q(app_id)}/access", json=_drop_none(body)
        )

    async def revoke_app_links(self, app_id: str) -> LinksRevoked:
        """End every link litegen signed to the app's files. A bucket's own
        presigned links work until they expire."""
        return await self._c._request("POST", f"/v1/apps/{_q(app_id)}/access/revoke-links")


class _AsyncEndUsers:
    """End users (your callers' customers), named per request with ``x-litegen-end-user``.

    ``org_id`` is for the platform admin only, to act on another org.
    """

    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def list(self, *, org_id: str | None = None) -> list[EndUserView]:
        """Every end user of the org, newest first: page after page."""
        return await self._c._every_page("/v1/end-users", _drop_none({"org_id": org_id}), _id)

    async def list_page(self, *, page: int = 1, per_page: int = 50, org_id: str | None = None) -> EndUserListResponse:
        """One page of ``list`` (at most 500 rows), with the totals."""
        params = {**_drop_none({"org_id": org_id}), "page": page, "per_page": per_page}
        return await self._c._request("GET", "/v1/end-users", params=params)

    async def create(
        self,
        end_user_id: str,
        *,
        alias: str | None = None,
        blocked: bool = False,
        metadata: Mapping[str, Any] | None = None,
        limits: LimitsInput | None = None,
        org_id: str | None = None,
    ) -> EndUserView:
        """Register one before its first request (``POST /v1/end-users``). What its
        ``limits`` have to say, ``set_limits`` says."""
        body = _drop_none({"id": end_user_id, "alias": alias, "metadata": metadata, "limits": limits})
        body["blocked"] = blocked
        return await self._c._request(
            "POST", "/v1/end-users", json=body, params=_drop_none({"org_id": org_id})
        )

    async def get(self, end_user_id: str, *, org_id: str | None = None) -> EndUserView:
        return await self._c._request(
            "GET", f"/v1/end-users/{_q(end_user_id)}", params=_drop_none({"org_id": org_id})
        )

    async def update(self, end_user_id: str, *, org_id: str | None = None, **fields: Unpack[UpdateEndUserRequest]) -> EndUserView:
        """Change ``alias``, ``blocked`` or ``metadata``
        (``PATCH /v1/end-users/{id}``): a field given is set, a ``metadata``
        whole and not key by key, and a field left out stays as it is.
        ``None`` is sent as ``null``, which clears ``alias`` and
        ``metadata``."""
        return await self._c._request(
            "PATCH", f"/v1/end-users/{_q(end_user_id)}", json=dict(fields), params=_drop_none({"org_id": org_id})
        )

    async def delete(self, end_user_id: str, *, org_id: str | None = None) -> DeletedResponse:
        return await self._c._request(
            "DELETE", f"/v1/end-users/{_q(end_user_id)}", params=_drop_none({"org_id": org_id})
        )

    async def block(self, end_user_id: str, *, org_id: str | None = None) -> EndUserView:
        return await self._c._request(
            "POST", f"/v1/end-users/{_q(end_user_id)}/block", params=_drop_none({"org_id": org_id})
        )

    async def unblock(self, end_user_id: str, *, org_id: str | None = None) -> EndUserView:
        return await self._c._request(
            "POST", f"/v1/end-users/{_q(end_user_id)}/unblock", params=_drop_none({"org_id": org_id})
        )

    async def get_limits(self, end_user_id: str, *, org_id: str | None = None) -> EntityLimits:
        return await self._c._request(
            "GET", f"/v1/end-users/{_q(end_user_id)}/limits", params=_drop_none({"org_id": org_id})
        )

    async def set_limits(self, end_user_id: str, limits: LimitsInput, *, org_id: str | None = None) -> EntityLimits:
        """Set an end user's limits (``PUT /v1/end-users/{id}/limits``), every
        field replaced. They take the place of the gateway's default budget for
        end users, so while there is one, say what of the budget:
        ``max_budget_usd``, a number, or ``None`` for no bound at all (400
        ``invalid_limits`` without it)."""
        return await self._c._request(
            "PUT",
            f"/v1/end-users/{_q(end_user_id)}/limits",
            json=dict(limits),
            params=_drop_none({"org_id": org_id}),
        )

    async def delete_limits(self, end_user_id: str, *, org_id: str | None = None) -> DeletedResponse:
        return await self._c._request(
            "DELETE", f"/v1/end-users/{_q(end_user_id)}/limits", params=_drop_none({"org_id": org_id})
        )

    async def reset_limits(self, end_user_id: str, *, org_id: str | None = None) -> EntityLimits:
        return await self._c._request(
            "POST", f"/v1/end-users/{_q(end_user_id)}/limits/reset", params=_drop_none({"org_id": org_id})
        )


class _AsyncSpend:
    """Spend reports (``/v1/spend/report``) and the attributed request log
    (``/v1/spend/logs``). Both take the filters of
    :class:`~litegen.types.SpendFilters`."""

    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def report(self, *, group_by: SpendGroupBy = "day", **filters: Unpack[SpendFilters]) -> SpendReportResponse:
        """Spend and request counts by ``hour``, ``day``, ``model``, ``provider``,
        ``media_type``, ``status``, ``org``, ``app``, ``key``, ``user``,
        ``end_user`` or ``tag``. ``truncated`` says there are more groups than
        the 1,000 an answer holds: it has the latest hours or days, or the
        dearest others."""
        params = {"group_by": group_by, **_filters(SpendFilters, filters)}
        return await self._c._request("GET", "/v1/spend/report", params=params)

    async def logs(self, *, page: int = 1, per_page: int = 50, **filters: Unpack[SpendLogFilters]) -> SpendLogPage:
        """One page of the attributed request log (``GET /v1/spend/logs``):
        whose key, user and end user each request was, and its tags."""
        params = {"page": page, "per_page": per_page, **_filters(SpendLogFilters, filters)}
        return await self._c._request("GET", "/v1/spend/logs", params=params)

    def iterate_logs(self, *, per_page: int = 100, **filters: Unpack[SpendLogFilters]) -> AsyncIterator[SpendLogEntry]:
        """Every row of ``logs``, newest first, each once, with the pages asked
        for as they are come to."""
        return self._c._each_row("/v1/spend/logs", {"per_page": per_page, **_filters(SpendLogFilters, filters)}, _id)


class _AsyncUsers:
    """Accounts (``/v1/users``)."""

    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def password_reset_link(self, user_id: str) -> PasswordResetLink:
        """Issue a password reset link for an account
        (``POST /v1/users/{id}/password-reset``), shown only in this answer:
        litegen sends no email, so give the owner its ``reset_url`` (``None``
        when the server has no ``server.public_base_url``: build
        ``/reset-password/{token}`` on the dashboard's origin) or its
        ``token``, which sets the password once within the hour. The master
        key may, and so may a signed-in person who outranks the account in
        every org it belongs to, never for their own account (change your own
        password with the current one instead). For a deactivated account,
        only someone who may reactivate it may issue a link, since confirming
        the link reactivates it. An API key never may (403). A 403
        ``forbidden_permission``, a 404 ``user_not_found``."""
        return await self._c._request("POST", f"/v1/users/{_q(user_id)}/password-reset")


class _AsyncAccount:
    """The account of the person signed in (``/v1/account``). Send their session:
    its ``Cookie`` (``litegen_session=…``) and ``X-CSRF-Token`` in the client's
    ``default_headers``. A client given a session sends no key of the
    environment's (``LITEGEN_API_KEY``) beside it; give it no ``api_key``
    either. An API key gets a 403 ``session_required``: it belongs to an org,
    not to somebody's sign-in."""

    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def get(self) -> AccountUser:
        """The account, whether it has a password, and the providers it signs in with."""
        return await self._c._request("GET", "/v1/account")

    async def patch(self, *, current_password: str, new_password: str | None = None, email: str | None = None) -> AccountUser:
        """Change the password, the e-mail address one signs in with, or both
        (``PATCH /v1/account``). Every other session of the account ends, and
        its apps' sign-ins with it; this one stays. A 409 ``email_taken``:
        another account has this address."""
        body = _drop_none({"current_password": current_password, "new_password": new_password, "email": email})
        return await self._c._request("PATCH", "/v1/account", json=body)

    async def connect(self, provider: Literal["github", "google"]) -> ConnectionStart:
        """Connect GitHub or Google to the account, to sign in with it from
        then on. Send the browser whose session made this call to the answer's
        ``authorize_url`` within ten minutes, with the cookies the answer set."""
        return await self._c._request("POST", f"/v1/account/connections/{_q(provider)}")

    async def disconnect(self, provider: Literal["github", "google"]) -> None:
        """Take GitHub or Google off the account, which ends its other
        sign-ins. A 404 is ``not_connected``; a 409, ``last_sign_in_method``:
        the account has no other way to sign in."""
        await self._c._request("DELETE", f"/v1/account/connections/{_q(provider)}")

    async def accept_invitation(self, token: str) -> OrgSummary:
        """Join the organization an invitation is for, with this account and no
        password. A 403 ``email_mismatch``: it is for another address."""
        return await self._c._request("POST", f"/v1/account/invitations/{_q(token)}/accept")

    async def list_sessions(self) -> list[SessionInfo]:
        """The sessions that still work, newest first; ``current`` is this one."""
        return await self._c._every_page("/v1/account/sessions", {}, _id)

    async def revoke_session(self, session_id: str) -> None:
        """End one of the account's sessions, by its ``id`` in ``list_sessions``."""
        await self._c._request("DELETE", f"/v1/account/sessions/{_q(session_id)}")


class _AsyncOrgMembers:
    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def invite(self, org_id: str, *, email: str, role: Role) -> InviteResponse:
        """Invite someone into the org as ``role`` (``POST /v1/orgs/{id}/members``,
        the ``member:invite`` permission). litegen sends no email: give the
        invitee the answer's ``invite_url``, the dashboard page that accepts it
        (``None`` when the server has no ``server.public_base_url``: build
        ``/invite/{token}`` on the dashboard's origin), or its ``token``. Either
        accepts once, until ``expires_at``, and neither is shown again. A 400
        is ``cannot_invite_owner`` (hand over with transfer-owner instead) or
        ``invalid_email``."""
        return await self._c._request("POST", f"/v1/orgs/{_q(org_id)}/members", json={"email": email, "role": role})


class _AsyncOrgInvitations:
    """An org's pending invitations (``/v1/orgs/{id}/invitations``). A token is
    shown only when its invitation is made: to send a lost link again, revoke
    the invitation and invite anew."""

    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def list(self, org_id: str) -> list[PendingInvitation]:
        """The org's invitations not yet accepted or expired, newest first,
        without their tokens (the ``member:invite`` permission)."""
        return await self._c._every_page(f"/v1/orgs/{_q(org_id)}/invitations", {}, _id)

    async def revoke(self, org_id: str, invitation_id: str) -> None:
        """Revoke an invitation, so its token no longer accepts (the
        ``invitation:revoke`` permission). A 404 ``invitation_not_found``: no
        invitation with this id waits in this org."""
        await self._c._request("DELETE", f"/v1/orgs/{_q(org_id)}/invitations/{_q(invitation_id)}")


class _AsyncOrgs:
    """Organizations: inviting members and the invitations still pending.

    These routes take the master key, which may act on any org, or a
    signed-in person (a dashboard session, or an app signed in with OAuth)
    whose role in the org allows it. An API key gets a 403
    ``session_required``."""

    def __init__(self, client: AsyncLiteGenClient) -> None:
        self.members = _AsyncOrgMembers(client)
        self.invitations = _AsyncOrgInvitations(client)


class _AsyncAdminModels:
    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def list(
        self,
        *,
        provider: str | None = None,
        media_type: MediaType | None = None,
        source: ModelSource | None = None,
        disabled: bool | None = None,
    ) -> list[AdminModelView]:
        """Every model, catalog and runtime, enabled or not, or those of one
        ``provider``, ``media_type`` or ``source`` (``"catalog"``, ``"runtime"``),
        and only those ``disabled``, or not."""
        params = {"provider": provider, "media_type": media_type, "source": source, "disabled": None if disabled is None else str(disabled).lower()}
        return _rows(await self._c._request("GET", "/v1/admin/models", params=_drop_none(params)))

    async def get(self, model_id: str) -> AdminModelView:
        return await self._c._request("GET", f"/v1/admin/models/{model_id}")

    async def create(self, schema: ModelSchema) -> AdminModelView:
        """Add a model at runtime; ``schema`` is a ``models/*.yaml`` row as JSON.
        A schema ``models.get`` served may be sent back as it came: its
        ``litegen_params`` and ``status`` are read and ignored, since the server
        works both out itself."""
        return await self._c._request("POST", "/v1/admin/models", json=dict(schema))

    async def replace(self, model_id: str, schema: ModelSchema) -> AdminModelView:
        """Replace a runtime model's schema, taken as :meth:`create` takes it."""
        return await self._c._request("PUT", f"/v1/admin/models/{model_id}", json=dict(schema))

    async def set_disabled(self, model_id: str, disabled: bool) -> AdminModelView:
        return await self._c._request("PATCH", f"/v1/admin/models/{model_id}", json={"disabled": disabled})

    async def delete(self, model_id: str) -> DeletedResponse:
        return await self._c._request("DELETE", f"/v1/admin/models/{model_id}")


class _AsyncAdminProviders:
    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def list(self) -> list[ProviderConfigView]:
        """Every provider adapter and its effective config; secrets are masked."""
        return _rows(await self._c._request("GET", "/v1/admin/providers"))

    async def get(self, name: str) -> ProviderConfigView:
        return await self._c._request("GET", f"/v1/admin/providers/{_q(name)}")

    async def configure(self, name: str, **config: Unpack[PutProviderConfigRequest]) -> ProviderConfigView:
        """Set ``api_key``, ``api_keys``, ``key_id``, ``key_secret``, ``api_base``,
        ``model_mapping``, ``extra_headers``, ``options``, ``region``,
        ``credentials_extra`` or ``enabled``.
        This replaces the runtime config: a secret left out keeps its stored
        value, and every other field left out falls back to env/YAML. To change
        some fields and keep the rest, use :meth:`patch`."""
        return await self._c._request("PUT", f"/v1/admin/providers/{_q(name)}", json=dict(config))

    async def patch(self, name: str, **fields: Unpack[PatchProviderConfigRequest]) -> ProviderConfigView:
        """Change some of a provider's runtime config and keep the rest
        (``PATCH /v1/admin/providers/{name}``). A field given is set, ``None``
        (sent as ``null``) clears it so it falls back to env/YAML, and a field
        left out keeps its stored value. A secret (``api_key``, ``api_keys``,
        ``key_id``, ``key_secret``) left out or ``None`` keeps its stored value,
        and one sent as ``""`` removes it, so the env/YAML one applies again. A
        map (``model_mapping``, ``extra_headers``, ``credentials_extra``) or
        ``options`` given replaces
        the stored one whole. A 400 is an invalid config, a 404
        ``provider_not_found`` an unknown provider."""
        return await self._c._request("PATCH", f"/v1/admin/providers/{_q(name)}", json=dict(fields))

    async def import_keys(self, **what: Unpack[ImportProviderKeysRequest]) -> ImportProviderKeysResponse:
        """Copy provider keys from a file on the server's disk into its database,
        encrypted (``POST /v1/admin/providers/import-keys``). Only a file the
        operator listed in ``provider_key_files`` can be read; ``file`` may be
        left out when one is listed. The answer names providers, variables and
        each key's last four characters, never a key. ``dry_run=True`` stores
        nothing."""
        return await self._c._request("POST", "/v1/admin/providers/import-keys", json=dict(what))

    async def check(self, name: str) -> StoredKeyCheck:
        """Ask the vendor whether it takes the gateway's own key for it
        (``POST /v1/admin/providers/{name}/check``), with a request that costs
        nothing: ``accepted``, ``refused``, or ``unknown`` when it couldn't be
        asked. Of a pool of keys each is asked about. Nothing changes."""
        return await self._c._request("POST", f"/v1/admin/providers/{_q(name)}/check")

    async def reset(self, name: str) -> ProviderConfigView:
        """Drop the runtime config; the provider falls back to its env/YAML config."""
        return await self._c._request("DELETE", f"/v1/admin/providers/{_q(name)}")


class _AsyncAdminRoutes:
    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def get(self) -> RoutesDocument:
        return await self._c._request("GET", "/v1/admin/routes")

    async def replace(self, routes: Sequence[RouteSpec]) -> RoutesDocument:
        """Replace every model route; the first that matches a request wins::

            {"model": "openai/gpt-image-2.6-flare", "strategy": "lowest_cost", "deployments": [
                {"provider": "openai"}, {"provider": "fal", "model": "fal/gpt-image-2.6-flare"}]}

        ``model`` is an id, ``prefix/*`` or ``*``; ``strategy`` is ``fallback`` (the
        default), ``weighted_round_robin``, ``lowest_cost`` or ``lowest_latency``."""
        return await self._c._request("PUT", "/v1/admin/routes", json={"routes": [dict(r) for r in routes]})

    async def reset(self) -> RoutesDocument:
        return await self._c._request("DELETE", "/v1/admin/routes")


class _AsyncAdminSettings:
    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def get(self) -> GatewaySettingsView:
        """The stored settings and what is in force, with the range each
        numeric setting takes (``limits``)."""
        return await self._c._request("GET", "/v1/admin/settings")

    async def update(self, **settings: Unpack[GatewaySettings]) -> GatewaySettingsView:
        """Replace the gateway settings; an omitted field is cleared, except
        ``encrypt_provider_credentials`` and the default budgets with their
        windows (``default_org_…``, ``default_end_user_…``), which keep their
        stored values: ``None`` takes one off."""
        return await self._c._request("PUT", "/v1/admin/settings", json=settings)


class _AsyncAdminOrgLimits:
    """What the gateway lets each organization use. Its people can read these
    limits (``limits.list``, ``limits.me``: ``entity_type`` is ``org_cap``) and
    not change them; the ones they set themselves are ``limits.set_org``."""

    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def list_page(self, *, q: str | None = None, page: int = 1, per_page: int = 50) -> OrgCapListResponse:
        """One page of every organization, newest first (at most 500), each with
        its ``limits``: its own, the gateway's default (``follows_default``), or
        ``None`` when nothing holds it. ``q`` finds those that have it in their
        name, or whose id begins with it."""
        return await self._c._request("GET", "/v1/admin/orgs/limits", params=_drop_none({"q": q, "page": page, "per_page": per_page}))

    async def get(self, org_id: str) -> EntityLimits:
        return await self._c._request("GET", f"/v1/admin/orgs/{_q(org_id)}/limits")

    async def set(self, org_id: str, limits: LimitsInput) -> EntityLimits:
        """Set them, every field replaced. They take the place of the gateway's
        default, so while there is one, say what of the budget: ``max_budget_usd``,
        a number, or ``None`` for no bound at all (400 ``invalid_limits`` without
        it). That budget counts only what the organization runs on the gateway's
        own vendor keys: with 0 it can use only the models it has keys of its own
        for."""
        return await self._c._request("PUT", f"/v1/admin/orgs/{_q(org_id)}/limits", json=dict(limits))

    async def delete(self, org_id: str) -> DeletedResponse:
        """Take them away. The gateway's default, if there is one, holds from then on."""
        return await self._c._request("DELETE", f"/v1/admin/orgs/{_q(org_id)}/limits")

    async def reset(self, org_id: str) -> EntityLimits:
        """Zero what was spent in the current window."""
        return await self._c._request("POST", f"/v1/admin/orgs/{_q(org_id)}/limits/reset")


class _AsyncAdminOrgs:
    """Stopping an organization without deleting it."""

    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def suspend(self, org_id: str, *, reason: str | None = None) -> OrgView:
        """Refuse its keys and its people whatever makes or changes something
        (403 ``org_suspended``, with your ``reason``). They go on reading and
        downloading what it has, and its running jobs finish. Returns the
        organization. The one the deployment runs on can't be (409
        ``cannot_suspend_default_org``)."""
        return await self._c._request("POST", f"/v1/admin/orgs/{_q(org_id)}/suspend", json=_drop_none({"reason": reason}))

    async def resume(self, org_id: str) -> OrgView:
        """Let it go on."""
        return await self._c._request("POST", f"/v1/admin/orgs/{_q(org_id)}/resume")


class _AsyncAdmin:
    """Gateway admin: runtime models, provider configs, routes and settings."""

    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client
        self.models = _AsyncAdminModels(client)
        self.providers = _AsyncAdminProviders(client)
        self.routes = _AsyncAdminRoutes(client)
        self.settings = _AsyncAdminSettings(client)
        self.org_limits = _AsyncAdminOrgLimits(client)
        self.orgs = _AsyncAdminOrgs(client)

    async def revoke_links(self) -> LinksRevoked:
        """End every link litegen signed, gateway-wide (``POST /v1/admin/revoke-links``)."""
        return await self._c._request("POST", "/v1/admin/revoke-links")

    async def test_alert(self) -> WebhookTestResult:
        """Send a test alert to the ``alert_webhook_url`` of the gateway's
        settings (``POST /v1/admin/alerts/test``), and hear what its receiver
        answered. A 400 ``no_alert_webhook``: there is none."""
        return await self._c._request("POST", "/v1/admin/alerts/test")


class _AsyncOAuth:
    """Sign-in for MCP clients. The consent page's API, for a signed-in
    dashboard session: read a sign-in request, then approve or deny it and send
    the browser to the returned ``redirect_to``. And the apps a person has
    connected."""

    def __init__(self, client: AsyncLiteGenClient) -> None:
        self._c = client

    async def get_request(self, request_id: str) -> OAuthRequestView:
        return await self._c._request("GET", f"/v1/oauth/requests/{_q(request_id)}")

    async def approve_request(self, request_id: str, *, org_id: str, scopes: list[str], app_id: str | None = None) -> OAuthRedirect:
        body = _drop_none({"org_id": org_id, "app_id": app_id, "scopes": scopes})
        return await self._c._request("POST", f"/v1/oauth/requests/{_q(request_id)}/approve", json=body)

    async def deny_request(self, request_id: str) -> OAuthRedirect:
        return await self._c._request("POST", f"/v1/oauth/requests/{_q(request_id)}/deny")

    async def list_grants(self, *, user_id: str | None = None) -> list[ConnectedApp]:
        """The caller's connected apps; the platform admin names whose with ``user_id``."""
        return await self._c._every_page("/v1/oauth/grants", _drop_none({"user_id": user_id}), _id)

    async def revoke_grant(self, grant_id: str) -> RevokedGrant:
        """Disconnect an app: its tokens stop working at once."""
        return await self._c._request("DELETE", f"/v1/oauth/grants/{_q(grant_id)}")

from http import HTTPStatus
from typing import Any, Dict, Optional, Union

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.error_response import ErrorResponse
from ...models.get_logs_filtered_media_type import GetLogsFilteredMediaType
from ...models.get_logs_filtered_metadata import GetLogsFilteredMetadata
from ...models.get_logs_filtered_status import GetLogsFilteredStatus
from ...models.paginated_response_request_log import PaginatedResponseRequestLog
from ...types import UNSET, Response, Unset


def _get_kwargs(
    *,
    page: Union[Unset, int] = 1,
    per_page: Union[Unset, int] = 50,
    id: Union[Unset, str] = UNSET,
    model: Union[Unset, str] = UNSET,
    provider: Union[Unset, str] = UNSET,
    status: Union[Unset, GetLogsFilteredStatus] = UNSET,
    media_type: Union[Unset, GetLogsFilteredMediaType] = UNSET,
    key_id: Union[Unset, str] = UNSET,
    user_id: Union[Unset, str] = UNSET,
    end_user: Union[Unset, str] = UNSET,
    tag: Union[Unset, str] = UNSET,
    from_: Union[Unset, str] = UNSET,
    to: Union[Unset, str] = UNSET,
    format_: Union[Unset, str] = UNSET,
    org_id: Union[Unset, str] = UNSET,
    metadata: Union[Unset, "GetLogsFilteredMetadata"] = UNSET,
) -> Dict[str, Any]:
    params: Dict[str, Any] = {}

    params["page"] = page

    params["per_page"] = per_page

    params["id"] = id

    params["model"] = model

    params["provider"] = provider

    json_status: Union[Unset, str] = UNSET
    if not isinstance(status, Unset):
        json_status = status.value

    params["status"] = json_status

    json_media_type: Union[Unset, str] = UNSET
    if not isinstance(media_type, Unset):
        json_media_type = media_type.value

    params["media_type"] = json_media_type

    params["key_id"] = key_id

    params["user_id"] = user_id

    params["end_user"] = end_user

    params["tag"] = tag

    params["from"] = from_

    params["to"] = to

    params["format"] = format_

    params["org_id"] = org_id

    json_metadata: Union[Unset, Dict[str, Any]] = UNSET
    if not isinstance(metadata, Unset):
        json_metadata = metadata.to_dict()
    if not isinstance(json_metadata, Unset):
        params.update(json_metadata)

    params = {k: v for k, v in params.items() if v is not UNSET and v is not None}

    _kwargs: Dict[str, Any] = {
        "method": "get",
        "url": "/v1/logs",
        "params": params,
    }

    return _kwargs


def _parse_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Optional[Union[ErrorResponse, PaginatedResponseRequestLog]]:
    if response.status_code == 200:
        response_200 = PaginatedResponseRequestLog.from_dict(response.json())

        return response_200
    if response.status_code == 400:
        response_400 = ErrorResponse.from_dict(response.json())

        return response_400
    if response.status_code == 401:
        response_401 = ErrorResponse.from_dict(response.json())

        return response_401
    if response.status_code == 403:
        response_403 = ErrorResponse.from_dict(response.json())

        return response_403
    if response.status_code == 429:
        response_429 = ErrorResponse.from_dict(response.json())

        return response_429
    if response.status_code == 503:
        response_503 = ErrorResponse.from_dict(response.json())

        return response_503
    if client.raise_on_unexpected_status:
        raise errors.UnexpectedStatus(response.status_code, response.content)
    else:
        return None


def _build_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Response[Union[ErrorResponse, PaginatedResponseRequestLog]]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: Union[AuthenticatedClient, Client],
    page: Union[Unset, int] = 1,
    per_page: Union[Unset, int] = 50,
    id: Union[Unset, str] = UNSET,
    model: Union[Unset, str] = UNSET,
    provider: Union[Unset, str] = UNSET,
    status: Union[Unset, GetLogsFilteredStatus] = UNSET,
    media_type: Union[Unset, GetLogsFilteredMediaType] = UNSET,
    key_id: Union[Unset, str] = UNSET,
    user_id: Union[Unset, str] = UNSET,
    end_user: Union[Unset, str] = UNSET,
    tag: Union[Unset, str] = UNSET,
    from_: Union[Unset, str] = UNSET,
    to: Union[Unset, str] = UNSET,
    format_: Union[Unset, str] = UNSET,
    org_id: Union[Unset, str] = UNSET,
    metadata: Union[Unset, "GetLogsFilteredMetadata"] = UNSET,
) -> Response[Union[ErrorResponse, PaginatedResponseRequestLog]]:
    """GET /v1/logs — Paginated + filtered request logs. Supports `?format=csv`.

     Each says whose it was: the key, the person, the end user and the tags,
    and any of them narrows the list. A person who may read only their own (a
    Member or a Viewer) finds the requests they made, signed in or with an API
    key they own, and so does such a key.

    `metadata[<key>]=<value>` (repeatable) keeps the requests whose `metadata`
    holds every pair. An `error` over 16 KiB isn't in a list: its row says so
    in `left_out`, and `GET /v1/logs/{id}` has it.

    Args:
        page (Union[Unset, int]):  Default: 1.
        per_page (Union[Unset, int]):  Default: 50.
        id (Union[Unset, str]):
        model (Union[Unset, str]):
        provider (Union[Unset, str]):
        status (Union[Unset, GetLogsFilteredStatus]): The statuses a logged request has, for the
            document. (One that runs is `pending` there until it ends.)
        media_type (Union[Unset, GetLogsFilteredMediaType]):
        key_id (Union[Unset, str]):
        user_id (Union[Unset, str]):
        end_user (Union[Unset, str]):
        tag (Union[Unset, str]):
        from_ (Union[Unset, str]):
        to (Union[Unset, str]):
        format_ (Union[Unset, str]):
        org_id (Union[Unset, str]):
        metadata (Union[Unset, GetLogsFilteredMetadata]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, PaginatedResponseRequestLog]]
    """

    kwargs = _get_kwargs(
        page=page,
        per_page=per_page,
        id=id,
        model=model,
        provider=provider,
        status=status,
        media_type=media_type,
        key_id=key_id,
        user_id=user_id,
        end_user=end_user,
        tag=tag,
        from_=from_,
        to=to,
        format_=format_,
        org_id=org_id,
        metadata=metadata,
    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)


def sync(
    *,
    client: Union[AuthenticatedClient, Client],
    page: Union[Unset, int] = 1,
    per_page: Union[Unset, int] = 50,
    id: Union[Unset, str] = UNSET,
    model: Union[Unset, str] = UNSET,
    provider: Union[Unset, str] = UNSET,
    status: Union[Unset, GetLogsFilteredStatus] = UNSET,
    media_type: Union[Unset, GetLogsFilteredMediaType] = UNSET,
    key_id: Union[Unset, str] = UNSET,
    user_id: Union[Unset, str] = UNSET,
    end_user: Union[Unset, str] = UNSET,
    tag: Union[Unset, str] = UNSET,
    from_: Union[Unset, str] = UNSET,
    to: Union[Unset, str] = UNSET,
    format_: Union[Unset, str] = UNSET,
    org_id: Union[Unset, str] = UNSET,
    metadata: Union[Unset, "GetLogsFilteredMetadata"] = UNSET,
) -> Optional[Union[ErrorResponse, PaginatedResponseRequestLog]]:
    """GET /v1/logs — Paginated + filtered request logs. Supports `?format=csv`.

     Each says whose it was: the key, the person, the end user and the tags,
    and any of them narrows the list. A person who may read only their own (a
    Member or a Viewer) finds the requests they made, signed in or with an API
    key they own, and so does such a key.

    `metadata[<key>]=<value>` (repeatable) keeps the requests whose `metadata`
    holds every pair. An `error` over 16 KiB isn't in a list: its row says so
    in `left_out`, and `GET /v1/logs/{id}` has it.

    Args:
        page (Union[Unset, int]):  Default: 1.
        per_page (Union[Unset, int]):  Default: 50.
        id (Union[Unset, str]):
        model (Union[Unset, str]):
        provider (Union[Unset, str]):
        status (Union[Unset, GetLogsFilteredStatus]): The statuses a logged request has, for the
            document. (One that runs is `pending` there until it ends.)
        media_type (Union[Unset, GetLogsFilteredMediaType]):
        key_id (Union[Unset, str]):
        user_id (Union[Unset, str]):
        end_user (Union[Unset, str]):
        tag (Union[Unset, str]):
        from_ (Union[Unset, str]):
        to (Union[Unset, str]):
        format_ (Union[Unset, str]):
        org_id (Union[Unset, str]):
        metadata (Union[Unset, GetLogsFilteredMetadata]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, PaginatedResponseRequestLog]
    """

    return sync_detailed(
        client=client,
        page=page,
        per_page=per_page,
        id=id,
        model=model,
        provider=provider,
        status=status,
        media_type=media_type,
        key_id=key_id,
        user_id=user_id,
        end_user=end_user,
        tag=tag,
        from_=from_,
        to=to,
        format_=format_,
        org_id=org_id,
        metadata=metadata,
    ).parsed


async def asyncio_detailed(
    *,
    client: Union[AuthenticatedClient, Client],
    page: Union[Unset, int] = 1,
    per_page: Union[Unset, int] = 50,
    id: Union[Unset, str] = UNSET,
    model: Union[Unset, str] = UNSET,
    provider: Union[Unset, str] = UNSET,
    status: Union[Unset, GetLogsFilteredStatus] = UNSET,
    media_type: Union[Unset, GetLogsFilteredMediaType] = UNSET,
    key_id: Union[Unset, str] = UNSET,
    user_id: Union[Unset, str] = UNSET,
    end_user: Union[Unset, str] = UNSET,
    tag: Union[Unset, str] = UNSET,
    from_: Union[Unset, str] = UNSET,
    to: Union[Unset, str] = UNSET,
    format_: Union[Unset, str] = UNSET,
    org_id: Union[Unset, str] = UNSET,
    metadata: Union[Unset, "GetLogsFilteredMetadata"] = UNSET,
) -> Response[Union[ErrorResponse, PaginatedResponseRequestLog]]:
    """GET /v1/logs — Paginated + filtered request logs. Supports `?format=csv`.

     Each says whose it was: the key, the person, the end user and the tags,
    and any of them narrows the list. A person who may read only their own (a
    Member or a Viewer) finds the requests they made, signed in or with an API
    key they own, and so does such a key.

    `metadata[<key>]=<value>` (repeatable) keeps the requests whose `metadata`
    holds every pair. An `error` over 16 KiB isn't in a list: its row says so
    in `left_out`, and `GET /v1/logs/{id}` has it.

    Args:
        page (Union[Unset, int]):  Default: 1.
        per_page (Union[Unset, int]):  Default: 50.
        id (Union[Unset, str]):
        model (Union[Unset, str]):
        provider (Union[Unset, str]):
        status (Union[Unset, GetLogsFilteredStatus]): The statuses a logged request has, for the
            document. (One that runs is `pending` there until it ends.)
        media_type (Union[Unset, GetLogsFilteredMediaType]):
        key_id (Union[Unset, str]):
        user_id (Union[Unset, str]):
        end_user (Union[Unset, str]):
        tag (Union[Unset, str]):
        from_ (Union[Unset, str]):
        to (Union[Unset, str]):
        format_ (Union[Unset, str]):
        org_id (Union[Unset, str]):
        metadata (Union[Unset, GetLogsFilteredMetadata]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, PaginatedResponseRequestLog]]
    """

    kwargs = _get_kwargs(
        page=page,
        per_page=per_page,
        id=id,
        model=model,
        provider=provider,
        status=status,
        media_type=media_type,
        key_id=key_id,
        user_id=user_id,
        end_user=end_user,
        tag=tag,
        from_=from_,
        to=to,
        format_=format_,
        org_id=org_id,
        metadata=metadata,
    )

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)


async def asyncio(
    *,
    client: Union[AuthenticatedClient, Client],
    page: Union[Unset, int] = 1,
    per_page: Union[Unset, int] = 50,
    id: Union[Unset, str] = UNSET,
    model: Union[Unset, str] = UNSET,
    provider: Union[Unset, str] = UNSET,
    status: Union[Unset, GetLogsFilteredStatus] = UNSET,
    media_type: Union[Unset, GetLogsFilteredMediaType] = UNSET,
    key_id: Union[Unset, str] = UNSET,
    user_id: Union[Unset, str] = UNSET,
    end_user: Union[Unset, str] = UNSET,
    tag: Union[Unset, str] = UNSET,
    from_: Union[Unset, str] = UNSET,
    to: Union[Unset, str] = UNSET,
    format_: Union[Unset, str] = UNSET,
    org_id: Union[Unset, str] = UNSET,
    metadata: Union[Unset, "GetLogsFilteredMetadata"] = UNSET,
) -> Optional[Union[ErrorResponse, PaginatedResponseRequestLog]]:
    """GET /v1/logs — Paginated + filtered request logs. Supports `?format=csv`.

     Each says whose it was: the key, the person, the end user and the tags,
    and any of them narrows the list. A person who may read only their own (a
    Member or a Viewer) finds the requests they made, signed in or with an API
    key they own, and so does such a key.

    `metadata[<key>]=<value>` (repeatable) keeps the requests whose `metadata`
    holds every pair. An `error` over 16 KiB isn't in a list: its row says so
    in `left_out`, and `GET /v1/logs/{id}` has it.

    Args:
        page (Union[Unset, int]):  Default: 1.
        per_page (Union[Unset, int]):  Default: 50.
        id (Union[Unset, str]):
        model (Union[Unset, str]):
        provider (Union[Unset, str]):
        status (Union[Unset, GetLogsFilteredStatus]): The statuses a logged request has, for the
            document. (One that runs is `pending` there until it ends.)
        media_type (Union[Unset, GetLogsFilteredMediaType]):
        key_id (Union[Unset, str]):
        user_id (Union[Unset, str]):
        end_user (Union[Unset, str]):
        tag (Union[Unset, str]):
        from_ (Union[Unset, str]):
        to (Union[Unset, str]):
        format_ (Union[Unset, str]):
        org_id (Union[Unset, str]):
        metadata (Union[Unset, GetLogsFilteredMetadata]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, PaginatedResponseRequestLog]
    """

    return (
        await asyncio_detailed(
            client=client,
            page=page,
            per_page=per_page,
            id=id,
            model=model,
            provider=provider,
            status=status,
            media_type=media_type,
            key_id=key_id,
            user_id=user_id,
            end_user=end_user,
            tag=tag,
            from_=from_,
            to=to,
            format_=format_,
            org_id=org_id,
            metadata=metadata,
        )
    ).parsed

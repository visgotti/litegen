from http import HTTPStatus
from typing import Any, Dict, Optional, Union

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.error_response import ErrorResponse
from ...models.list_generations_media_type import ListGenerationsMediaType
from ...models.list_generations_status import ListGenerationsStatus
from ...models.paginated_response_generation import PaginatedResponseGeneration
from ...types import UNSET, Response, Unset


def _get_kwargs(
    *,
    page: Union[Unset, int] = 1,
    per_page: Union[Unset, int] = 50,
    status: Union[Unset, ListGenerationsStatus] = UNSET,
    media_type: Union[Unset, ListGenerationsMediaType] = UNSET,
    model: Union[Unset, str] = UNSET,
    key_id: Union[Unset, str] = UNSET,
    user_id: Union[Unset, str] = UNSET,
    end_user: Union[Unset, str] = UNSET,
    tag: Union[Unset, str] = UNSET,
    from_: Union[Unset, str] = UNSET,
    to: Union[Unset, str] = UNSET,
    org_id: Union[Unset, str] = UNSET,
) -> Dict[str, Any]:
    params: Dict[str, Any] = {}

    params["page"] = page

    params["per_page"] = per_page

    json_status: Union[Unset, str] = UNSET
    if not isinstance(status, Unset):
        json_status = status.value

    params["status"] = json_status

    json_media_type: Union[Unset, str] = UNSET
    if not isinstance(media_type, Unset):
        json_media_type = media_type.value

    params["media_type"] = json_media_type

    params["model"] = model

    params["key_id"] = key_id

    params["user_id"] = user_id

    params["end_user"] = end_user

    params["tag"] = tag

    params["from"] = from_

    params["to"] = to

    params["org_id"] = org_id

    params = {k: v for k, v in params.items() if v is not UNSET and v is not None}

    _kwargs: Dict[str, Any] = {
        "method": "get",
        "url": "/v1/generations",
        "params": params,
    }

    return _kwargs


def _parse_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Optional[Union[ErrorResponse, PaginatedResponseGeneration]]:
    if response.status_code == 200:
        response_200 = PaginatedResponseGeneration.from_dict(response.json())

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
) -> Response[Union[ErrorResponse, PaginatedResponseGeneration]]:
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
    status: Union[Unset, ListGenerationsStatus] = UNSET,
    media_type: Union[Unset, ListGenerationsMediaType] = UNSET,
    model: Union[Unset, str] = UNSET,
    key_id: Union[Unset, str] = UNSET,
    user_id: Union[Unset, str] = UNSET,
    end_user: Union[Unset, str] = UNSET,
    tag: Union[Unset, str] = UNSET,
    from_: Union[Unset, str] = UNSET,
    to: Union[Unset, str] = UNSET,
    org_id: Union[Unset, str] = UNSET,
) -> Response[Union[ErrorResponse, PaginatedResponseGeneration]]:
    r"""GET /v1/generations — Paginated list of generations. A person who may read
    only their own (a Member or a Viewer) finds those they made, signed in or
    with an API key they own, and so does such a key. What is large isn't in a
    list: a row whose request is over 16 KiB says so in `left_out`, and `GET
    /v1/generations/{id}` has it.
    Live: `curl \"http://localhost:4000/v1/generations?status=failed&per_page=50\" -H \"Authorization:
    Bearer sk_live_...\"`

    Args:
        page (Union[Unset, int]):  Default: 1.
        per_page (Union[Unset, int]):  Default: 50.
        status (Union[Unset, ListGenerationsStatus]):
        media_type (Union[Unset, ListGenerationsMediaType]):
        model (Union[Unset, str]):
        key_id (Union[Unset, str]):
        user_id (Union[Unset, str]):
        end_user (Union[Unset, str]):
        tag (Union[Unset, str]):
        from_ (Union[Unset, str]):
        to (Union[Unset, str]):
        org_id (Union[Unset, str]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, PaginatedResponseGeneration]]
    """

    kwargs = _get_kwargs(
        page=page,
        per_page=per_page,
        status=status,
        media_type=media_type,
        model=model,
        key_id=key_id,
        user_id=user_id,
        end_user=end_user,
        tag=tag,
        from_=from_,
        to=to,
        org_id=org_id,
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
    status: Union[Unset, ListGenerationsStatus] = UNSET,
    media_type: Union[Unset, ListGenerationsMediaType] = UNSET,
    model: Union[Unset, str] = UNSET,
    key_id: Union[Unset, str] = UNSET,
    user_id: Union[Unset, str] = UNSET,
    end_user: Union[Unset, str] = UNSET,
    tag: Union[Unset, str] = UNSET,
    from_: Union[Unset, str] = UNSET,
    to: Union[Unset, str] = UNSET,
    org_id: Union[Unset, str] = UNSET,
) -> Optional[Union[ErrorResponse, PaginatedResponseGeneration]]:
    r"""GET /v1/generations — Paginated list of generations. A person who may read
    only their own (a Member or a Viewer) finds those they made, signed in or
    with an API key they own, and so does such a key. What is large isn't in a
    list: a row whose request is over 16 KiB says so in `left_out`, and `GET
    /v1/generations/{id}` has it.
    Live: `curl \"http://localhost:4000/v1/generations?status=failed&per_page=50\" -H \"Authorization:
    Bearer sk_live_...\"`

    Args:
        page (Union[Unset, int]):  Default: 1.
        per_page (Union[Unset, int]):  Default: 50.
        status (Union[Unset, ListGenerationsStatus]):
        media_type (Union[Unset, ListGenerationsMediaType]):
        model (Union[Unset, str]):
        key_id (Union[Unset, str]):
        user_id (Union[Unset, str]):
        end_user (Union[Unset, str]):
        tag (Union[Unset, str]):
        from_ (Union[Unset, str]):
        to (Union[Unset, str]):
        org_id (Union[Unset, str]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, PaginatedResponseGeneration]
    """

    return sync_detailed(
        client=client,
        page=page,
        per_page=per_page,
        status=status,
        media_type=media_type,
        model=model,
        key_id=key_id,
        user_id=user_id,
        end_user=end_user,
        tag=tag,
        from_=from_,
        to=to,
        org_id=org_id,
    ).parsed


async def asyncio_detailed(
    *,
    client: Union[AuthenticatedClient, Client],
    page: Union[Unset, int] = 1,
    per_page: Union[Unset, int] = 50,
    status: Union[Unset, ListGenerationsStatus] = UNSET,
    media_type: Union[Unset, ListGenerationsMediaType] = UNSET,
    model: Union[Unset, str] = UNSET,
    key_id: Union[Unset, str] = UNSET,
    user_id: Union[Unset, str] = UNSET,
    end_user: Union[Unset, str] = UNSET,
    tag: Union[Unset, str] = UNSET,
    from_: Union[Unset, str] = UNSET,
    to: Union[Unset, str] = UNSET,
    org_id: Union[Unset, str] = UNSET,
) -> Response[Union[ErrorResponse, PaginatedResponseGeneration]]:
    r"""GET /v1/generations — Paginated list of generations. A person who may read
    only their own (a Member or a Viewer) finds those they made, signed in or
    with an API key they own, and so does such a key. What is large isn't in a
    list: a row whose request is over 16 KiB says so in `left_out`, and `GET
    /v1/generations/{id}` has it.
    Live: `curl \"http://localhost:4000/v1/generations?status=failed&per_page=50\" -H \"Authorization:
    Bearer sk_live_...\"`

    Args:
        page (Union[Unset, int]):  Default: 1.
        per_page (Union[Unset, int]):  Default: 50.
        status (Union[Unset, ListGenerationsStatus]):
        media_type (Union[Unset, ListGenerationsMediaType]):
        model (Union[Unset, str]):
        key_id (Union[Unset, str]):
        user_id (Union[Unset, str]):
        end_user (Union[Unset, str]):
        tag (Union[Unset, str]):
        from_ (Union[Unset, str]):
        to (Union[Unset, str]):
        org_id (Union[Unset, str]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, PaginatedResponseGeneration]]
    """

    kwargs = _get_kwargs(
        page=page,
        per_page=per_page,
        status=status,
        media_type=media_type,
        model=model,
        key_id=key_id,
        user_id=user_id,
        end_user=end_user,
        tag=tag,
        from_=from_,
        to=to,
        org_id=org_id,
    )

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)


async def asyncio(
    *,
    client: Union[AuthenticatedClient, Client],
    page: Union[Unset, int] = 1,
    per_page: Union[Unset, int] = 50,
    status: Union[Unset, ListGenerationsStatus] = UNSET,
    media_type: Union[Unset, ListGenerationsMediaType] = UNSET,
    model: Union[Unset, str] = UNSET,
    key_id: Union[Unset, str] = UNSET,
    user_id: Union[Unset, str] = UNSET,
    end_user: Union[Unset, str] = UNSET,
    tag: Union[Unset, str] = UNSET,
    from_: Union[Unset, str] = UNSET,
    to: Union[Unset, str] = UNSET,
    org_id: Union[Unset, str] = UNSET,
) -> Optional[Union[ErrorResponse, PaginatedResponseGeneration]]:
    r"""GET /v1/generations — Paginated list of generations. A person who may read
    only their own (a Member or a Viewer) finds those they made, signed in or
    with an API key they own, and so does such a key. What is large isn't in a
    list: a row whose request is over 16 KiB says so in `left_out`, and `GET
    /v1/generations/{id}` has it.
    Live: `curl \"http://localhost:4000/v1/generations?status=failed&per_page=50\" -H \"Authorization:
    Bearer sk_live_...\"`

    Args:
        page (Union[Unset, int]):  Default: 1.
        per_page (Union[Unset, int]):  Default: 50.
        status (Union[Unset, ListGenerationsStatus]):
        media_type (Union[Unset, ListGenerationsMediaType]):
        model (Union[Unset, str]):
        key_id (Union[Unset, str]):
        user_id (Union[Unset, str]):
        end_user (Union[Unset, str]):
        tag (Union[Unset, str]):
        from_ (Union[Unset, str]):
        to (Union[Unset, str]):
        org_id (Union[Unset, str]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, PaginatedResponseGeneration]
    """

    return (
        await asyncio_detailed(
            client=client,
            page=page,
            per_page=per_page,
            status=status,
            media_type=media_type,
            model=model,
            key_id=key_id,
            user_id=user_id,
            end_user=end_user,
            tag=tag,
            from_=from_,
            to=to,
            org_id=org_id,
        )
    ).parsed

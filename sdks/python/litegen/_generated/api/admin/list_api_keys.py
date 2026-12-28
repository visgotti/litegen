from http import HTTPStatus
from typing import Any, Dict, Optional, Union

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.api_key_list_response import ApiKeyListResponse
from ...models.error_response import ErrorResponse
from ...models.list_api_keys_status import ListApiKeysStatus
from ...types import UNSET, Response, Unset


def _get_kwargs(
    *,
    page: Union[Unset, int] = 1,
    per_page: Union[Unset, int] = 10000,
    q: Union[Unset, str] = UNSET,
    status: Union[Unset, ListApiKeysStatus] = UNSET,
) -> Dict[str, Any]:
    params: Dict[str, Any] = {}

    params["page"] = page

    params["per_page"] = per_page

    params["q"] = q

    json_status: Union[Unset, str] = UNSET
    if not isinstance(status, Unset):
        json_status = status.value

    params["status"] = json_status

    params = {k: v for k, v in params.items() if v is not UNSET and v is not None}

    _kwargs: Dict[str, Any] = {
        "method": "get",
        "url": "/v1/keys",
        "params": params,
    }

    return _kwargs


def _parse_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Optional[Union[ApiKeyListResponse, ErrorResponse]]:
    if response.status_code == 200:
        response_200 = ApiKeyListResponse.from_dict(response.json())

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
) -> Response[Union[ApiKeyListResponse, ErrorResponse]]:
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
    per_page: Union[Unset, int] = 10000,
    q: Union[Unset, str] = UNSET,
    status: Union[Unset, ListApiKeysStatus] = UNSET,
) -> Response[Union[ApiKeyListResponse, ErrorResponse]]:
    """GET /v1/keys — List API keys: whose each is, and when it was last used.

    Args:
        page (Union[Unset, int]):  Default: 1.
        per_page (Union[Unset, int]):  Default: 10000.
        q (Union[Unset, str]):
        status (Union[Unset, ListApiKeysStatus]): Whether an API key works, and why not.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ApiKeyListResponse, ErrorResponse]]
    """

    kwargs = _get_kwargs(
        page=page,
        per_page=per_page,
        q=q,
        status=status,
    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)


def sync(
    *,
    client: Union[AuthenticatedClient, Client],
    page: Union[Unset, int] = 1,
    per_page: Union[Unset, int] = 10000,
    q: Union[Unset, str] = UNSET,
    status: Union[Unset, ListApiKeysStatus] = UNSET,
) -> Optional[Union[ApiKeyListResponse, ErrorResponse]]:
    """GET /v1/keys — List API keys: whose each is, and when it was last used.

    Args:
        page (Union[Unset, int]):  Default: 1.
        per_page (Union[Unset, int]):  Default: 10000.
        q (Union[Unset, str]):
        status (Union[Unset, ListApiKeysStatus]): Whether an API key works, and why not.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ApiKeyListResponse, ErrorResponse]
    """

    return sync_detailed(
        client=client,
        page=page,
        per_page=per_page,
        q=q,
        status=status,
    ).parsed


async def asyncio_detailed(
    *,
    client: Union[AuthenticatedClient, Client],
    page: Union[Unset, int] = 1,
    per_page: Union[Unset, int] = 10000,
    q: Union[Unset, str] = UNSET,
    status: Union[Unset, ListApiKeysStatus] = UNSET,
) -> Response[Union[ApiKeyListResponse, ErrorResponse]]:
    """GET /v1/keys — List API keys: whose each is, and when it was last used.

    Args:
        page (Union[Unset, int]):  Default: 1.
        per_page (Union[Unset, int]):  Default: 10000.
        q (Union[Unset, str]):
        status (Union[Unset, ListApiKeysStatus]): Whether an API key works, and why not.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ApiKeyListResponse, ErrorResponse]]
    """

    kwargs = _get_kwargs(
        page=page,
        per_page=per_page,
        q=q,
        status=status,
    )

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)


async def asyncio(
    *,
    client: Union[AuthenticatedClient, Client],
    page: Union[Unset, int] = 1,
    per_page: Union[Unset, int] = 10000,
    q: Union[Unset, str] = UNSET,
    status: Union[Unset, ListApiKeysStatus] = UNSET,
) -> Optional[Union[ApiKeyListResponse, ErrorResponse]]:
    """GET /v1/keys — List API keys: whose each is, and when it was last used.

    Args:
        page (Union[Unset, int]):  Default: 1.
        per_page (Union[Unset, int]):  Default: 10000.
        q (Union[Unset, str]):
        status (Union[Unset, ListApiKeysStatus]): Whether an API key works, and why not.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ApiKeyListResponse, ErrorResponse]
    """

    return (
        await asyncio_detailed(
            client=client,
            page=page,
            per_page=per_page,
            q=q,
            status=status,
        )
    ).parsed

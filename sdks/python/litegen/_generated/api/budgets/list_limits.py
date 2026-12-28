from http import HTTPStatus
from typing import Any, Dict, Optional, Union

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.error_response import ErrorResponse
from ...models.limits_list_response import LimitsListResponse
from ...types import UNSET, Response, Unset


def _get_kwargs(
    *,
    entity_type: Union[Unset, str] = UNSET,
    org_id: Union[Unset, str] = UNSET,
    page: Union[Unset, int] = UNSET,
    per_page: Union[Unset, int] = UNSET,
) -> Dict[str, Any]:
    params: Dict[str, Any] = {}

    params["entity_type"] = entity_type

    params["org_id"] = org_id

    params["page"] = page

    params["per_page"] = per_page

    params = {k: v for k, v in params.items() if v is not UNSET and v is not None}

    _kwargs: Dict[str, Any] = {
        "method": "get",
        "url": "/v1/limits",
        "params": params,
    }

    return _kwargs


def _parse_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Optional[Union[ErrorResponse, LimitsListResponse]]:
    if response.status_code == 200:
        response_200 = LimitsListResponse.from_dict(response.json())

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
) -> Response[Union[ErrorResponse, LimitsListResponse]]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: Union[AuthenticatedClient, Client],
    entity_type: Union[Unset, str] = UNSET,
    org_id: Union[Unset, str] = UNSET,
    page: Union[Unset, int] = UNSET,
    per_page: Union[Unset, int] = UNSET,
) -> Response[Union[ErrorResponse, LimitsListResponse]]:
    """GET /v1/limits — The limits rows in the caller's organization, newest
    first, a page at a time, each with the name of whom it holds. A row whose budget window has ended
    shows the
    window that runs now. The one with `entity_type` `org_cap` is what the
    gateway's operator lets the organization use, which only they change.

    Args:
        entity_type (Union[Unset, str]):
        org_id (Union[Unset, str]):
        page (Union[Unset, int]):
        per_page (Union[Unset, int]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, LimitsListResponse]]
    """

    kwargs = _get_kwargs(
        entity_type=entity_type,
        org_id=org_id,
        page=page,
        per_page=per_page,
    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)


def sync(
    *,
    client: Union[AuthenticatedClient, Client],
    entity_type: Union[Unset, str] = UNSET,
    org_id: Union[Unset, str] = UNSET,
    page: Union[Unset, int] = UNSET,
    per_page: Union[Unset, int] = UNSET,
) -> Optional[Union[ErrorResponse, LimitsListResponse]]:
    """GET /v1/limits — The limits rows in the caller's organization, newest
    first, a page at a time, each with the name of whom it holds. A row whose budget window has ended
    shows the
    window that runs now. The one with `entity_type` `org_cap` is what the
    gateway's operator lets the organization use, which only they change.

    Args:
        entity_type (Union[Unset, str]):
        org_id (Union[Unset, str]):
        page (Union[Unset, int]):
        per_page (Union[Unset, int]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, LimitsListResponse]
    """

    return sync_detailed(
        client=client,
        entity_type=entity_type,
        org_id=org_id,
        page=page,
        per_page=per_page,
    ).parsed


async def asyncio_detailed(
    *,
    client: Union[AuthenticatedClient, Client],
    entity_type: Union[Unset, str] = UNSET,
    org_id: Union[Unset, str] = UNSET,
    page: Union[Unset, int] = UNSET,
    per_page: Union[Unset, int] = UNSET,
) -> Response[Union[ErrorResponse, LimitsListResponse]]:
    """GET /v1/limits — The limits rows in the caller's organization, newest
    first, a page at a time, each with the name of whom it holds. A row whose budget window has ended
    shows the
    window that runs now. The one with `entity_type` `org_cap` is what the
    gateway's operator lets the organization use, which only they change.

    Args:
        entity_type (Union[Unset, str]):
        org_id (Union[Unset, str]):
        page (Union[Unset, int]):
        per_page (Union[Unset, int]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, LimitsListResponse]]
    """

    kwargs = _get_kwargs(
        entity_type=entity_type,
        org_id=org_id,
        page=page,
        per_page=per_page,
    )

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)


async def asyncio(
    *,
    client: Union[AuthenticatedClient, Client],
    entity_type: Union[Unset, str] = UNSET,
    org_id: Union[Unset, str] = UNSET,
    page: Union[Unset, int] = UNSET,
    per_page: Union[Unset, int] = UNSET,
) -> Optional[Union[ErrorResponse, LimitsListResponse]]:
    """GET /v1/limits — The limits rows in the caller's organization, newest
    first, a page at a time, each with the name of whom it holds. A row whose budget window has ended
    shows the
    window that runs now. The one with `entity_type` `org_cap` is what the
    gateway's operator lets the organization use, which only they change.

    Args:
        entity_type (Union[Unset, str]):
        org_id (Union[Unset, str]):
        page (Union[Unset, int]):
        per_page (Union[Unset, int]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, LimitsListResponse]
    """

    return (
        await asyncio_detailed(
            client=client,
            entity_type=entity_type,
            org_id=org_id,
            page=page,
            per_page=per_page,
        )
    ).parsed

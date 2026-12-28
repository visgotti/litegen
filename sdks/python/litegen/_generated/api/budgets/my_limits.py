from http import HTTPStatus
from typing import Any, Dict, Optional, Union

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.error_response import ErrorResponse
from ...models.limits_list_response import LimitsListResponse
from ...types import Response


def _get_kwargs() -> Dict[str, Any]:
    _kwargs: Dict[str, Any] = {
        "method": "get",
        "url": "/v1/limits/me",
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
) -> Response[Union[ErrorResponse, LimitsListResponse]]:
    """GET /v1/limits/me — Everything that limits the calling key or session: its
    key, org, app and member rows (LiteLLM's `/key/info` for the caller), what
    the gateway's operator lets its organization use (`org_cap`), the key's own
    quota and requests a minute (`key`), and whether its organization or
    application allows some models only (`models_restricted_by`).

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, LimitsListResponse]]
    """

    kwargs = _get_kwargs()

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)


def sync(
    *,
    client: Union[AuthenticatedClient, Client],
) -> Optional[Union[ErrorResponse, LimitsListResponse]]:
    """GET /v1/limits/me — Everything that limits the calling key or session: its
    key, org, app and member rows (LiteLLM's `/key/info` for the caller), what
    the gateway's operator lets its organization use (`org_cap`), the key's own
    quota and requests a minute (`key`), and whether its organization or
    application allows some models only (`models_restricted_by`).

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, LimitsListResponse]
    """

    return sync_detailed(
        client=client,
    ).parsed


async def asyncio_detailed(
    *,
    client: Union[AuthenticatedClient, Client],
) -> Response[Union[ErrorResponse, LimitsListResponse]]:
    """GET /v1/limits/me — Everything that limits the calling key or session: its
    key, org, app and member rows (LiteLLM's `/key/info` for the caller), what
    the gateway's operator lets its organization use (`org_cap`), the key's own
    quota and requests a minute (`key`), and whether its organization or
    application allows some models only (`models_restricted_by`).

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, LimitsListResponse]]
    """

    kwargs = _get_kwargs()

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)


async def asyncio(
    *,
    client: Union[AuthenticatedClient, Client],
) -> Optional[Union[ErrorResponse, LimitsListResponse]]:
    """GET /v1/limits/me — Everything that limits the calling key or session: its
    key, org, app and member rows (LiteLLM's `/key/info` for the caller), what
    the gateway's operator lets its organization use (`org_cap`), the key's own
    quota and requests a minute (`key`), and whether its organization or
    application allows some models only (`models_restricted_by`).

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, LimitsListResponse]
    """

    return (
        await asyncio_detailed(
            client=client,
        )
    ).parsed

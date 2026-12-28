from http import HTTPStatus
from typing import Any, Dict, Optional, Union

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.admin_list_models_media_type import AdminListModelsMediaType
from ...models.admin_list_models_source import AdminListModelsSource
from ...models.admin_model_list_response import AdminModelListResponse
from ...models.error_response import ErrorResponse
from ...types import UNSET, Response, Unset


def _get_kwargs(
    *,
    provider: Union[Unset, str] = UNSET,
    media_type: Union[Unset, AdminListModelsMediaType] = UNSET,
    source: Union[Unset, AdminListModelsSource] = UNSET,
    disabled: Union[Unset, bool] = UNSET,
) -> Dict[str, Any]:
    params: Dict[str, Any] = {}

    params["provider"] = provider

    json_media_type: Union[Unset, str] = UNSET
    if not isinstance(media_type, Unset):
        json_media_type = media_type.value

    params["media_type"] = json_media_type

    json_source: Union[Unset, str] = UNSET
    if not isinstance(source, Unset):
        json_source = source.value

    params["source"] = json_source

    params["disabled"] = disabled

    params = {k: v for k, v in params.items() if v is not UNSET and v is not None}

    _kwargs: Dict[str, Any] = {
        "method": "get",
        "url": "/v1/admin/models",
        "params": params,
    }

    return _kwargs


def _parse_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Optional[Union[AdminModelListResponse, ErrorResponse]]:
    if response.status_code == 200:
        response_200 = AdminModelListResponse.from_dict(response.json())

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
) -> Response[Union[AdminModelListResponse, ErrorResponse]]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: Union[AuthenticatedClient, Client],
    provider: Union[Unset, str] = UNSET,
    media_type: Union[Unset, AdminListModelsMediaType] = UNSET,
    source: Union[Unset, AdminListModelsSource] = UNSET,
    disabled: Union[Unset, bool] = UNSET,
) -> Response[Union[AdminModelListResponse, ErrorResponse]]:
    """GET /v1/admin/models — Every model (catalog and runtime, enabled or not), or those that the filters
    leave.

    Args:
        provider (Union[Unset, str]):
        media_type (Union[Unset, AdminListModelsMediaType]):
        source (Union[Unset, AdminListModelsSource]): Where a served model definition comes from.
        disabled (Union[Unset, bool]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[AdminModelListResponse, ErrorResponse]]
    """

    kwargs = _get_kwargs(
        provider=provider,
        media_type=media_type,
        source=source,
        disabled=disabled,
    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)


def sync(
    *,
    client: Union[AuthenticatedClient, Client],
    provider: Union[Unset, str] = UNSET,
    media_type: Union[Unset, AdminListModelsMediaType] = UNSET,
    source: Union[Unset, AdminListModelsSource] = UNSET,
    disabled: Union[Unset, bool] = UNSET,
) -> Optional[Union[AdminModelListResponse, ErrorResponse]]:
    """GET /v1/admin/models — Every model (catalog and runtime, enabled or not), or those that the filters
    leave.

    Args:
        provider (Union[Unset, str]):
        media_type (Union[Unset, AdminListModelsMediaType]):
        source (Union[Unset, AdminListModelsSource]): Where a served model definition comes from.
        disabled (Union[Unset, bool]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[AdminModelListResponse, ErrorResponse]
    """

    return sync_detailed(
        client=client,
        provider=provider,
        media_type=media_type,
        source=source,
        disabled=disabled,
    ).parsed


async def asyncio_detailed(
    *,
    client: Union[AuthenticatedClient, Client],
    provider: Union[Unset, str] = UNSET,
    media_type: Union[Unset, AdminListModelsMediaType] = UNSET,
    source: Union[Unset, AdminListModelsSource] = UNSET,
    disabled: Union[Unset, bool] = UNSET,
) -> Response[Union[AdminModelListResponse, ErrorResponse]]:
    """GET /v1/admin/models — Every model (catalog and runtime, enabled or not), or those that the filters
    leave.

    Args:
        provider (Union[Unset, str]):
        media_type (Union[Unset, AdminListModelsMediaType]):
        source (Union[Unset, AdminListModelsSource]): Where a served model definition comes from.
        disabled (Union[Unset, bool]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[AdminModelListResponse, ErrorResponse]]
    """

    kwargs = _get_kwargs(
        provider=provider,
        media_type=media_type,
        source=source,
        disabled=disabled,
    )

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)


async def asyncio(
    *,
    client: Union[AuthenticatedClient, Client],
    provider: Union[Unset, str] = UNSET,
    media_type: Union[Unset, AdminListModelsMediaType] = UNSET,
    source: Union[Unset, AdminListModelsSource] = UNSET,
    disabled: Union[Unset, bool] = UNSET,
) -> Optional[Union[AdminModelListResponse, ErrorResponse]]:
    """GET /v1/admin/models — Every model (catalog and runtime, enabled or not), or those that the filters
    leave.

    Args:
        provider (Union[Unset, str]):
        media_type (Union[Unset, AdminListModelsMediaType]):
        source (Union[Unset, AdminListModelsSource]): Where a served model definition comes from.
        disabled (Union[Unset, bool]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[AdminModelListResponse, ErrorResponse]
    """

    return (
        await asyncio_detailed(
            client=client,
            provider=provider,
            media_type=media_type,
            source=source,
            disabled=disabled,
        )
    ).parsed

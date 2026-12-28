from http import HTTPStatus
from typing import Any, Dict, Optional, Union

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.error_response import ErrorResponse
from ...models.model_schema import ModelSchema
from ...types import Response


def _get_kwargs(
    id: str,
) -> Dict[str, Any]:
    _kwargs: Dict[str, Any] = {
        "method": "get",
        "url": "/v1/models/{id}".format(
            id=id,
        ),
    }

    return _kwargs


def _parse_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Optional[Union[ErrorResponse, ModelSchema]]:
    if response.status_code == 200:
        response_200 = ModelSchema.from_dict(response.json())

        return response_200
    if response.status_code == 401:
        response_401 = ErrorResponse.from_dict(response.json())

        return response_401
    if response.status_code == 403:
        response_403 = ErrorResponse.from_dict(response.json())

        return response_403
    if response.status_code == 404:
        response_404 = ErrorResponse.from_dict(response.json())

        return response_404
    if response.status_code == 410:
        response_410 = ErrorResponse.from_dict(response.json())

        return response_410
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
) -> Response[Union[ErrorResponse, ModelSchema]]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    id: str,
    *,
    client: Union[AuthenticatedClient, Client],
) -> Response[Union[ErrorResponse, ModelSchema]]:
    """GET /v1/models/{id} — Full schema for one model, as a caller should read it.

     Served, not raw. `params.output_formats` lists every container a caller may
    request — the vendor's own plus what litegen derives locally — with
    `derivable_values` saying which share one vendor job (see
    `ParamSpecStringArray`). A model still declaring the superseded scalar
    `output_format` is served under the canonical plural, so a client only ever
    has one spelling to render.

    Args:
        id (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, ModelSchema]]
    """

    kwargs = _get_kwargs(
        id=id,
    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)


def sync(
    id: str,
    *,
    client: Union[AuthenticatedClient, Client],
) -> Optional[Union[ErrorResponse, ModelSchema]]:
    """GET /v1/models/{id} — Full schema for one model, as a caller should read it.

     Served, not raw. `params.output_formats` lists every container a caller may
    request — the vendor's own plus what litegen derives locally — with
    `derivable_values` saying which share one vendor job (see
    `ParamSpecStringArray`). A model still declaring the superseded scalar
    `output_format` is served under the canonical plural, so a client only ever
    has one spelling to render.

    Args:
        id (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, ModelSchema]
    """

    return sync_detailed(
        id=id,
        client=client,
    ).parsed


async def asyncio_detailed(
    id: str,
    *,
    client: Union[AuthenticatedClient, Client],
) -> Response[Union[ErrorResponse, ModelSchema]]:
    """GET /v1/models/{id} — Full schema for one model, as a caller should read it.

     Served, not raw. `params.output_formats` lists every container a caller may
    request — the vendor's own plus what litegen derives locally — with
    `derivable_values` saying which share one vendor job (see
    `ParamSpecStringArray`). A model still declaring the superseded scalar
    `output_format` is served under the canonical plural, so a client only ever
    has one spelling to render.

    Args:
        id (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, ModelSchema]]
    """

    kwargs = _get_kwargs(
        id=id,
    )

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)


async def asyncio(
    id: str,
    *,
    client: Union[AuthenticatedClient, Client],
) -> Optional[Union[ErrorResponse, ModelSchema]]:
    """GET /v1/models/{id} — Full schema for one model, as a caller should read it.

     Served, not raw. `params.output_formats` lists every container a caller may
    request — the vendor's own plus what litegen derives locally — with
    `derivable_values` saying which share one vendor job (see
    `ParamSpecStringArray`). A model still declaring the superseded scalar
    `output_format` is served under the canonical plural, so a client only ever
    has one spelling to render.

    Args:
        id (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, ModelSchema]
    """

    return (
        await asyncio_detailed(
            id=id,
            client=client,
        )
    ).parsed

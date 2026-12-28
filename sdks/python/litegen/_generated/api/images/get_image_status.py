from http import HTTPStatus
from typing import Any, Dict, Optional, Union

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.error_response import ErrorResponse
from ...models.image_generation_state import ImageGenerationState
from ...types import Response


def _get_kwargs(
    id: str,
) -> Dict[str, Any]:
    _kwargs: Dict[str, Any] = {
        "method": "get",
        "url": "/v1/images/{id}".format(
            id=id,
        ),
    }

    return _kwargs


def _parse_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Optional[Union[ErrorResponse, ImageGenerationState]]:
    if response.status_code == 200:
        response_200 = ImageGenerationState.from_dict(response.json())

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
    if response.status_code == 404:
        response_404 = ErrorResponse.from_dict(response.json())

        return response_404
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
) -> Response[Union[ErrorResponse, ImageGenerationState]]:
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
) -> Response[Union[ErrorResponse, ImageGenerationState]]:
    """GET /v1/images/{id} — One image generation as it stands: what its call
    answers, with `status`, `progress` and `error`.

     For an image that runs on after its request (`Prefer: respond-async`, or a
    `504 vendor_timeout` that names its `generation_id`): ask until `status` is
    `completed`, `failed` or `cancelled`. One that was answered at once is read
    the same way later. docs/async-images.md.

    Args:
        id (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, ImageGenerationState]]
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
) -> Optional[Union[ErrorResponse, ImageGenerationState]]:
    """GET /v1/images/{id} — One image generation as it stands: what its call
    answers, with `status`, `progress` and `error`.

     For an image that runs on after its request (`Prefer: respond-async`, or a
    `504 vendor_timeout` that names its `generation_id`): ask until `status` is
    `completed`, `failed` or `cancelled`. One that was answered at once is read
    the same way later. docs/async-images.md.

    Args:
        id (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, ImageGenerationState]
    """

    return sync_detailed(
        id=id,
        client=client,
    ).parsed


async def asyncio_detailed(
    id: str,
    *,
    client: Union[AuthenticatedClient, Client],
) -> Response[Union[ErrorResponse, ImageGenerationState]]:
    """GET /v1/images/{id} — One image generation as it stands: what its call
    answers, with `status`, `progress` and `error`.

     For an image that runs on after its request (`Prefer: respond-async`, or a
    `504 vendor_timeout` that names its `generation_id`): ask until `status` is
    `completed`, `failed` or `cancelled`. One that was answered at once is read
    the same way later. docs/async-images.md.

    Args:
        id (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, ImageGenerationState]]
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
) -> Optional[Union[ErrorResponse, ImageGenerationState]]:
    """GET /v1/images/{id} — One image generation as it stands: what its call
    answers, with `status`, `progress` and `error`.

     For an image that runs on after its request (`Prefer: respond-async`, or a
    `504 vendor_timeout` that names its `generation_id`): ask until `status` is
    `completed`, `failed` or `cancelled`. One that was answered at once is read
    the same way later. docs/async-images.md.

    Args:
        id (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, ImageGenerationState]
    """

    return (
        await asyncio_detailed(
            id=id,
            client=client,
        )
    ).parsed

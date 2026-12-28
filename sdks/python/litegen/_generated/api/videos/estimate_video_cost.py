from http import HTTPStatus
from typing import Any, Dict, Optional, Union

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.cost_estimate import CostEstimate
from ...models.error_response import ErrorResponse
from ...models.video_generation_request import VideoGenerationRequest
from ...types import Response


def _get_kwargs(
    *,
    body: VideoGenerationRequest,
) -> Dict[str, Any]:
    headers: Dict[str, Any] = {}

    _kwargs: Dict[str, Any] = {
        "method": "post",
        "url": "/v1/videos/cost",
    }

    _body = body.to_dict()

    _kwargs["json"] = _body
    headers["Content-Type"] = "application/json"

    _kwargs["headers"] = headers
    return _kwargs


def _parse_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Optional[Union[CostEstimate, ErrorResponse]]:
    if response.status_code == 200:
        response_200 = CostEstimate.from_dict(response.json())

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
    if response.status_code == 408:
        response_408 = ErrorResponse.from_dict(response.json())

        return response_408
    if response.status_code == 409:
        response_409 = ErrorResponse.from_dict(response.json())

        return response_409
    if response.status_code == 410:
        response_410 = ErrorResponse.from_dict(response.json())

        return response_410
    if response.status_code == 413:
        response_413 = ErrorResponse.from_dict(response.json())

        return response_413
    if response.status_code == 422:
        response_422 = ErrorResponse.from_dict(response.json())

        return response_422
    if response.status_code == 429:
        response_429 = ErrorResponse.from_dict(response.json())

        return response_429
    if response.status_code == 500:
        response_500 = ErrorResponse.from_dict(response.json())

        return response_500
    if response.status_code == 503:
        response_503 = ErrorResponse.from_dict(response.json())

        return response_503
    if client.raise_on_unexpected_status:
        raise errors.UnexpectedStatus(response.status_code, response.content)
    else:
        return None


def _build_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Response[Union[CostEstimate, ErrorResponse]]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: Union[AuthenticatedClient, Client],
    body: VideoGenerationRequest,
) -> Response[Union[CostEstimate, ErrorResponse]]:
    """POST /v1/videos/cost — Estimate cost for video generation.

     Runs the same validation as the matching generation route and calls no
    vendor: a body this refuses, the generation refuses too, and so it does a
    model the caller may not use. It asks for no budget and no quota: anybody
    may ask what something costs. A model whose price follows its
    `source_video` (its rules read `source_seconds`) is quoted by the clip
    itself, read as the generation reads it.

    Args:
        body (VideoGenerationRequest):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[CostEstimate, ErrorResponse]]
    """

    kwargs = _get_kwargs(
        body=body,
    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)


def sync(
    *,
    client: Union[AuthenticatedClient, Client],
    body: VideoGenerationRequest,
) -> Optional[Union[CostEstimate, ErrorResponse]]:
    """POST /v1/videos/cost — Estimate cost for video generation.

     Runs the same validation as the matching generation route and calls no
    vendor: a body this refuses, the generation refuses too, and so it does a
    model the caller may not use. It asks for no budget and no quota: anybody
    may ask what something costs. A model whose price follows its
    `source_video` (its rules read `source_seconds`) is quoted by the clip
    itself, read as the generation reads it.

    Args:
        body (VideoGenerationRequest):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[CostEstimate, ErrorResponse]
    """

    return sync_detailed(
        client=client,
        body=body,
    ).parsed


async def asyncio_detailed(
    *,
    client: Union[AuthenticatedClient, Client],
    body: VideoGenerationRequest,
) -> Response[Union[CostEstimate, ErrorResponse]]:
    """POST /v1/videos/cost — Estimate cost for video generation.

     Runs the same validation as the matching generation route and calls no
    vendor: a body this refuses, the generation refuses too, and so it does a
    model the caller may not use. It asks for no budget and no quota: anybody
    may ask what something costs. A model whose price follows its
    `source_video` (its rules read `source_seconds`) is quoted by the clip
    itself, read as the generation reads it.

    Args:
        body (VideoGenerationRequest):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[CostEstimate, ErrorResponse]]
    """

    kwargs = _get_kwargs(
        body=body,
    )

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)


async def asyncio(
    *,
    client: Union[AuthenticatedClient, Client],
    body: VideoGenerationRequest,
) -> Optional[Union[CostEstimate, ErrorResponse]]:
    """POST /v1/videos/cost — Estimate cost for video generation.

     Runs the same validation as the matching generation route and calls no
    vendor: a body this refuses, the generation refuses too, and so it does a
    model the caller may not use. It asks for no budget and no quota: anybody
    may ask what something costs. A model whose price follows its
    `source_video` (its rules read `source_seconds`) is quoted by the clip
    itself, read as the generation reads it.

    Args:
        body (VideoGenerationRequest):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[CostEstimate, ErrorResponse]
    """

    return (
        await asyncio_detailed(
            client=client,
            body=body,
        )
    ).parsed

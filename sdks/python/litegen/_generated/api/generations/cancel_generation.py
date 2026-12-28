from http import HTTPStatus
from typing import Any, Dict, Optional, Union

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.cancel_generation_body import CancelGenerationBody
from ...models.cancelled_generation import CancelledGeneration
from ...models.error_response import ErrorResponse
from ...types import Response


def _get_kwargs(
    id: str,
    *,
    body: CancelGenerationBody,
) -> Dict[str, Any]:
    headers: Dict[str, Any] = {}

    _kwargs: Dict[str, Any] = {
        "method": "patch",
        "url": "/v1/generations/{id}".format(
            id=id,
        ),
    }

    _body = body.to_dict()

    _kwargs["json"] = _body
    headers["Content-Type"] = "application/json"

    _kwargs["headers"] = headers
    return _kwargs


def _parse_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Optional[Union[CancelledGeneration, ErrorResponse]]:
    if response.status_code == 200:
        response_200 = CancelledGeneration.from_dict(response.json())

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
    if response.status_code == 413:
        response_413 = ErrorResponse.from_dict(response.json())

        return response_413
    if response.status_code == 415:
        response_415 = ErrorResponse.from_dict(response.json())

        return response_415
    if response.status_code == 422:
        response_422 = ErrorResponse.from_dict(response.json())

        return response_422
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
) -> Response[Union[CancelledGeneration, ErrorResponse]]:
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
    body: CancelGenerationBody,
) -> Response[Union[CancelledGeneration, ErrorResponse]]:
    r"""PATCH /v1/generations/{id} — Cancel a generation, and give back what it was charged.
    Live: `curl -X PATCH http://localhost:4000/v1/generations/{id} -H \"Authorization: Bearer
    sk_live_...\" -H \"Content-Type: application/json\" -d '{\"status\":\"cancelled\"}'`

    Args:
        id (str):
        body (CancelGenerationBody):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[CancelledGeneration, ErrorResponse]]
    """

    kwargs = _get_kwargs(
        id=id,
        body=body,
    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)


def sync(
    id: str,
    *,
    client: Union[AuthenticatedClient, Client],
    body: CancelGenerationBody,
) -> Optional[Union[CancelledGeneration, ErrorResponse]]:
    r"""PATCH /v1/generations/{id} — Cancel a generation, and give back what it was charged.
    Live: `curl -X PATCH http://localhost:4000/v1/generations/{id} -H \"Authorization: Bearer
    sk_live_...\" -H \"Content-Type: application/json\" -d '{\"status\":\"cancelled\"}'`

    Args:
        id (str):
        body (CancelGenerationBody):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[CancelledGeneration, ErrorResponse]
    """

    return sync_detailed(
        id=id,
        client=client,
        body=body,
    ).parsed


async def asyncio_detailed(
    id: str,
    *,
    client: Union[AuthenticatedClient, Client],
    body: CancelGenerationBody,
) -> Response[Union[CancelledGeneration, ErrorResponse]]:
    r"""PATCH /v1/generations/{id} — Cancel a generation, and give back what it was charged.
    Live: `curl -X PATCH http://localhost:4000/v1/generations/{id} -H \"Authorization: Bearer
    sk_live_...\" -H \"Content-Type: application/json\" -d '{\"status\":\"cancelled\"}'`

    Args:
        id (str):
        body (CancelGenerationBody):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[CancelledGeneration, ErrorResponse]]
    """

    kwargs = _get_kwargs(
        id=id,
        body=body,
    )

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)


async def asyncio(
    id: str,
    *,
    client: Union[AuthenticatedClient, Client],
    body: CancelGenerationBody,
) -> Optional[Union[CancelledGeneration, ErrorResponse]]:
    r"""PATCH /v1/generations/{id} — Cancel a generation, and give back what it was charged.
    Live: `curl -X PATCH http://localhost:4000/v1/generations/{id} -H \"Authorization: Bearer
    sk_live_...\" -H \"Content-Type: application/json\" -d '{\"status\":\"cancelled\"}'`

    Args:
        id (str):
        body (CancelGenerationBody):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[CancelledGeneration, ErrorResponse]
    """

    return (
        await asyncio_detailed(
            id=id,
            client=client,
            body=body,
        )
    ).parsed

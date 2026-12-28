from http import HTTPStatus
from typing import Any, Dict, Optional, Union
from uuid import UUID

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.error_response import ErrorResponse
from ...models.webhook_delivery import WebhookDelivery
from ...types import Response


def _get_kwargs(
    id: UUID,
    attempt_id: str,
) -> Dict[str, Any]:
    _kwargs: Dict[str, Any] = {
        "method": "get",
        "url": "/v1/keys/{id}/webhook-deliveries/{attempt_id}".format(
            id=id,
            attempt_id=attempt_id,
        ),
    }

    return _kwargs


def _parse_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Optional[Union[ErrorResponse, WebhookDelivery]]:
    if response.status_code == 200:
        response_200 = WebhookDelivery.from_dict(response.json())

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
) -> Response[Union[ErrorResponse, WebhookDelivery]]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    id: UUID,
    attempt_id: str,
    *,
    client: Union[AuthenticatedClient, Client],
) -> Response[Union[ErrorResponse, WebhookDelivery]]:
    """GET /v1/keys/{id}/webhook-deliveries/{attempt_id} — One attempt of a webhook
    delivery, all of it, for whoever may list the key's deliveries. What was sent
    is kept nowhere else: `GET /v1/generations/{id}` has the generation as it is
    now.

    Args:
        id (UUID):
        attempt_id (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, WebhookDelivery]]
    """

    kwargs = _get_kwargs(
        id=id,
        attempt_id=attempt_id,
    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)


def sync(
    id: UUID,
    attempt_id: str,
    *,
    client: Union[AuthenticatedClient, Client],
) -> Optional[Union[ErrorResponse, WebhookDelivery]]:
    """GET /v1/keys/{id}/webhook-deliveries/{attempt_id} — One attempt of a webhook
    delivery, all of it, for whoever may list the key's deliveries. What was sent
    is kept nowhere else: `GET /v1/generations/{id}` has the generation as it is
    now.

    Args:
        id (UUID):
        attempt_id (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, WebhookDelivery]
    """

    return sync_detailed(
        id=id,
        attempt_id=attempt_id,
        client=client,
    ).parsed


async def asyncio_detailed(
    id: UUID,
    attempt_id: str,
    *,
    client: Union[AuthenticatedClient, Client],
) -> Response[Union[ErrorResponse, WebhookDelivery]]:
    """GET /v1/keys/{id}/webhook-deliveries/{attempt_id} — One attempt of a webhook
    delivery, all of it, for whoever may list the key's deliveries. What was sent
    is kept nowhere else: `GET /v1/generations/{id}` has the generation as it is
    now.

    Args:
        id (UUID):
        attempt_id (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, WebhookDelivery]]
    """

    kwargs = _get_kwargs(
        id=id,
        attempt_id=attempt_id,
    )

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)


async def asyncio(
    id: UUID,
    attempt_id: str,
    *,
    client: Union[AuthenticatedClient, Client],
) -> Optional[Union[ErrorResponse, WebhookDelivery]]:
    """GET /v1/keys/{id}/webhook-deliveries/{attempt_id} — One attempt of a webhook
    delivery, all of it, for whoever may list the key's deliveries. What was sent
    is kept nowhere else: `GET /v1/generations/{id}` has the generation as it is
    now.

    Args:
        id (UUID):
        attempt_id (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, WebhookDelivery]
    """

    return (
        await asyncio_detailed(
            id=id,
            attempt_id=attempt_id,
            client=client,
        )
    ).parsed

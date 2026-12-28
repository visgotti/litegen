from http import HTTPStatus
from typing import Any, Dict, Optional, Union
from uuid import UUID

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.api_key_detail import ApiKeyDetail
from ...models.error_response import ErrorResponse
from ...models.update_api_key_request import UpdateApiKeyRequest
from ...types import Response


def _get_kwargs(
    id: UUID,
    *,
    body: UpdateApiKeyRequest,
) -> Dict[str, Any]:
    headers: Dict[str, Any] = {}

    _kwargs: Dict[str, Any] = {
        "method": "patch",
        "url": "/v1/keys/{id}".format(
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
) -> Optional[Union[ApiKeyDetail, ErrorResponse]]:
    if response.status_code == 200:
        response_200 = ApiKeyDetail.from_dict(response.json())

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
) -> Response[Union[ApiKeyDetail, ErrorResponse]]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    id: UUID,
    *,
    client: Union[AuthenticatedClient, Client],
    body: UpdateApiKeyRequest,
) -> Response[Union[ApiKeyDetail, ErrorResponse]]:
    r"""PATCH /v1/keys/:id — Update an API key's quota/rpm/scopes/etc.
    Live: `curl -X PATCH http://localhost:4000/v1/keys/{id} -H \"Authorization: Bearer sk_live_...\" -H
    \"Content-Type: application/json\" -d '{\"rpm_limit\":120}'`

    Args:
        id (UUID):
        body (UpdateApiKeyRequest): Request body for PATCH /v1/keys/{id}, a JSON merge patch: a
            field left
            out stays as it is, `null` clears `token_quota`, `rpm_limit`,
            `webhook_url` and `expires_at`, and a value sets it. `name`, `scopes` and
            `is_active` can't be cleared: `null` leaves them as they are.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ApiKeyDetail, ErrorResponse]]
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
    id: UUID,
    *,
    client: Union[AuthenticatedClient, Client],
    body: UpdateApiKeyRequest,
) -> Optional[Union[ApiKeyDetail, ErrorResponse]]:
    r"""PATCH /v1/keys/:id — Update an API key's quota/rpm/scopes/etc.
    Live: `curl -X PATCH http://localhost:4000/v1/keys/{id} -H \"Authorization: Bearer sk_live_...\" -H
    \"Content-Type: application/json\" -d '{\"rpm_limit\":120}'`

    Args:
        id (UUID):
        body (UpdateApiKeyRequest): Request body for PATCH /v1/keys/{id}, a JSON merge patch: a
            field left
            out stays as it is, `null` clears `token_quota`, `rpm_limit`,
            `webhook_url` and `expires_at`, and a value sets it. `name`, `scopes` and
            `is_active` can't be cleared: `null` leaves them as they are.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ApiKeyDetail, ErrorResponse]
    """

    return sync_detailed(
        id=id,
        client=client,
        body=body,
    ).parsed


async def asyncio_detailed(
    id: UUID,
    *,
    client: Union[AuthenticatedClient, Client],
    body: UpdateApiKeyRequest,
) -> Response[Union[ApiKeyDetail, ErrorResponse]]:
    r"""PATCH /v1/keys/:id — Update an API key's quota/rpm/scopes/etc.
    Live: `curl -X PATCH http://localhost:4000/v1/keys/{id} -H \"Authorization: Bearer sk_live_...\" -H
    \"Content-Type: application/json\" -d '{\"rpm_limit\":120}'`

    Args:
        id (UUID):
        body (UpdateApiKeyRequest): Request body for PATCH /v1/keys/{id}, a JSON merge patch: a
            field left
            out stays as it is, `null` clears `token_quota`, `rpm_limit`,
            `webhook_url` and `expires_at`, and a value sets it. `name`, `scopes` and
            `is_active` can't be cleared: `null` leaves them as they are.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ApiKeyDetail, ErrorResponse]]
    """

    kwargs = _get_kwargs(
        id=id,
        body=body,
    )

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)


async def asyncio(
    id: UUID,
    *,
    client: Union[AuthenticatedClient, Client],
    body: UpdateApiKeyRequest,
) -> Optional[Union[ApiKeyDetail, ErrorResponse]]:
    r"""PATCH /v1/keys/:id — Update an API key's quota/rpm/scopes/etc.
    Live: `curl -X PATCH http://localhost:4000/v1/keys/{id} -H \"Authorization: Bearer sk_live_...\" -H
    \"Content-Type: application/json\" -d '{\"rpm_limit\":120}'`

    Args:
        id (UUID):
        body (UpdateApiKeyRequest): Request body for PATCH /v1/keys/{id}, a JSON merge patch: a
            field left
            out stays as it is, `null` clears `token_quota`, `rpm_limit`,
            `webhook_url` and `expires_at`, and a value sets it. `name`, `scopes` and
            `is_active` can't be cleared: `null` leaves them as they are.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ApiKeyDetail, ErrorResponse]
    """

    return (
        await asyncio_detailed(
            id=id,
            client=client,
            body=body,
        )
    ).parsed

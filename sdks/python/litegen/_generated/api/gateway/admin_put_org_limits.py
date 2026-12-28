from http import HTTPStatus
from typing import Any, Dict, Optional, Union

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.entity_limits import EntityLimits
from ...models.error_response import ErrorResponse
from ...models.limits_input import LimitsInput
from ...types import Response


def _get_kwargs(
    id: str,
    *,
    body: LimitsInput,
) -> Dict[str, Any]:
    headers: Dict[str, Any] = {}

    _kwargs: Dict[str, Any] = {
        "method": "put",
        "url": "/v1/admin/orgs/{id}/limits".format(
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
) -> Optional[Union[EntityLimits, ErrorResponse]]:
    if response.status_code == 200:
        response_200 = EntityLimits.from_dict(response.json())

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
) -> Response[Union[EntityLimits, ErrorResponse]]:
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
    body: LimitsInput,
) -> Response[Union[EntityLimits, ErrorResponse]]:
    """PUT /v1/admin/orgs/{id}/limits — Set what the gateway lets an organization
    use. Its people can read it and not change it. `max_budget_usd` counts only
    what runs on the gateway's own vendor keys, so 0 leaves the organization
    the models it has vendor keys of its own for; the other limits hold for
    every request it makes. These limits take the place of the gateway's
    default, budget and all. So while there is a default, a request says what of
    the budget: `max_budget_usd` is a number, or `null` for no budget at all.
    Left out, it is refused.

    Args:
        id (str):
        body (LimitsInput): Request body for `PUT …/limits`. A full replacement of the
            configurable
            fields: an omitted field is cleared. Accumulated spend is kept unless
            `budget_duration` changes, which starts a fresh window from now, with
            nothing spent.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[EntityLimits, ErrorResponse]]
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
    body: LimitsInput,
) -> Optional[Union[EntityLimits, ErrorResponse]]:
    """PUT /v1/admin/orgs/{id}/limits — Set what the gateway lets an organization
    use. Its people can read it and not change it. `max_budget_usd` counts only
    what runs on the gateway's own vendor keys, so 0 leaves the organization
    the models it has vendor keys of its own for; the other limits hold for
    every request it makes. These limits take the place of the gateway's
    default, budget and all. So while there is a default, a request says what of
    the budget: `max_budget_usd` is a number, or `null` for no budget at all.
    Left out, it is refused.

    Args:
        id (str):
        body (LimitsInput): Request body for `PUT …/limits`. A full replacement of the
            configurable
            fields: an omitted field is cleared. Accumulated spend is kept unless
            `budget_duration` changes, which starts a fresh window from now, with
            nothing spent.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[EntityLimits, ErrorResponse]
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
    body: LimitsInput,
) -> Response[Union[EntityLimits, ErrorResponse]]:
    """PUT /v1/admin/orgs/{id}/limits — Set what the gateway lets an organization
    use. Its people can read it and not change it. `max_budget_usd` counts only
    what runs on the gateway's own vendor keys, so 0 leaves the organization
    the models it has vendor keys of its own for; the other limits hold for
    every request it makes. These limits take the place of the gateway's
    default, budget and all. So while there is a default, a request says what of
    the budget: `max_budget_usd` is a number, or `null` for no budget at all.
    Left out, it is refused.

    Args:
        id (str):
        body (LimitsInput): Request body for `PUT …/limits`. A full replacement of the
            configurable
            fields: an omitted field is cleared. Accumulated spend is kept unless
            `budget_duration` changes, which starts a fresh window from now, with
            nothing spent.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[EntityLimits, ErrorResponse]]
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
    body: LimitsInput,
) -> Optional[Union[EntityLimits, ErrorResponse]]:
    """PUT /v1/admin/orgs/{id}/limits — Set what the gateway lets an organization
    use. Its people can read it and not change it. `max_budget_usd` counts only
    what runs on the gateway's own vendor keys, so 0 leaves the organization
    the models it has vendor keys of its own for; the other limits hold for
    every request it makes. These limits take the place of the gateway's
    default, budget and all. So while there is a default, a request says what of
    the budget: `max_budget_usd` is a number, or `null` for no budget at all.
    Left out, it is refused.

    Args:
        id (str):
        body (LimitsInput): Request body for `PUT …/limits`. A full replacement of the
            configurable
            fields: an omitted field is cleared. Accumulated spend is kept unless
            `budget_duration` changes, which starts a fresh window from now, with
            nothing spent.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[EntityLimits, ErrorResponse]
    """

    return (
        await asyncio_detailed(
            id=id,
            client=client,
            body=body,
        )
    ).parsed

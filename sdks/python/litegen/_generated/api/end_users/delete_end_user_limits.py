from http import HTTPStatus
from typing import Any, Dict, Optional, Union

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.deleted_response import DeletedResponse
from ...models.error_response import ErrorResponse
from ...types import UNSET, Response, Unset


def _get_kwargs(
    end_user_id: str,
    *,
    org_id: Union[Unset, str] = UNSET,
) -> Dict[str, Any]:
    params: Dict[str, Any] = {}

    params["org_id"] = org_id

    params = {k: v for k, v in params.items() if v is not UNSET and v is not None}

    _kwargs: Dict[str, Any] = {
        "method": "delete",
        "url": "/v1/end-users/{end_user_id}/limits".format(
            end_user_id=end_user_id,
        ),
        "params": params,
    }

    return _kwargs


def _parse_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Optional[Union[DeletedResponse, ErrorResponse]]:
    if response.status_code == 200:
        response_200 = DeletedResponse.from_dict(response.json())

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
) -> Response[Union[DeletedResponse, ErrorResponse]]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    end_user_id: str,
    *,
    client: Union[AuthenticatedClient, Client],
    org_id: Union[Unset, str] = UNSET,
) -> Response[Union[DeletedResponse, ErrorResponse]]:
    """DELETE /v1/end-users/{end_user_id}/limits — Take the limits set for an end
    user off. The gateway's default budget, if there is one, then holds it, with
    nothing spent.

    Args:
        end_user_id (str):
        org_id (Union[Unset, str]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[DeletedResponse, ErrorResponse]]
    """

    kwargs = _get_kwargs(
        end_user_id=end_user_id,
        org_id=org_id,
    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)


def sync(
    end_user_id: str,
    *,
    client: Union[AuthenticatedClient, Client],
    org_id: Union[Unset, str] = UNSET,
) -> Optional[Union[DeletedResponse, ErrorResponse]]:
    """DELETE /v1/end-users/{end_user_id}/limits — Take the limits set for an end
    user off. The gateway's default budget, if there is one, then holds it, with
    nothing spent.

    Args:
        end_user_id (str):
        org_id (Union[Unset, str]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[DeletedResponse, ErrorResponse]
    """

    return sync_detailed(
        end_user_id=end_user_id,
        client=client,
        org_id=org_id,
    ).parsed


async def asyncio_detailed(
    end_user_id: str,
    *,
    client: Union[AuthenticatedClient, Client],
    org_id: Union[Unset, str] = UNSET,
) -> Response[Union[DeletedResponse, ErrorResponse]]:
    """DELETE /v1/end-users/{end_user_id}/limits — Take the limits set for an end
    user off. The gateway's default budget, if there is one, then holds it, with
    nothing spent.

    Args:
        end_user_id (str):
        org_id (Union[Unset, str]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[DeletedResponse, ErrorResponse]]
    """

    kwargs = _get_kwargs(
        end_user_id=end_user_id,
        org_id=org_id,
    )

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)


async def asyncio(
    end_user_id: str,
    *,
    client: Union[AuthenticatedClient, Client],
    org_id: Union[Unset, str] = UNSET,
) -> Optional[Union[DeletedResponse, ErrorResponse]]:
    """DELETE /v1/end-users/{end_user_id}/limits — Take the limits set for an end
    user off. The gateway's default budget, if there is one, then holds it, with
    nothing spent.

    Args:
        end_user_id (str):
        org_id (Union[Unset, str]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[DeletedResponse, ErrorResponse]
    """

    return (
        await asyncio_detailed(
            end_user_id=end_user_id,
            client=client,
            org_id=org_id,
        )
    ).parsed

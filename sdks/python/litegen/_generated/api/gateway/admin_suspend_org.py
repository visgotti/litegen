from http import HTTPStatus
from typing import Any, Dict, Optional, Union

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.error_response import ErrorResponse
from ...models.org_view import OrgView
from ...models.suspend_org_request import SuspendOrgRequest
from ...types import Response


def _get_kwargs(
    id: str,
    *,
    body: Union["SuspendOrgRequest", None],
) -> Dict[str, Any]:
    headers: Dict[str, Any] = {}

    _kwargs: Dict[str, Any] = {
        "method": "post",
        "url": "/v1/admin/orgs/{id}/suspend".format(
            id=id,
        ),
    }

    _body: Union[Dict[str, Any], None]
    if isinstance(body, SuspendOrgRequest):
        _body = body.to_dict()
    else:
        _body = body

    _kwargs["json"] = _body
    headers["Content-Type"] = "application/json"

    _kwargs["headers"] = headers
    return _kwargs


def _parse_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Optional[Union[ErrorResponse, OrgView]]:
    if response.status_code == 200:
        response_200 = OrgView.from_dict(response.json())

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
) -> Response[Union[ErrorResponse, OrgView]]:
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
    body: Union["SuspendOrgRequest", None],
) -> Response[Union[ErrorResponse, OrgView]]:
    """POST /v1/admin/orgs/{id}/suspend — Stop an organization without deleting it:
    its keys and its people are refused whatever makes or changes something (403
    `org_suspended`, with the reason). They go on reading and downloading what
    it has, and its running jobs finish and are charged. Suspending it again
    changes the reason.

    Args:
        id (str):
        body (Union['SuspendOrgRequest', None]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, OrgView]]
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
    body: Union["SuspendOrgRequest", None],
) -> Optional[Union[ErrorResponse, OrgView]]:
    """POST /v1/admin/orgs/{id}/suspend — Stop an organization without deleting it:
    its keys and its people are refused whatever makes or changes something (403
    `org_suspended`, with the reason). They go on reading and downloading what
    it has, and its running jobs finish and are charged. Suspending it again
    changes the reason.

    Args:
        id (str):
        body (Union['SuspendOrgRequest', None]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, OrgView]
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
    body: Union["SuspendOrgRequest", None],
) -> Response[Union[ErrorResponse, OrgView]]:
    """POST /v1/admin/orgs/{id}/suspend — Stop an organization without deleting it:
    its keys and its people are refused whatever makes or changes something (403
    `org_suspended`, with the reason). They go on reading and downloading what
    it has, and its running jobs finish and are charged. Suspending it again
    changes the reason.

    Args:
        id (str):
        body (Union['SuspendOrgRequest', None]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, OrgView]]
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
    body: Union["SuspendOrgRequest", None],
) -> Optional[Union[ErrorResponse, OrgView]]:
    """POST /v1/admin/orgs/{id}/suspend — Stop an organization without deleting it:
    its keys and its people are refused whatever makes or changes something (403
    `org_suspended`, with the reason). They go on reading and downloading what
    it has, and its running jobs finish and are charged. Suspending it again
    changes the reason.

    Args:
        id (str):
        body (Union['SuspendOrgRequest', None]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, OrgView]
    """

    return (
        await asyncio_detailed(
            id=id,
            client=client,
            body=body,
        )
    ).parsed

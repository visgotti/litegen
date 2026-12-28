from http import HTTPStatus
from typing import Any, Dict, Optional, Union

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.error_response import ErrorResponse
from ...models.spend_logs_response import SpendLogsResponse
from ...models.spend_logs_status import SpendLogsStatus
from ...types import UNSET, Response, Unset


def _get_kwargs(
    *,
    id: Union[Unset, str] = UNSET,
    from_: Union[Unset, str] = UNSET,
    to: Union[Unset, str] = UNSET,
    org_id: Union[Unset, str] = UNSET,
    app_id: Union[Unset, str] = UNSET,
    key_id: Union[Unset, str] = UNSET,
    user_id: Union[Unset, str] = UNSET,
    end_user: Union[Unset, str] = UNSET,
    model: Union[Unset, str] = UNSET,
    provider: Union[Unset, str] = UNSET,
    tag: Union[Unset, str] = UNSET,
    status: Union[Unset, SpendLogsStatus] = UNSET,
    page: Union[Unset, int] = 1,
    per_page: Union[Unset, int] = 50,
) -> Dict[str, Any]:
    params: Dict[str, Any] = {}

    params["id"] = id

    params["from"] = from_

    params["to"] = to

    params["org_id"] = org_id

    params["app_id"] = app_id

    params["key_id"] = key_id

    params["user_id"] = user_id

    params["end_user"] = end_user

    params["model"] = model

    params["provider"] = provider

    params["tag"] = tag

    json_status: Union[Unset, str] = UNSET
    if not isinstance(status, Unset):
        json_status = status.value

    params["status"] = json_status

    params["page"] = page

    params["per_page"] = per_page

    params = {k: v for k, v in params.items() if v is not UNSET and v is not None}

    _kwargs: Dict[str, Any] = {
        "method": "get",
        "url": "/v1/spend/logs",
        "params": params,
    }

    return _kwargs


def _parse_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Optional[Union[ErrorResponse, SpendLogsResponse]]:
    if response.status_code == 200:
        response_200 = SpendLogsResponse.from_dict(response.json())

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
) -> Response[Union[ErrorResponse, SpendLogsResponse]]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: Union[AuthenticatedClient, Client],
    id: Union[Unset, str] = UNSET,
    from_: Union[Unset, str] = UNSET,
    to: Union[Unset, str] = UNSET,
    org_id: Union[Unset, str] = UNSET,
    app_id: Union[Unset, str] = UNSET,
    key_id: Union[Unset, str] = UNSET,
    user_id: Union[Unset, str] = UNSET,
    end_user: Union[Unset, str] = UNSET,
    model: Union[Unset, str] = UNSET,
    provider: Union[Unset, str] = UNSET,
    tag: Union[Unset, str] = UNSET,
    status: Union[Unset, SpendLogsStatus] = UNSET,
    page: Union[Unset, int] = 1,
    per_page: Union[Unset, int] = 50,
) -> Response[Union[ErrorResponse, SpendLogsResponse]]:
    """GET /v1/spend/logs — Attributed request log (key, user, end user, tags), newest first, with why a
    request failed.

    Args:
        id (Union[Unset, str]):
        from_ (Union[Unset, str]):
        to (Union[Unset, str]):
        org_id (Union[Unset, str]):
        app_id (Union[Unset, str]):
        key_id (Union[Unset, str]):
        user_id (Union[Unset, str]):
        end_user (Union[Unset, str]):
        model (Union[Unset, str]):
        provider (Union[Unset, str]):
        tag (Union[Unset, str]):
        status (Union[Unset, SpendLogsStatus]): The statuses a logged request has, for the
            document. (One that runs is `pending` there until it ends.)
        page (Union[Unset, int]):  Default: 1.
        per_page (Union[Unset, int]):  Default: 50.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, SpendLogsResponse]]
    """

    kwargs = _get_kwargs(
        id=id,
        from_=from_,
        to=to,
        org_id=org_id,
        app_id=app_id,
        key_id=key_id,
        user_id=user_id,
        end_user=end_user,
        model=model,
        provider=provider,
        tag=tag,
        status=status,
        page=page,
        per_page=per_page,
    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)


def sync(
    *,
    client: Union[AuthenticatedClient, Client],
    id: Union[Unset, str] = UNSET,
    from_: Union[Unset, str] = UNSET,
    to: Union[Unset, str] = UNSET,
    org_id: Union[Unset, str] = UNSET,
    app_id: Union[Unset, str] = UNSET,
    key_id: Union[Unset, str] = UNSET,
    user_id: Union[Unset, str] = UNSET,
    end_user: Union[Unset, str] = UNSET,
    model: Union[Unset, str] = UNSET,
    provider: Union[Unset, str] = UNSET,
    tag: Union[Unset, str] = UNSET,
    status: Union[Unset, SpendLogsStatus] = UNSET,
    page: Union[Unset, int] = 1,
    per_page: Union[Unset, int] = 50,
) -> Optional[Union[ErrorResponse, SpendLogsResponse]]:
    """GET /v1/spend/logs — Attributed request log (key, user, end user, tags), newest first, with why a
    request failed.

    Args:
        id (Union[Unset, str]):
        from_ (Union[Unset, str]):
        to (Union[Unset, str]):
        org_id (Union[Unset, str]):
        app_id (Union[Unset, str]):
        key_id (Union[Unset, str]):
        user_id (Union[Unset, str]):
        end_user (Union[Unset, str]):
        model (Union[Unset, str]):
        provider (Union[Unset, str]):
        tag (Union[Unset, str]):
        status (Union[Unset, SpendLogsStatus]): The statuses a logged request has, for the
            document. (One that runs is `pending` there until it ends.)
        page (Union[Unset, int]):  Default: 1.
        per_page (Union[Unset, int]):  Default: 50.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, SpendLogsResponse]
    """

    return sync_detailed(
        client=client,
        id=id,
        from_=from_,
        to=to,
        org_id=org_id,
        app_id=app_id,
        key_id=key_id,
        user_id=user_id,
        end_user=end_user,
        model=model,
        provider=provider,
        tag=tag,
        status=status,
        page=page,
        per_page=per_page,
    ).parsed


async def asyncio_detailed(
    *,
    client: Union[AuthenticatedClient, Client],
    id: Union[Unset, str] = UNSET,
    from_: Union[Unset, str] = UNSET,
    to: Union[Unset, str] = UNSET,
    org_id: Union[Unset, str] = UNSET,
    app_id: Union[Unset, str] = UNSET,
    key_id: Union[Unset, str] = UNSET,
    user_id: Union[Unset, str] = UNSET,
    end_user: Union[Unset, str] = UNSET,
    model: Union[Unset, str] = UNSET,
    provider: Union[Unset, str] = UNSET,
    tag: Union[Unset, str] = UNSET,
    status: Union[Unset, SpendLogsStatus] = UNSET,
    page: Union[Unset, int] = 1,
    per_page: Union[Unset, int] = 50,
) -> Response[Union[ErrorResponse, SpendLogsResponse]]:
    """GET /v1/spend/logs — Attributed request log (key, user, end user, tags), newest first, with why a
    request failed.

    Args:
        id (Union[Unset, str]):
        from_ (Union[Unset, str]):
        to (Union[Unset, str]):
        org_id (Union[Unset, str]):
        app_id (Union[Unset, str]):
        key_id (Union[Unset, str]):
        user_id (Union[Unset, str]):
        end_user (Union[Unset, str]):
        model (Union[Unset, str]):
        provider (Union[Unset, str]):
        tag (Union[Unset, str]):
        status (Union[Unset, SpendLogsStatus]): The statuses a logged request has, for the
            document. (One that runs is `pending` there until it ends.)
        page (Union[Unset, int]):  Default: 1.
        per_page (Union[Unset, int]):  Default: 50.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, SpendLogsResponse]]
    """

    kwargs = _get_kwargs(
        id=id,
        from_=from_,
        to=to,
        org_id=org_id,
        app_id=app_id,
        key_id=key_id,
        user_id=user_id,
        end_user=end_user,
        model=model,
        provider=provider,
        tag=tag,
        status=status,
        page=page,
        per_page=per_page,
    )

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)


async def asyncio(
    *,
    client: Union[AuthenticatedClient, Client],
    id: Union[Unset, str] = UNSET,
    from_: Union[Unset, str] = UNSET,
    to: Union[Unset, str] = UNSET,
    org_id: Union[Unset, str] = UNSET,
    app_id: Union[Unset, str] = UNSET,
    key_id: Union[Unset, str] = UNSET,
    user_id: Union[Unset, str] = UNSET,
    end_user: Union[Unset, str] = UNSET,
    model: Union[Unset, str] = UNSET,
    provider: Union[Unset, str] = UNSET,
    tag: Union[Unset, str] = UNSET,
    status: Union[Unset, SpendLogsStatus] = UNSET,
    page: Union[Unset, int] = 1,
    per_page: Union[Unset, int] = 50,
) -> Optional[Union[ErrorResponse, SpendLogsResponse]]:
    """GET /v1/spend/logs — Attributed request log (key, user, end user, tags), newest first, with why a
    request failed.

    Args:
        id (Union[Unset, str]):
        from_ (Union[Unset, str]):
        to (Union[Unset, str]):
        org_id (Union[Unset, str]):
        app_id (Union[Unset, str]):
        key_id (Union[Unset, str]):
        user_id (Union[Unset, str]):
        end_user (Union[Unset, str]):
        model (Union[Unset, str]):
        provider (Union[Unset, str]):
        tag (Union[Unset, str]):
        status (Union[Unset, SpendLogsStatus]): The statuses a logged request has, for the
            document. (One that runs is `pending` there until it ends.)
        page (Union[Unset, int]):  Default: 1.
        per_page (Union[Unset, int]):  Default: 50.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, SpendLogsResponse]
    """

    return (
        await asyncio_detailed(
            client=client,
            id=id,
            from_=from_,
            to=to,
            org_id=org_id,
            app_id=app_id,
            key_id=key_id,
            user_id=user_id,
            end_user=end_user,
            model=model,
            provider=provider,
            tag=tag,
            status=status,
            page=page,
            per_page=per_page,
        )
    ).parsed

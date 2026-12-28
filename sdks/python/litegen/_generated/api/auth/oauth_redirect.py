from http import HTTPStatus
from typing import Any, Dict, Optional, Union, cast

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.error_response import ErrorResponse
from ...types import UNSET, Response, Unset


def _get_kwargs(
    *,
    code: Union[Unset, str] = UNSET,
    state: Union[Unset, str] = UNSET,
    error: Union[Unset, str] = UNSET,
) -> Dict[str, Any]:
    params: Dict[str, Any] = {}

    params["code"] = code

    params["state"] = state

    params["error"] = error

    params = {k: v for k, v in params.items() if v is not UNSET and v is not None}

    _kwargs: Dict[str, Any] = {
        "method": "get",
        "url": "/auth/redirect",
        "params": params,
    }

    return _kwargs


def _parse_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Optional[Union[Any, ErrorResponse]]:
    if response.status_code == 302:
        response_302 = cast(Any, None)
        return response_302
    if response.status_code == 503:
        response_503 = ErrorResponse.from_dict(response.json())

        return response_503
    if client.raise_on_unexpected_status:
        raise errors.UnexpectedStatus(response.status_code, response.content)
    else:
        return None


def _build_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Response[Union[Any, ErrorResponse]]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: Union[AuthenticatedClient, Client],
    code: Union[Unset, str] = UNSET,
    state: Union[Unset, str] = UNSET,
    error: Union[Unset, str] = UNSET,
) -> Response[Union[Any, ErrorResponse]]:
    """GET /auth/redirect — Where GitHub and Google send the browser back to.

     Register this address at both, `{callback base}/auth/redirect`, with the base of
    `LITEGEN__OAUTH__CALLBACK_BASE`. A
    proxy that serves the API under a prefix strips it, so `/api/auth/redirect` arrives here as
    `/auth/redirect`.

    Args:
        code (Union[Unset, str]):
        state (Union[Unset, str]):
        error (Union[Unset, str]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[Any, ErrorResponse]]
    """

    kwargs = _get_kwargs(
        code=code,
        state=state,
        error=error,
    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)


def sync(
    *,
    client: Union[AuthenticatedClient, Client],
    code: Union[Unset, str] = UNSET,
    state: Union[Unset, str] = UNSET,
    error: Union[Unset, str] = UNSET,
) -> Optional[Union[Any, ErrorResponse]]:
    """GET /auth/redirect — Where GitHub and Google send the browser back to.

     Register this address at both, `{callback base}/auth/redirect`, with the base of
    `LITEGEN__OAUTH__CALLBACK_BASE`. A
    proxy that serves the API under a prefix strips it, so `/api/auth/redirect` arrives here as
    `/auth/redirect`.

    Args:
        code (Union[Unset, str]):
        state (Union[Unset, str]):
        error (Union[Unset, str]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[Any, ErrorResponse]
    """

    return sync_detailed(
        client=client,
        code=code,
        state=state,
        error=error,
    ).parsed


async def asyncio_detailed(
    *,
    client: Union[AuthenticatedClient, Client],
    code: Union[Unset, str] = UNSET,
    state: Union[Unset, str] = UNSET,
    error: Union[Unset, str] = UNSET,
) -> Response[Union[Any, ErrorResponse]]:
    """GET /auth/redirect — Where GitHub and Google send the browser back to.

     Register this address at both, `{callback base}/auth/redirect`, with the base of
    `LITEGEN__OAUTH__CALLBACK_BASE`. A
    proxy that serves the API under a prefix strips it, so `/api/auth/redirect` arrives here as
    `/auth/redirect`.

    Args:
        code (Union[Unset, str]):
        state (Union[Unset, str]):
        error (Union[Unset, str]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[Any, ErrorResponse]]
    """

    kwargs = _get_kwargs(
        code=code,
        state=state,
        error=error,
    )

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)


async def asyncio(
    *,
    client: Union[AuthenticatedClient, Client],
    code: Union[Unset, str] = UNSET,
    state: Union[Unset, str] = UNSET,
    error: Union[Unset, str] = UNSET,
) -> Optional[Union[Any, ErrorResponse]]:
    """GET /auth/redirect — Where GitHub and Google send the browser back to.

     Register this address at both, `{callback base}/auth/redirect`, with the base of
    `LITEGEN__OAUTH__CALLBACK_BASE`. A
    proxy that serves the API under a prefix strips it, so `/api/auth/redirect` arrives here as
    `/auth/redirect`.

    Args:
        code (Union[Unset, str]):
        state (Union[Unset, str]):
        error (Union[Unset, str]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[Any, ErrorResponse]
    """

    return (
        await asyncio_detailed(
            client=client,
            code=code,
            state=state,
            error=error,
        )
    ).parsed

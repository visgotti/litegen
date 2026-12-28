from http import HTTPStatus
from typing import Any, Dict, Optional, Union

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.error_response import ErrorResponse
from ...models.import_provider_keys_request import ImportProviderKeysRequest
from ...models.import_provider_keys_response import ImportProviderKeysResponse
from ...types import Response


def _get_kwargs(
    *,
    body: ImportProviderKeysRequest,
) -> Dict[str, Any]:
    headers: Dict[str, Any] = {}

    _kwargs: Dict[str, Any] = {
        "method": "post",
        "url": "/v1/admin/providers/import-keys",
    }

    _body = body.to_dict()

    _kwargs["json"] = _body
    headers["Content-Type"] = "application/json"

    _kwargs["headers"] = headers
    return _kwargs


def _parse_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Optional[Union[ErrorResponse, ImportProviderKeysResponse]]:
    if response.status_code == 200:
        response_200 = ImportProviderKeysResponse.from_dict(response.json())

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
) -> Response[Union[ErrorResponse, ImportProviderKeysResponse]]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: Union[AuthenticatedClient, Client],
    body: ImportProviderKeysRequest,
) -> Response[Union[ErrorResponse, ImportProviderKeysResponse]]:
    """POST /v1/admin/providers/import-keys — Copy provider API keys from a file
    on the server's disk into its database, encrypted, without showing them.
    The file is a `.env` file, a file of variables in a format litegen's config
    file may have (YAML, JSON, JSON5, TOML, INI, RON), or that config file
    itself, whose `providers` are read; its vendor variables (`OPENAI_API_KEY`, `FAL_KEY`, …) say
    whose key each is, with the region, api_base or workspace set beside them.
    Only files the operator listed in `provider_key_files` can be read. Each key is shown
    to its vendor first, with a request that costs nothing, and one the vendor
    refuses is not stored. The answer names each provider, the variables used
    and a key's last four characters, never a key. Start with `dry_run` to see
    what would change.

    Args:
        body (ImportProviderKeysRequest): Request body for `POST /v1/admin/providers/import-keys`.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, ImportProviderKeysResponse]]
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
    body: ImportProviderKeysRequest,
) -> Optional[Union[ErrorResponse, ImportProviderKeysResponse]]:
    """POST /v1/admin/providers/import-keys — Copy provider API keys from a file
    on the server's disk into its database, encrypted, without showing them.
    The file is a `.env` file, a file of variables in a format litegen's config
    file may have (YAML, JSON, JSON5, TOML, INI, RON), or that config file
    itself, whose `providers` are read; its vendor variables (`OPENAI_API_KEY`, `FAL_KEY`, …) say
    whose key each is, with the region, api_base or workspace set beside them.
    Only files the operator listed in `provider_key_files` can be read. Each key is shown
    to its vendor first, with a request that costs nothing, and one the vendor
    refuses is not stored. The answer names each provider, the variables used
    and a key's last four characters, never a key. Start with `dry_run` to see
    what would change.

    Args:
        body (ImportProviderKeysRequest): Request body for `POST /v1/admin/providers/import-keys`.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, ImportProviderKeysResponse]
    """

    return sync_detailed(
        client=client,
        body=body,
    ).parsed


async def asyncio_detailed(
    *,
    client: Union[AuthenticatedClient, Client],
    body: ImportProviderKeysRequest,
) -> Response[Union[ErrorResponse, ImportProviderKeysResponse]]:
    """POST /v1/admin/providers/import-keys — Copy provider API keys from a file
    on the server's disk into its database, encrypted, without showing them.
    The file is a `.env` file, a file of variables in a format litegen's config
    file may have (YAML, JSON, JSON5, TOML, INI, RON), or that config file
    itself, whose `providers` are read; its vendor variables (`OPENAI_API_KEY`, `FAL_KEY`, …) say
    whose key each is, with the region, api_base or workspace set beside them.
    Only files the operator listed in `provider_key_files` can be read. Each key is shown
    to its vendor first, with a request that costs nothing, and one the vendor
    refuses is not stored. The answer names each provider, the variables used
    and a key's last four characters, never a key. Start with `dry_run` to see
    what would change.

    Args:
        body (ImportProviderKeysRequest): Request body for `POST /v1/admin/providers/import-keys`.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, ImportProviderKeysResponse]]
    """

    kwargs = _get_kwargs(
        body=body,
    )

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)


async def asyncio(
    *,
    client: Union[AuthenticatedClient, Client],
    body: ImportProviderKeysRequest,
) -> Optional[Union[ErrorResponse, ImportProviderKeysResponse]]:
    """POST /v1/admin/providers/import-keys — Copy provider API keys from a file
    on the server's disk into its database, encrypted, without showing them.
    The file is a `.env` file, a file of variables in a format litegen's config
    file may have (YAML, JSON, JSON5, TOML, INI, RON), or that config file
    itself, whose `providers` are read; its vendor variables (`OPENAI_API_KEY`, `FAL_KEY`, …) say
    whose key each is, with the region, api_base or workspace set beside them.
    Only files the operator listed in `provider_key_files` can be read. Each key is shown
    to its vendor first, with a request that costs nothing, and one the vendor
    refuses is not stored. The answer names each provider, the variables used
    and a key's last four characters, never a key. Start with `dry_run` to see
    what would change.

    Args:
        body (ImportProviderKeysRequest): Request body for `POST /v1/admin/providers/import-keys`.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, ImportProviderKeysResponse]
    """

    return (
        await asyncio_detailed(
            client=client,
            body=body,
        )
    ).parsed

from http import HTTPStatus
from typing import Any, Dict, Optional, Union

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.error_response import ErrorResponse
from ...models.upload_link import UploadLink
from ...types import Response


def _get_kwargs() -> Dict[str, Any]:
    _kwargs: Dict[str, Any] = {
        "method": "post",
        "url": "/v1/uploads",
    }

    return _kwargs


def _parse_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Optional[Union[ErrorResponse, UploadLink]]:
    if response.status_code == 201:
        response_201 = UploadLink.from_dict(response.json())

        return response_201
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
) -> Response[Union[ErrorResponse, UploadLink]]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: Union[AuthenticatedClient, Client],
) -> Response[Union[ErrorResponse, UploadLink]]:
    r"""POST /v1/uploads — A link that takes one file from your machine, to use as an input.

     `PUT` the raw file to `upload_url` within 15 minutes
    (`curl -T photo.png \"<upload_url>\"`; no other header is needed), then pass
    `{ \"type\": \"upload\", \"value\": \"<id>\" }` in `reference_images`, or as
    `source_video` or `source_model` with its `format`. Only your own app can
    use it, and litegen deletes it 24 hours later.

    Live: `curl -X POST http://localhost:4000/v1/uploads -H \"Authorization: Bearer sk_live_...\"`

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, UploadLink]]
    """

    kwargs = _get_kwargs()

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)


def sync(
    *,
    client: Union[AuthenticatedClient, Client],
) -> Optional[Union[ErrorResponse, UploadLink]]:
    r"""POST /v1/uploads — A link that takes one file from your machine, to use as an input.

     `PUT` the raw file to `upload_url` within 15 minutes
    (`curl -T photo.png \"<upload_url>\"`; no other header is needed), then pass
    `{ \"type\": \"upload\", \"value\": \"<id>\" }` in `reference_images`, or as
    `source_video` or `source_model` with its `format`. Only your own app can
    use it, and litegen deletes it 24 hours later.

    Live: `curl -X POST http://localhost:4000/v1/uploads -H \"Authorization: Bearer sk_live_...\"`

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, UploadLink]
    """

    return sync_detailed(
        client=client,
    ).parsed


async def asyncio_detailed(
    *,
    client: Union[AuthenticatedClient, Client],
) -> Response[Union[ErrorResponse, UploadLink]]:
    r"""POST /v1/uploads — A link that takes one file from your machine, to use as an input.

     `PUT` the raw file to `upload_url` within 15 minutes
    (`curl -T photo.png \"<upload_url>\"`; no other header is needed), then pass
    `{ \"type\": \"upload\", \"value\": \"<id>\" }` in `reference_images`, or as
    `source_video` or `source_model` with its `format`. Only your own app can
    use it, and litegen deletes it 24 hours later.

    Live: `curl -X POST http://localhost:4000/v1/uploads -H \"Authorization: Bearer sk_live_...\"`

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, UploadLink]]
    """

    kwargs = _get_kwargs()

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)


async def asyncio(
    *,
    client: Union[AuthenticatedClient, Client],
) -> Optional[Union[ErrorResponse, UploadLink]]:
    r"""POST /v1/uploads — A link that takes one file from your machine, to use as an input.

     `PUT` the raw file to `upload_url` within 15 minutes
    (`curl -T photo.png \"<upload_url>\"`; no other header is needed), then pass
    `{ \"type\": \"upload\", \"value\": \"<id>\" }` in `reference_images`, or as
    `source_video` or `source_model` with its `format`. Only your own app can
    use it, and litegen deletes it 24 hours later.

    Live: `curl -X POST http://localhost:4000/v1/uploads -H \"Authorization: Bearer sk_live_...\"`

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, UploadLink]
    """

    return (
        await asyncio_detailed(
            client=client,
        )
    ).parsed

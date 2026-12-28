from http import HTTPStatus
from typing import Any, Dict, Optional, Union

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.error_response import ErrorResponse
from ...models.model_list_response import ModelListResponse
from ...models.model_task import ModelTask
from ...types import UNSET, Response, Unset


def _get_kwargs(
    *,
    media_type: Union[Unset, str] = UNSET,
    provider: Union[Unset, str] = UNSET,
    supports: Union[Unset, str] = UNSET,
    task: Union[Unset, ModelTask] = UNSET,
    all_: Union[Unset, bool] = UNSET,
    available: Union[Unset, bool] = UNSET,
) -> Dict[str, Any]:
    params: Dict[str, Any] = {}

    params["media_type"] = media_type

    params["provider"] = provider

    params["supports"] = supports

    json_task: Union[Unset, str] = UNSET
    if not isinstance(task, Unset):
        json_task = task.value

    params["task"] = json_task

    params["all"] = all_

    params["available"] = available

    params = {k: v for k, v in params.items() if v is not UNSET and v is not None}

    _kwargs: Dict[str, Any] = {
        "method": "get",
        "url": "/v1/models",
        "params": params,
    }

    return _kwargs


def _parse_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Optional[Union[ErrorResponse, ModelListResponse]]:
    if response.status_code == 200:
        response_200 = ModelListResponse.from_dict(response.json())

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
) -> Response[Union[ErrorResponse, ModelListResponse]]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: Union[AuthenticatedClient, Client],
    media_type: Union[Unset, str] = UNSET,
    provider: Union[Unset, str] = UNSET,
    supports: Union[Unset, str] = UNSET,
    task: Union[Unset, ModelTask] = UNSET,
    all_: Union[Unset, bool] = UNSET,
    available: Union[Unset, bool] = UNSET,
) -> Response[Union[ErrorResponse, ModelListResponse]]:
    """GET /v1/models — The models the caller may use (`?all=true`: every model the gateway serves).

    Args:
        media_type (Union[Unset, str]):
        provider (Union[Unset, str]):
        supports (Union[Unset, str]):
        task (Union[Unset, ModelTask]): What a catalog model does.

            An operation on an existing asset is a model of its own, submitted to its
            modality's one job endpoint: `tripo/rig` and `meshy/animate` go to
            `POST /v1/models3d/generations` like any generation, and are polled,
            priced, cancelled, re-hosted and billed the same way, because each
            produces a new asset.

            One task per model. `generate` is the default in every modality. It still
            covers image edits driven by `init` and `mask` references, and 3D models
            that infer text, image or multiview input from their references.
        all_ (Union[Unset, bool]):
        available (Union[Unset, bool]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, ModelListResponse]]
    """

    kwargs = _get_kwargs(
        media_type=media_type,
        provider=provider,
        supports=supports,
        task=task,
        all_=all_,
        available=available,
    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)


def sync(
    *,
    client: Union[AuthenticatedClient, Client],
    media_type: Union[Unset, str] = UNSET,
    provider: Union[Unset, str] = UNSET,
    supports: Union[Unset, str] = UNSET,
    task: Union[Unset, ModelTask] = UNSET,
    all_: Union[Unset, bool] = UNSET,
    available: Union[Unset, bool] = UNSET,
) -> Optional[Union[ErrorResponse, ModelListResponse]]:
    """GET /v1/models — The models the caller may use (`?all=true`: every model the gateway serves).

    Args:
        media_type (Union[Unset, str]):
        provider (Union[Unset, str]):
        supports (Union[Unset, str]):
        task (Union[Unset, ModelTask]): What a catalog model does.

            An operation on an existing asset is a model of its own, submitted to its
            modality's one job endpoint: `tripo/rig` and `meshy/animate` go to
            `POST /v1/models3d/generations` like any generation, and are polled,
            priced, cancelled, re-hosted and billed the same way, because each
            produces a new asset.

            One task per model. `generate` is the default in every modality. It still
            covers image edits driven by `init` and `mask` references, and 3D models
            that infer text, image or multiview input from their references.
        all_ (Union[Unset, bool]):
        available (Union[Unset, bool]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, ModelListResponse]
    """

    return sync_detailed(
        client=client,
        media_type=media_type,
        provider=provider,
        supports=supports,
        task=task,
        all_=all_,
        available=available,
    ).parsed


async def asyncio_detailed(
    *,
    client: Union[AuthenticatedClient, Client],
    media_type: Union[Unset, str] = UNSET,
    provider: Union[Unset, str] = UNSET,
    supports: Union[Unset, str] = UNSET,
    task: Union[Unset, ModelTask] = UNSET,
    all_: Union[Unset, bool] = UNSET,
    available: Union[Unset, bool] = UNSET,
) -> Response[Union[ErrorResponse, ModelListResponse]]:
    """GET /v1/models — The models the caller may use (`?all=true`: every model the gateway serves).

    Args:
        media_type (Union[Unset, str]):
        provider (Union[Unset, str]):
        supports (Union[Unset, str]):
        task (Union[Unset, ModelTask]): What a catalog model does.

            An operation on an existing asset is a model of its own, submitted to its
            modality's one job endpoint: `tripo/rig` and `meshy/animate` go to
            `POST /v1/models3d/generations` like any generation, and are polled,
            priced, cancelled, re-hosted and billed the same way, because each
            produces a new asset.

            One task per model. `generate` is the default in every modality. It still
            covers image edits driven by `init` and `mask` references, and 3D models
            that infer text, image or multiview input from their references.
        all_ (Union[Unset, bool]):
        available (Union[Unset, bool]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ErrorResponse, ModelListResponse]]
    """

    kwargs = _get_kwargs(
        media_type=media_type,
        provider=provider,
        supports=supports,
        task=task,
        all_=all_,
        available=available,
    )

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)


async def asyncio(
    *,
    client: Union[AuthenticatedClient, Client],
    media_type: Union[Unset, str] = UNSET,
    provider: Union[Unset, str] = UNSET,
    supports: Union[Unset, str] = UNSET,
    task: Union[Unset, ModelTask] = UNSET,
    all_: Union[Unset, bool] = UNSET,
    available: Union[Unset, bool] = UNSET,
) -> Optional[Union[ErrorResponse, ModelListResponse]]:
    """GET /v1/models — The models the caller may use (`?all=true`: every model the gateway serves).

    Args:
        media_type (Union[Unset, str]):
        provider (Union[Unset, str]):
        supports (Union[Unset, str]):
        task (Union[Unset, ModelTask]): What a catalog model does.

            An operation on an existing asset is a model of its own, submitted to its
            modality's one job endpoint: `tripo/rig` and `meshy/animate` go to
            `POST /v1/models3d/generations` like any generation, and are polled,
            priced, cancelled, re-hosted and billed the same way, because each
            produces a new asset.

            One task per model. `generate` is the default in every modality. It still
            covers image edits driven by `init` and `mask` references, and 3D models
            that infer text, image or multiview input from their references.
        all_ (Union[Unset, bool]):
        available (Union[Unset, bool]):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ErrorResponse, ModelListResponse]
    """

    return (
        await asyncio_detailed(
            client=client,
            media_type=media_type,
            provider=provider,
            supports=supports,
            task=task,
            all_=all_,
            available=available,
        )
    ).parsed

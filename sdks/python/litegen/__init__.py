"""LiteGen Python SDK.

>>> from litegen import LiteGenClient
>>> client = LiteGenClient(api_key="sk_live_...", base_url="http://localhost:4000")
>>> image = client.images.generate(prompt="a cat", model="openai/gpt-image-2.6-flare")
>>> image["data"][0]["url"]

The client answers with plain dicts. What each holds is a ``TypedDict`` in
``litegen.types``: ``ImageGenerationResponse``, ``VideoGenerationResponse``,
``ModelInfo`` and the rest.
"""
from __future__ import annotations

__version__ = "0.1.0"

from typing import TYPE_CHECKING, Any

from .client import DEFAULT_TIMEOUT, LiteGenClient, Model3dJob, VideoJob, is_accepted, response_meta
from .async_client import AsyncLiteGenClient, AsyncModel3dJob, AsyncVideoJob
from .errors import (
    LiteGenError,
    LiteGenAPIError,
    LiteGenConnectionError,
    LiteGenValidationError,
    LiteGenTimeoutError,
    LiteGenPollingTimeoutError,
)
from .polling import (
    JOB_DEFAULT_TIMEOUT,
    MODEL3D_DEFAULT_TIMEOUT,
    apoll_job,
    apoll_model3d,
    async_wait_for_job,
    async_wait_for_model3d_completion,
    async_wait_for_video_completion,
    poll_job,
    poll_model3d,
    wait_for_job,
    wait_for_model3d_completion,
    wait_for_video_completion,
)
# The 3D request/response shapes are static TypedDicts (plain dicts at runtime).
# The rest of litegen.types (ImageGenerationResponse, CostEstimate, UsageInfo,
# …) stays in that module: those names at this level belong to the generated
# classes below.
from .types import (
    Model3dAsset,
    Model3dConversion,
    Model3dConvertFormats,
    Model3dGenerateParams,
    Model3dGenerationResponse,
)
from .webhooks import verify_webhook


__all__ = [
    "__version__",
    "is_accepted",
    "LiteGenClient",
    "VideoJob",
    "Model3dJob",
    "AsyncLiteGenClient",
    "AsyncVideoJob",
    "AsyncModel3dJob",
    "LiteGenError",
    "LiteGenAPIError",
    "LiteGenConnectionError",
    "LiteGenValidationError",
    "LiteGenTimeoutError",
    "LiteGenPollingTimeoutError",
    "wait_for_video_completion",
    "async_wait_for_video_completion",
    "poll_job",
    "apoll_job",
    "wait_for_job",
    "async_wait_for_job",
    "poll_model3d",
    "apoll_model3d",
    "wait_for_model3d_completion",
    "async_wait_for_model3d_completion",
    "MODEL3D_DEFAULT_TIMEOUT",
    "JOB_DEFAULT_TIMEOUT",
    "DEFAULT_TIMEOUT",
    "response_meta",
    "verify_webhook",
    "Model3dGenerateParams",
    "Model3dGenerationResponse",
    "Model3dAsset",
    "Model3dConversion",
    "Model3dConvertFormats",
]

# Generated classes this level has had, though the client answers with dicts and
# never with one of them. They are loaded when somebody asks for one: they are
# 300 modules, and three times as slow to import as all the rest. A type checker
# isn't told of them, so that it says of `litegen.VideoGenerationResponse` as an
# answer's type that there is none here; `litegen.types` has the right one.
_GENERATED = [
    "ImageGenerationRequest", "ImageGenerationResponse", "ImageResult",
    "VideoGenerationRequest", "VideoGenerationResponse",
    "ReferenceImage", "RefImageKind",
    "GenerationStatus", "MediaType", "CostSource",
    "ModelInfo", "ModelSchema", "ModelCapabilities", "ModelPricing",
    "ModelCapabilityFlags", "CapabilityModelPricing", "CapabilityMediaType",
    "PromptSpec", "RefInputSpec", "RefRoleSpec", "RefProviderFormatMultipart",
    "ParamSpecBool", "ParamSpecInt", "ParamSpecFloat", "ParamSpecString",
    "ParamSpecSeed", "ParamSpecAspectRatio",
    "SizeSpecFreeform", "SizeSpecEnum",
    "CostEstimate", "UsageInfo",
    "ProxyStats", "RequestLog", "ProviderHealth",
    "ApiKeyInfo", "ApiKeyListResponse", "ApiKeyCreatedResponse",
    "ErrorResponse", "ErrorDetail",
    "HealthResponse", "LivenessResponse", "CacheStatus",
    "ModelListResponse", "CacheClearedResponse", "RevokeKeyResponse",
    "BaseGenerationRequest",
]

if not TYPE_CHECKING:
    __all__ += _GENERATED

    def __getattr__(name: str) -> Any:
        if name not in _GENERATED:
            raise AttributeError(f"module {__name__!r} has no attribute {name!r}")
        from ._generated import models

        return getattr(models, name)

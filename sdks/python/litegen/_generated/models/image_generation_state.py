from typing import TYPE_CHECKING, Any, Dict, List, Type, TypeVar, Union, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..models.generation_status import GenerationStatus
from ..types import UNSET, Unset

if TYPE_CHECKING:
    from ..models.image_generation_state_metadata_type_0 import (
        ImageGenerationStateMetadataType0,
    )
    from ..models.image_result import ImageResult
    from ..models.usage_info import UsageInfo


T = TypeVar("T", bound="ImageGenerationState")


@_attrs_define
class ImageGenerationState:
    """An image generation as it stands (`GET /v1/images/{id}`): what its call
    answers, and how far it has come.

        Attributes:
            created (int): Unix seconds when it was asked for.
            data (List['ImageResult']): The images, once it is `completed`: each by the URL of the file litegen
                kept, and never inline. Which `view` or `direction` one shows is in the
                call's own answer alone. Empty until then, and for good where nothing was
                kept or the files were deleted.
            id (str):
            model (str):
            progress (int): 0 to 100. Vendors mostly say no more than that a job runs, which is 50.
            provider (str): The provider that took it.
            status (GenerationStatus):
            error (Union[None, Unset, str]): Why it failed, when it did.
            metadata (Union['ImageGenerationStateMetadataType0', None, Unset]): The request's `metadata`, as sent.
            usage (Union['UsageInfo', None, Unset]): What was charged: 0 once a generation that failed or was cancelled has
                been refunded.
    """

    created: int
    data: List["ImageResult"]
    id: str
    model: str
    progress: int
    provider: str
    status: GenerationStatus
    error: Union[None, Unset, str] = UNSET
    metadata: Union["ImageGenerationStateMetadataType0", None, Unset] = UNSET
    usage: Union["UsageInfo", None, Unset] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        from ..models.image_generation_state_metadata_type_0 import (
            ImageGenerationStateMetadataType0,
        )
        from ..models.usage_info import UsageInfo

        created = self.created

        data = []
        for data_item_data in self.data:
            data_item = data_item_data.to_dict()
            data.append(data_item)

        id = self.id

        model = self.model

        progress = self.progress

        provider = self.provider

        status = self.status.value

        error: Union[None, Unset, str]
        if isinstance(self.error, Unset):
            error = UNSET
        else:
            error = self.error

        metadata: Union[Dict[str, Any], None, Unset]
        if isinstance(self.metadata, Unset):
            metadata = UNSET
        elif isinstance(self.metadata, ImageGenerationStateMetadataType0):
            metadata = self.metadata.to_dict()
        else:
            metadata = self.metadata

        usage: Union[Dict[str, Any], None, Unset]
        if isinstance(self.usage, Unset):
            usage = UNSET
        elif isinstance(self.usage, UsageInfo):
            usage = self.usage.to_dict()
        else:
            usage = self.usage

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "created": created,
                "data": data,
                "id": id,
                "model": model,
                "progress": progress,
                "provider": provider,
                "status": status,
            }
        )
        if error is not UNSET:
            field_dict["error"] = error
        if metadata is not UNSET:
            field_dict["metadata"] = metadata
        if usage is not UNSET:
            field_dict["usage"] = usage

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.image_generation_state_metadata_type_0 import (
            ImageGenerationStateMetadataType0,
        )
        from ..models.image_result import ImageResult
        from ..models.usage_info import UsageInfo

        d = src_dict.copy()
        created = d.pop("created")

        data = []
        _data = d.pop("data")
        for data_item_data in _data:
            data_item = ImageResult.from_dict(data_item_data)

            data.append(data_item)

        id = d.pop("id")

        model = d.pop("model")

        progress = d.pop("progress")

        provider = d.pop("provider")

        status = GenerationStatus(d.pop("status"))

        def _parse_error(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        error = _parse_error(d.pop("error", UNSET))

        def _parse_metadata(
            data: object,
        ) -> Union["ImageGenerationStateMetadataType0", None, Unset]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                metadata_type_0 = ImageGenerationStateMetadataType0.from_dict(data)

                return metadata_type_0
            except:  # noqa: E722
                pass
            return cast(Union["ImageGenerationStateMetadataType0", None, Unset], data)

        metadata = _parse_metadata(d.pop("metadata", UNSET))

        def _parse_usage(data: object) -> Union["UsageInfo", None, Unset]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                usage_type_1 = UsageInfo.from_dict(data)

                return usage_type_1
            except:  # noqa: E722
                pass
            return cast(Union["UsageInfo", None, Unset], data)

        usage = _parse_usage(d.pop("usage", UNSET))

        image_generation_state = cls(
            created=created,
            data=data,
            id=id,
            model=model,
            progress=progress,
            provider=provider,
            status=status,
            error=error,
            metadata=metadata,
            usage=usage,
        )

        image_generation_state.additional_properties = d
        return image_generation_state

    @property
    def additional_keys(self) -> List[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties

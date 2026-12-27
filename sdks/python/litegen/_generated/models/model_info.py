from typing import (
    TYPE_CHECKING,
    Any,
    Dict,
    List,
    Type,
    TypeVar,
    Union,
    cast,
)

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..models.media_type import MediaType
from ..models.model_status import ModelStatus
from ..types import UNSET, Unset

if TYPE_CHECKING:
    from ..models.model_capabilities import ModelCapabilities
    from ..models.model_pricing import ModelPricing


T = TypeVar("T", bound="ModelInfo")


@_attrs_define
class ModelInfo:
    """A model available through LiteGen.

    Attributes:
        capabilities (ModelCapabilities):
        created (int): Always 0: litegen doesn't know when a vendor made a model.
        id (str): The model's id, as a request names it: `openai/gpt-image-2.6-flare`.
        is_available (bool): Whether a generation with this model would reach a vendor for this
            caller: through a deployment of the model route that serves it,
            when one does, else through the model's own provider. Not where the key
            lacks what the model needs beside it (`needs_setting`), nor on the
            gateway's key for an organization whose budget there is 0.
        media_type (MediaType):
        name (str): Human-readable name.
        object_ (str): Always `model`. OpenAI's clients read this and the next two fields.
        owned_by (str): The provider, by OpenAI's name for it: the same as `provider`.
        provider (str): Provider name.
        status (ModelStatus): Where a model is in its vendor's lifecycle.
        deprecated_at (Union[None, Unset, str]): When the vendor deprecated it (`YYYY-MM-DD`).
        description (Union[Unset, str]): Description.
        needs_setting (Union[None, Unset, str]): What the model needs beside its provider's key, by the name
            `GET /v1/providers` lists it under (`settings`): a bucket
            (`s3_output_uri`) or a workspace (`workspace_id`). Absent: the key is
            enough.
        pricing (Union['ModelPricing', None, Unset]): Pricing information.
        replaced_by (Union[None, Unset, str]): The catalog model to move to.
        retires_at (Union[None, Unset, str]): The vendor's shutdown date (`YYYY-MM-DD`): litegen stops serving it the
            day after.
        tags (Union[Unset, List[str]]): Tags for filtering.
    """

    capabilities: "ModelCapabilities"
    created: int
    id: str
    is_available: bool
    media_type: MediaType
    name: str
    object_: str
    owned_by: str
    provider: str
    status: ModelStatus
    deprecated_at: Union[None, Unset, str] = UNSET
    description: Union[Unset, str] = UNSET
    needs_setting: Union[None, Unset, str] = UNSET
    pricing: Union["ModelPricing", None, Unset] = UNSET
    replaced_by: Union[None, Unset, str] = UNSET
    retires_at: Union[None, Unset, str] = UNSET
    tags: Union[Unset, List[str]] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        from ..models.model_pricing import ModelPricing

        capabilities = self.capabilities.to_dict()

        created = self.created

        id = self.id

        is_available = self.is_available

        media_type = self.media_type.value

        name = self.name

        object_ = self.object_

        owned_by = self.owned_by

        provider = self.provider

        status = self.status.value

        deprecated_at: Union[None, Unset, str]
        if isinstance(self.deprecated_at, Unset):
            deprecated_at = UNSET
        else:
            deprecated_at = self.deprecated_at

        description = self.description

        needs_setting: Union[None, Unset, str]
        if isinstance(self.needs_setting, Unset):
            needs_setting = UNSET
        else:
            needs_setting = self.needs_setting

        pricing: Union[Dict[str, Any], None, Unset]
        if isinstance(self.pricing, Unset):
            pricing = UNSET
        elif isinstance(self.pricing, ModelPricing):
            pricing = self.pricing.to_dict()
        else:
            pricing = self.pricing

        replaced_by: Union[None, Unset, str]
        if isinstance(self.replaced_by, Unset):
            replaced_by = UNSET
        else:
            replaced_by = self.replaced_by

        retires_at: Union[None, Unset, str]
        if isinstance(self.retires_at, Unset):
            retires_at = UNSET
        else:
            retires_at = self.retires_at

        tags: Union[Unset, List[str]] = UNSET
        if not isinstance(self.tags, Unset):
            tags = self.tags

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "capabilities": capabilities,
                "created": created,
                "id": id,
                "is_available": is_available,
                "media_type": media_type,
                "name": name,
                "object": object_,
                "owned_by": owned_by,
                "provider": provider,
                "status": status,
            }
        )
        if deprecated_at is not UNSET:
            field_dict["deprecated_at"] = deprecated_at
        if description is not UNSET:
            field_dict["description"] = description
        if needs_setting is not UNSET:
            field_dict["needs_setting"] = needs_setting
        if pricing is not UNSET:
            field_dict["pricing"] = pricing
        if replaced_by is not UNSET:
            field_dict["replaced_by"] = replaced_by
        if retires_at is not UNSET:
            field_dict["retires_at"] = retires_at
        if tags is not UNSET:
            field_dict["tags"] = tags

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.model_capabilities import ModelCapabilities
        from ..models.model_pricing import ModelPricing

        d = src_dict.copy()
        capabilities = ModelCapabilities.from_dict(d.pop("capabilities"))

        created = d.pop("created")

        id = d.pop("id")

        is_available = d.pop("is_available")

        media_type = MediaType(d.pop("media_type"))

        name = d.pop("name")

        object_ = d.pop("object")

        owned_by = d.pop("owned_by")

        provider = d.pop("provider")

        status = ModelStatus(d.pop("status"))

        def _parse_deprecated_at(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        deprecated_at = _parse_deprecated_at(d.pop("deprecated_at", UNSET))

        description = d.pop("description", UNSET)

        def _parse_needs_setting(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        needs_setting = _parse_needs_setting(d.pop("needs_setting", UNSET))

        def _parse_pricing(data: object) -> Union["ModelPricing", None, Unset]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                pricing_type_1 = ModelPricing.from_dict(data)

                return pricing_type_1
            except:  # noqa: E722
                pass
            return cast(Union["ModelPricing", None, Unset], data)

        pricing = _parse_pricing(d.pop("pricing", UNSET))

        def _parse_replaced_by(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        replaced_by = _parse_replaced_by(d.pop("replaced_by", UNSET))

        def _parse_retires_at(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        retires_at = _parse_retires_at(d.pop("retires_at", UNSET))

        tags = cast(List[str], d.pop("tags", UNSET))

        model_info = cls(
            capabilities=capabilities,
            created=created,
            id=id,
            is_available=is_available,
            media_type=media_type,
            name=name,
            object_=object_,
            owned_by=owned_by,
            provider=provider,
            status=status,
            deprecated_at=deprecated_at,
            description=description,
            needs_setting=needs_setting,
            pricing=pricing,
            replaced_by=replaced_by,
            retires_at=retires_at,
            tags=tags,
        )

        model_info.additional_properties = d
        return model_info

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

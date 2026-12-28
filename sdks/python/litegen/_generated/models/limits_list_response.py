from typing import TYPE_CHECKING, Any, Dict, List, Type, TypeVar, Union, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..models.entity_type import EntityType
from ..types import UNSET, Unset

if TYPE_CHECKING:
    from ..models.entity_limits import EntityLimits
    from ..models.key_allowance import KeyAllowance


T = TypeVar("T", bound="LimitsListResponse")


@_attrs_define
class LimitsListResponse:
    """Response for `GET /v1/limits` (a page, newest first) and `GET
    /v1/limits/me` (every row that applies to the caller, on one page, and what
    limits it beside them).

        Attributes:
            data (List['EntityLimits']):
            page (int):
            per_page (int):
            total (int): Rows on every page together.
            total_pages (int):
            key (Union['KeyAllowance', None, Unset]): `GET /v1/limits/me` alone: what the key that asks was given itself.
                Absent for anybody else, the master key included.
            models_restricted_by (Union[List[EntityType], None, Unset]): `GET /v1/limits/me` alone: who lets the caller
                generate with some models
                only, beside the `allowed_models` of a row: `org`, `app` or both. Empty
                when neither does. `GET /v1/models` lists the models that are left.
    """

    data: List["EntityLimits"]
    page: int
    per_page: int
    total: int
    total_pages: int
    key: Union["KeyAllowance", None, Unset] = UNSET
    models_restricted_by: Union[List[EntityType], None, Unset] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        from ..models.key_allowance import KeyAllowance

        data = []
        for data_item_data in self.data:
            data_item = data_item_data.to_dict()
            data.append(data_item)

        page = self.page

        per_page = self.per_page

        total = self.total

        total_pages = self.total_pages

        key: Union[Dict[str, Any], None, Unset]
        if isinstance(self.key, Unset):
            key = UNSET
        elif isinstance(self.key, KeyAllowance):
            key = self.key.to_dict()
        else:
            key = self.key

        models_restricted_by: Union[List[str], None, Unset]
        if isinstance(self.models_restricted_by, Unset):
            models_restricted_by = UNSET
        elif isinstance(self.models_restricted_by, list):
            models_restricted_by = []
            for models_restricted_by_type_0_item_data in self.models_restricted_by:
                models_restricted_by_type_0_item = (
                    models_restricted_by_type_0_item_data.value
                )
                models_restricted_by.append(models_restricted_by_type_0_item)

        else:
            models_restricted_by = self.models_restricted_by

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "data": data,
                "page": page,
                "per_page": per_page,
                "total": total,
                "total_pages": total_pages,
            }
        )
        if key is not UNSET:
            field_dict["key"] = key
        if models_restricted_by is not UNSET:
            field_dict["models_restricted_by"] = models_restricted_by

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.entity_limits import EntityLimits
        from ..models.key_allowance import KeyAllowance

        d = src_dict.copy()
        data = []
        _data = d.pop("data")
        for data_item_data in _data:
            data_item = EntityLimits.from_dict(data_item_data)

            data.append(data_item)

        page = d.pop("page")

        per_page = d.pop("per_page")

        total = d.pop("total")

        total_pages = d.pop("total_pages")

        def _parse_key(data: object) -> Union["KeyAllowance", None, Unset]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                key_type_1 = KeyAllowance.from_dict(data)

                return key_type_1
            except:  # noqa: E722
                pass
            return cast(Union["KeyAllowance", None, Unset], data)

        key = _parse_key(d.pop("key", UNSET))

        def _parse_models_restricted_by(
            data: object,
        ) -> Union[List[EntityType], None, Unset]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, list):
                    raise TypeError()
                models_restricted_by_type_0 = []
                _models_restricted_by_type_0 = data
                for (
                    models_restricted_by_type_0_item_data
                ) in _models_restricted_by_type_0:
                    models_restricted_by_type_0_item = EntityType(
                        models_restricted_by_type_0_item_data
                    )

                    models_restricted_by_type_0.append(models_restricted_by_type_0_item)

                return models_restricted_by_type_0
            except:  # noqa: E722
                pass
            return cast(Union[List[EntityType], None, Unset], data)

        models_restricted_by = _parse_models_restricted_by(
            d.pop("models_restricted_by", UNSET)
        )

        limits_list_response = cls(
            data=data,
            page=page,
            per_page=per_page,
            total=total,
            total_pages=total_pages,
            key=key,
            models_restricted_by=models_restricted_by,
        )

        limits_list_response.additional_properties = d
        return limits_list_response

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

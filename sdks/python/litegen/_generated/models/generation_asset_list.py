import datetime
from typing import TYPE_CHECKING, Any, Dict, List, Type, TypeVar, Union, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field
from dateutil.parser import isoparse

from ..types import UNSET, Unset

if TYPE_CHECKING:
    from ..models.generation_asset import GenerationAsset


T = TypeVar("T", bound="GenerationAssetList")


@_attrs_define
class GenerationAssetList:
    """`GET /v1/generations/{id}/assets`.

    Attributes:
        data (List['GenerationAsset']):
        generation_id (str):
        files_deleted_at (Union[None, Unset, datetime.datetime]): When litegen deleted the files, so that no link to one
            opens any more
            (`files_deleted_reason` in `GET /v1/generations/{id}` says why). Absent
            while they are kept.
        files_kept_until (Union[None, Unset, datetime.datetime]): Until when litegen keeps the files: it deletes them
            after that. Absent
            where they stay until somebody deletes them, where it kept none, and once
            they are gone.
    """

    data: List["GenerationAsset"]
    generation_id: str
    files_deleted_at: Union[None, Unset, datetime.datetime] = UNSET
    files_kept_until: Union[None, Unset, datetime.datetime] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        data = []
        for data_item_data in self.data:
            data_item = data_item_data.to_dict()
            data.append(data_item)

        generation_id = self.generation_id

        files_deleted_at: Union[None, Unset, str]
        if isinstance(self.files_deleted_at, Unset):
            files_deleted_at = UNSET
        elif isinstance(self.files_deleted_at, datetime.datetime):
            files_deleted_at = self.files_deleted_at.isoformat()
        else:
            files_deleted_at = self.files_deleted_at

        files_kept_until: Union[None, Unset, str]
        if isinstance(self.files_kept_until, Unset):
            files_kept_until = UNSET
        elif isinstance(self.files_kept_until, datetime.datetime):
            files_kept_until = self.files_kept_until.isoformat()
        else:
            files_kept_until = self.files_kept_until

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "data": data,
                "generation_id": generation_id,
            }
        )
        if files_deleted_at is not UNSET:
            field_dict["files_deleted_at"] = files_deleted_at
        if files_kept_until is not UNSET:
            field_dict["files_kept_until"] = files_kept_until

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.generation_asset import GenerationAsset

        d = src_dict.copy()
        data = []
        _data = d.pop("data")
        for data_item_data in _data:
            data_item = GenerationAsset.from_dict(data_item_data)

            data.append(data_item)

        generation_id = d.pop("generation_id")

        def _parse_files_deleted_at(
            data: object,
        ) -> Union[None, Unset, datetime.datetime]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, str):
                    raise TypeError()
                files_deleted_at_type_0 = isoparse(data)

                return files_deleted_at_type_0
            except:  # noqa: E722
                pass
            return cast(Union[None, Unset, datetime.datetime], data)

        files_deleted_at = _parse_files_deleted_at(d.pop("files_deleted_at", UNSET))

        def _parse_files_kept_until(
            data: object,
        ) -> Union[None, Unset, datetime.datetime]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, str):
                    raise TypeError()
                files_kept_until_type_0 = isoparse(data)

                return files_kept_until_type_0
            except:  # noqa: E722
                pass
            return cast(Union[None, Unset, datetime.datetime], data)

        files_kept_until = _parse_files_kept_until(d.pop("files_kept_until", UNSET))

        generation_asset_list = cls(
            data=data,
            generation_id=generation_id,
            files_deleted_at=files_deleted_at,
            files_kept_until=files_kept_until,
        )

        generation_asset_list.additional_properties = d
        return generation_asset_list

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

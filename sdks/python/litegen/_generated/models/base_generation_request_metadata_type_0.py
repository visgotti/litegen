from typing import Any, Dict, List, Type, TypeVar

from attrs import define as _attrs_define
from attrs import field as _attrs_field

T = TypeVar("T", bound="BaseGenerationRequestMetadataType0")


@_attrs_define
class BaseGenerationRequestMetadataType0:
    """Your own labels for the job: a map of string values,
    keys of letters, digits, `_`, `.` and `-`, at most 1 KB as JSON. Sent
    back as `metadata` on the answers to this request and its polls, kept on
    the generation as `metadata.request.metadata` (in `GET
    /v1/generations/{id}` and in the key's webhook), and filters
    `GET /v1/logs` and `GET /v1/stats` as `metadata.<key>=<value>`.

    """

    additional_properties: Dict[str, str] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        d = src_dict.copy()
        base_generation_request_metadata_type_0 = cls()

        base_generation_request_metadata_type_0.additional_properties = d
        return base_generation_request_metadata_type_0

    @property
    def additional_keys(self) -> List[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> str:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: str) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties

from typing import Any, Dict, List, Type, TypeVar

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..models.key_trouble import KeyTrouble

T = TypeVar("T", bound="KeyLeftAlone")


@_attrs_define
class KeyLeftAlone:
    """Why a key is left alone while another will do, and for how long yet.

    Attributes:
        for_seconds (int): How many seconds yet.
        why (KeyTrouble): What is wrong with the account that a call went out on. Where several keys were asked, the
            caller hears the last of
            these that one of them met: the one that passes first.
    """

    for_seconds: int
    why: KeyTrouble
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        for_seconds = self.for_seconds

        why = self.why.value

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "for_seconds": for_seconds,
                "why": why,
            }
        )

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        d = src_dict.copy()
        for_seconds = d.pop("for_seconds")

        why = KeyTrouble(d.pop("why"))

        key_left_alone = cls(
            for_seconds=for_seconds,
            why=why,
        )

        key_left_alone.additional_properties = d
        return key_left_alone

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

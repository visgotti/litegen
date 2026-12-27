from typing import Any, Dict, List, Type, TypeVar

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..models.key_verdict import KeyVerdict

T = TypeVar("T", bound="VendorKeyCheck")


@_attrs_define
class VendorKeyCheck:
    """What a vendor said about a key, asked with a request that costs nothing.

    Attributes:
        message (str): One sentence, with the vendor's own words where it gave any. Never a
            key.
        no_credit (bool): The vendor takes the key, and its account can't pay: nothing is made on
            it until somebody tops it up.
        verdict (KeyVerdict): What a vendor said about a key.
    """

    message: str
    no_credit: bool
    verdict: KeyVerdict
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        message = self.message

        no_credit = self.no_credit

        verdict = self.verdict.value

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "message": message,
                "no_credit": no_credit,
                "verdict": verdict,
            }
        )

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        d = src_dict.copy()
        message = d.pop("message")

        no_credit = d.pop("no_credit")

        verdict = KeyVerdict(d.pop("verdict"))

        vendor_key_check = cls(
            message=message,
            no_credit=no_credit,
            verdict=verdict,
        )

        vendor_key_check.additional_properties = d
        return vendor_key_check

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

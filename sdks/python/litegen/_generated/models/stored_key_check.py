from typing import TYPE_CHECKING, Any, Dict, List, Type, TypeVar

from attrs import define as _attrs_define
from attrs import field as _attrs_field

if TYPE_CHECKING:
    from ..models.vendor_key_check import VendorKeyCheck


T = TypeVar("T", bound="StoredKeyCheck")


@_attrs_define
class StoredKeyCheck:
    """Response for a question about a stored key: `POST
    /v1/orgs/{org_id}/provider-credentials/{provider}/check` and `POST
    /v1/admin/providers/{name}/check`.

        Attributes:
            vendor (VendorKeyCheck): What a vendor said about a key, asked with a request that costs nothing.
    """

    vendor: "VendorKeyCheck"
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        vendor = self.vendor.to_dict()

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "vendor": vendor,
            }
        )

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.vendor_key_check import VendorKeyCheck

        d = src_dict.copy()
        vendor = VendorKeyCheck.from_dict(d.pop("vendor"))

        stored_key_check = cls(
            vendor=vendor,
        )

        stored_key_check.additional_properties = d
        return stored_key_check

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

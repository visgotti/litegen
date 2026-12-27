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

from ..models.provider_key_import_status import ProviderKeyImportStatus
from ..types import UNSET, Unset

if TYPE_CHECKING:
    from ..models.vendor_key_check import VendorKeyCheck


T = TypeVar("T", bound="ImportedProviderKey")


@_attrs_define
class ImportedProviderKey:
    """One provider's outcome in an import. Never its key.

    Attributes:
        provider (str):
        status (ProviderKeyImportStatus): What an import did, or on a dry run would do, with one provider's key.
        variables (List[str]): The file's variables it was read from.
        detail (Union[None, Unset, str]):
        key_hint (Union[None, Unset, str]): Last 4 characters of the file's key, e.g. `…a1b2`.
        vendor (Union['VendorKeyCheck', None, Unset]): What the vendor said about the file's key; absent when it wasn't
            asked
            (`check: false`, or an incomplete credential).
    """

    provider: str
    status: ProviderKeyImportStatus
    variables: List[str]
    detail: Union[None, Unset, str] = UNSET
    key_hint: Union[None, Unset, str] = UNSET
    vendor: Union["VendorKeyCheck", None, Unset] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        from ..models.vendor_key_check import VendorKeyCheck

        provider = self.provider

        status = self.status.value

        variables = self.variables

        detail: Union[None, Unset, str]
        if isinstance(self.detail, Unset):
            detail = UNSET
        else:
            detail = self.detail

        key_hint: Union[None, Unset, str]
        if isinstance(self.key_hint, Unset):
            key_hint = UNSET
        else:
            key_hint = self.key_hint

        vendor: Union[Dict[str, Any], None, Unset]
        if isinstance(self.vendor, Unset):
            vendor = UNSET
        elif isinstance(self.vendor, VendorKeyCheck):
            vendor = self.vendor.to_dict()
        else:
            vendor = self.vendor

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "provider": provider,
                "status": status,
                "variables": variables,
            }
        )
        if detail is not UNSET:
            field_dict["detail"] = detail
        if key_hint is not UNSET:
            field_dict["key_hint"] = key_hint
        if vendor is not UNSET:
            field_dict["vendor"] = vendor

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.vendor_key_check import VendorKeyCheck

        d = src_dict.copy()
        provider = d.pop("provider")

        status = ProviderKeyImportStatus(d.pop("status"))

        variables = cast(List[str], d.pop("variables"))

        def _parse_detail(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        detail = _parse_detail(d.pop("detail", UNSET))

        def _parse_key_hint(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        key_hint = _parse_key_hint(d.pop("key_hint", UNSET))

        def _parse_vendor(data: object) -> Union["VendorKeyCheck", None, Unset]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                vendor_type_1 = VendorKeyCheck.from_dict(data)

                return vendor_type_1
            except:  # noqa: E722
                pass
            return cast(Union["VendorKeyCheck", None, Unset], data)

        vendor = _parse_vendor(d.pop("vendor", UNSET))

        imported_provider_key = cls(
            provider=provider,
            status=status,
            variables=variables,
            detail=detail,
            key_hint=key_hint,
            vendor=vendor,
        )

        imported_provider_key.additional_properties = d
        return imported_provider_key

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

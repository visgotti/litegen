from typing import TYPE_CHECKING, Any, Dict, List, Type, TypeVar, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field

if TYPE_CHECKING:
    from ..models.imported_provider_key import ImportedProviderKey


T = TypeVar("T", bound="ImportProviderKeysResponse")


@_attrs_define
class ImportProviderKeysResponse:
    """Response for `POST /v1/admin/providers/import-keys`. It holds no key.

    Attributes:
        data (List['ImportedProviderKey']): Each provider the file has a key for, by name.
        dry_run (bool):
        file (str): The file read, symlinks resolved.
        other_variables (int): How many other variables the file has; their names aren't shown.
        unmatched (List[str]): Variables whose name mentions a provider without being one litegen
            knows. Say whose they are in `variables` to import them.
        unreadable_lines (int): Lines that couldn't be read as a variable.
        warnings (List[str]):
    """

    data: List["ImportedProviderKey"]
    dry_run: bool
    file: str
    other_variables: int
    unmatched: List[str]
    unreadable_lines: int
    warnings: List[str]
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        data = []
        for data_item_data in self.data:
            data_item = data_item_data.to_dict()
            data.append(data_item)

        dry_run = self.dry_run

        file = self.file

        other_variables = self.other_variables

        unmatched = self.unmatched

        unreadable_lines = self.unreadable_lines

        warnings = self.warnings

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "data": data,
                "dry_run": dry_run,
                "file": file,
                "other_variables": other_variables,
                "unmatched": unmatched,
                "unreadable_lines": unreadable_lines,
                "warnings": warnings,
            }
        )

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.imported_provider_key import ImportedProviderKey

        d = src_dict.copy()
        data = []
        _data = d.pop("data")
        for data_item_data in _data:
            data_item = ImportedProviderKey.from_dict(data_item_data)

            data.append(data_item)

        dry_run = d.pop("dry_run")

        file = d.pop("file")

        other_variables = d.pop("other_variables")

        unmatched = cast(List[str], d.pop("unmatched"))

        unreadable_lines = d.pop("unreadable_lines")

        warnings = cast(List[str], d.pop("warnings"))

        import_provider_keys_response = cls(
            data=data,
            dry_run=dry_run,
            file=file,
            other_variables=other_variables,
            unmatched=unmatched,
            unreadable_lines=unreadable_lines,
            warnings=warnings,
        )

        import_provider_keys_response.additional_properties = d
        return import_provider_keys_response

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

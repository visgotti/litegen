from typing import Any, Dict, List, Type, TypeVar

from attrs import define as _attrs_define
from attrs import field as _attrs_field

T = TypeVar("T", bound="EffectiveRetries")


@_attrs_define
class EffectiveRetries:
    """Retries in force (`GET /v1/admin/settings`).

    Attributes:
        backoff_ms (int): The longest first wait before a retry.
        max_backoff_ms (int): The longest any wait may be.
        max_retries (int): Tries after the first for a retryable vendor error.
    """

    backoff_ms: int
    max_backoff_ms: int
    max_retries: int
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        backoff_ms = self.backoff_ms

        max_backoff_ms = self.max_backoff_ms

        max_retries = self.max_retries

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "backoff_ms": backoff_ms,
                "max_backoff_ms": max_backoff_ms,
                "max_retries": max_retries,
            }
        )

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        d = src_dict.copy()
        backoff_ms = d.pop("backoff_ms")

        max_backoff_ms = d.pop("max_backoff_ms")

        max_retries = d.pop("max_retries")

        effective_retries = cls(
            backoff_ms=backoff_ms,
            max_backoff_ms=max_backoff_ms,
            max_retries=max_retries,
        )

        effective_retries.additional_properties = d
        return effective_retries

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

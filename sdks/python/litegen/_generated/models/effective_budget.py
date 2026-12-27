from typing import Any, Dict, List, Type, TypeVar, Union, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

T = TypeVar("T", bound="EffectiveBudget")


@_attrs_define
class EffectiveBudget:
    """A default budget in force (`GET /v1/admin/settings`).

    Attributes:
        max_budget_usd (float):
        budget_duration (Union[None, Unset, str]): Its window, such as `30d`. Null: it never resets.
    """

    max_budget_usd: float
    budget_duration: Union[None, Unset, str] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        max_budget_usd = self.max_budget_usd

        budget_duration: Union[None, Unset, str]
        if isinstance(self.budget_duration, Unset):
            budget_duration = UNSET
        else:
            budget_duration = self.budget_duration

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "max_budget_usd": max_budget_usd,
            }
        )
        if budget_duration is not UNSET:
            field_dict["budget_duration"] = budget_duration

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        d = src_dict.copy()
        max_budget_usd = d.pop("max_budget_usd")

        def _parse_budget_duration(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        budget_duration = _parse_budget_duration(d.pop("budget_duration", UNSET))

        effective_budget = cls(
            max_budget_usd=max_budget_usd,
            budget_duration=budget_duration,
        )

        effective_budget.additional_properties = d
        return effective_budget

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

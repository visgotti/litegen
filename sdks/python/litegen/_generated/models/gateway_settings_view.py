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

from ..types import UNSET, Unset

if TYPE_CHECKING:
    from ..models.access_settings import AccessSettings
    from ..models.effective_breaker import EffectiveBreaker
    from ..models.effective_budget import EffectiveBudget
    from ..models.effective_cache import EffectiveCache
    from ..models.effective_retries import EffectiveRetries
    from ..models.gateway_setting_limits import GatewaySettingLimits
    from ..models.gateway_settings import GatewaySettings


T = TypeVar("T", bound="GatewaySettingsView")


@_attrs_define
class GatewaySettingsView:
    """Response for `GET /v1/admin/settings`: the stored overrides plus the
    values in effect.

        Attributes:
            cache_entries (int): Answers the cache holds now (on this replica).
            effective_cache (EffectiveCache): The cache in force (`GET /v1/admin/settings`).
            effective_circuit_breaker (EffectiveBreaker): The circuit breaker in force (`GET /v1/admin/settings`).
            effective_cost_markup_percent (float): The markup in force, on top of the vendor's price.
            effective_retries (EffectiveRetries): Retries in force (`GET /v1/admin/settings`).
            effective_storage_access (AccessSettings): The stored-output settings in force.
            effective_vendor_timeout_seconds (int): The vendor call timeout in force, in seconds.
            limits (GatewaySettingLimits): The range of each numeric gateway setting, named as the setting is: what
                `PUT /v1/admin/settings` holds it to, served so a client need not keep a
                copy. The default budgets have no upper bound, so they have none.
            settings (GatewaySettings): Gateway-wide settings editable at runtime.
            effective_default_end_user_budget (Union['EffectiveBudget', None, Unset]): The budget of an end user with no
                limits of its own: these settings',
                else `default_end_user_max_budget_usd` in `litegen.yaml`.
            effective_default_org_budget (Union['EffectiveBudget', None, Unset]): The budget of an organization the operator
                set no limits for: these
                settings', else `default_org_max_budget_usd` in `litegen.yaml`. Null
                when nothing holds one.
    """

    cache_entries: int
    effective_cache: "EffectiveCache"
    effective_circuit_breaker: "EffectiveBreaker"
    effective_cost_markup_percent: float
    effective_retries: "EffectiveRetries"
    effective_storage_access: "AccessSettings"
    effective_vendor_timeout_seconds: int
    limits: "GatewaySettingLimits"
    settings: "GatewaySettings"
    effective_default_end_user_budget: Union["EffectiveBudget", None, Unset] = UNSET
    effective_default_org_budget: Union["EffectiveBudget", None, Unset] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        from ..models.effective_budget import EffectiveBudget

        cache_entries = self.cache_entries

        effective_cache = self.effective_cache.to_dict()

        effective_circuit_breaker = self.effective_circuit_breaker.to_dict()

        effective_cost_markup_percent = self.effective_cost_markup_percent

        effective_retries = self.effective_retries.to_dict()

        effective_storage_access = self.effective_storage_access.to_dict()

        effective_vendor_timeout_seconds = self.effective_vendor_timeout_seconds

        limits = self.limits.to_dict()

        settings = self.settings.to_dict()

        effective_default_end_user_budget: Union[Dict[str, Any], None, Unset]
        if isinstance(self.effective_default_end_user_budget, Unset):
            effective_default_end_user_budget = UNSET
        elif isinstance(self.effective_default_end_user_budget, EffectiveBudget):
            effective_default_end_user_budget = (
                self.effective_default_end_user_budget.to_dict()
            )
        else:
            effective_default_end_user_budget = self.effective_default_end_user_budget

        effective_default_org_budget: Union[Dict[str, Any], None, Unset]
        if isinstance(self.effective_default_org_budget, Unset):
            effective_default_org_budget = UNSET
        elif isinstance(self.effective_default_org_budget, EffectiveBudget):
            effective_default_org_budget = self.effective_default_org_budget.to_dict()
        else:
            effective_default_org_budget = self.effective_default_org_budget

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "cache_entries": cache_entries,
                "effective_cache": effective_cache,
                "effective_circuit_breaker": effective_circuit_breaker,
                "effective_cost_markup_percent": effective_cost_markup_percent,
                "effective_retries": effective_retries,
                "effective_storage_access": effective_storage_access,
                "effective_vendor_timeout_seconds": effective_vendor_timeout_seconds,
                "limits": limits,
                "settings": settings,
            }
        )
        if effective_default_end_user_budget is not UNSET:
            field_dict["effective_default_end_user_budget"] = (
                effective_default_end_user_budget
            )
        if effective_default_org_budget is not UNSET:
            field_dict["effective_default_org_budget"] = effective_default_org_budget

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.access_settings import AccessSettings
        from ..models.effective_breaker import EffectiveBreaker
        from ..models.effective_budget import EffectiveBudget
        from ..models.effective_cache import EffectiveCache
        from ..models.effective_retries import EffectiveRetries
        from ..models.gateway_setting_limits import GatewaySettingLimits
        from ..models.gateway_settings import GatewaySettings

        d = src_dict.copy()
        cache_entries = d.pop("cache_entries")

        effective_cache = EffectiveCache.from_dict(d.pop("effective_cache"))

        effective_circuit_breaker = EffectiveBreaker.from_dict(
            d.pop("effective_circuit_breaker")
        )

        effective_cost_markup_percent = d.pop("effective_cost_markup_percent")

        effective_retries = EffectiveRetries.from_dict(d.pop("effective_retries"))

        effective_storage_access = AccessSettings.from_dict(
            d.pop("effective_storage_access")
        )

        effective_vendor_timeout_seconds = d.pop("effective_vendor_timeout_seconds")

        limits = GatewaySettingLimits.from_dict(d.pop("limits"))

        settings = GatewaySettings.from_dict(d.pop("settings"))

        def _parse_effective_default_end_user_budget(
            data: object,
        ) -> Union["EffectiveBudget", None, Unset]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                effective_default_end_user_budget_type_1 = EffectiveBudget.from_dict(
                    data
                )

                return effective_default_end_user_budget_type_1
            except:  # noqa: E722
                pass
            return cast(Union["EffectiveBudget", None, Unset], data)

        effective_default_end_user_budget = _parse_effective_default_end_user_budget(
            d.pop("effective_default_end_user_budget", UNSET)
        )

        def _parse_effective_default_org_budget(
            data: object,
        ) -> Union["EffectiveBudget", None, Unset]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                effective_default_org_budget_type_1 = EffectiveBudget.from_dict(data)

                return effective_default_org_budget_type_1
            except:  # noqa: E722
                pass
            return cast(Union["EffectiveBudget", None, Unset], data)

        effective_default_org_budget = _parse_effective_default_org_budget(
            d.pop("effective_default_org_budget", UNSET)
        )

        gateway_settings_view = cls(
            cache_entries=cache_entries,
            effective_cache=effective_cache,
            effective_circuit_breaker=effective_circuit_breaker,
            effective_cost_markup_percent=effective_cost_markup_percent,
            effective_retries=effective_retries,
            effective_storage_access=effective_storage_access,
            effective_vendor_timeout_seconds=effective_vendor_timeout_seconds,
            limits=limits,
            settings=settings,
            effective_default_end_user_budget=effective_default_end_user_budget,
            effective_default_org_budget=effective_default_org_budget,
        )

        gateway_settings_view.additional_properties = d
        return gateway_settings_view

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

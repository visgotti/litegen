from typing import TYPE_CHECKING, Any, Dict, List, Type, TypeVar, Union, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

if TYPE_CHECKING:
    from ..models.price_rule import PriceRule


T = TypeVar("T", bound="ModelPricing")


@_attrs_define
class ModelPricing:
    """
    Attributes:
        base_cost_usd (float): Base cost per image/video in USD.
        default_seconds (Union[None, Unset, float]): How many seconds of video `base_cost_usd` is for: what a request
            that
            names no length gets. Absent where every length costs the same, and on
            an edit that is as long as its source.
        markup_percent (Union[None, Unset, float]): What the gateway adds to its vendors' prices, which the others here
            are,
            in percent: a request is quoted and charged its price times
            `1 + markup_percent / 100`. Absent where nothing is added.
        usd_per_second (Union[None, Unset, float]): A video model that costs so much a second: what a second costs, at
            the
            model's defaults, so that `usd_per_second` times `default_seconds` is
            `base_cost_usd`. On an edit that is as long as its source, a second of
            the source. Absent where the price doesn't follow the length evenly, or
            at all.
        variable_pricing (Union[Unset, List['PriceRule']]): How the price follows the request: ordered rules over a
            running
            price that starts at `base_cost_usd` (see `PriceRule`).
    """

    base_cost_usd: float
    default_seconds: Union[None, Unset, float] = UNSET
    markup_percent: Union[None, Unset, float] = UNSET
    usd_per_second: Union[None, Unset, float] = UNSET
    variable_pricing: Union[Unset, List["PriceRule"]] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        base_cost_usd = self.base_cost_usd

        default_seconds: Union[None, Unset, float]
        if isinstance(self.default_seconds, Unset):
            default_seconds = UNSET
        else:
            default_seconds = self.default_seconds

        markup_percent: Union[None, Unset, float]
        if isinstance(self.markup_percent, Unset):
            markup_percent = UNSET
        else:
            markup_percent = self.markup_percent

        usd_per_second: Union[None, Unset, float]
        if isinstance(self.usd_per_second, Unset):
            usd_per_second = UNSET
        else:
            usd_per_second = self.usd_per_second

        variable_pricing: Union[Unset, List[Dict[str, Any]]] = UNSET
        if not isinstance(self.variable_pricing, Unset):
            variable_pricing = []
            for variable_pricing_item_data in self.variable_pricing:
                variable_pricing_item = variable_pricing_item_data.to_dict()
                variable_pricing.append(variable_pricing_item)

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "base_cost_usd": base_cost_usd,
            }
        )
        if default_seconds is not UNSET:
            field_dict["default_seconds"] = default_seconds
        if markup_percent is not UNSET:
            field_dict["markup_percent"] = markup_percent
        if usd_per_second is not UNSET:
            field_dict["usd_per_second"] = usd_per_second
        if variable_pricing is not UNSET:
            field_dict["variable_pricing"] = variable_pricing

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.price_rule import PriceRule

        d = src_dict.copy()
        base_cost_usd = d.pop("base_cost_usd")

        def _parse_default_seconds(data: object) -> Union[None, Unset, float]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, float], data)

        default_seconds = _parse_default_seconds(d.pop("default_seconds", UNSET))

        def _parse_markup_percent(data: object) -> Union[None, Unset, float]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, float], data)

        markup_percent = _parse_markup_percent(d.pop("markup_percent", UNSET))

        def _parse_usd_per_second(data: object) -> Union[None, Unset, float]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, float], data)

        usd_per_second = _parse_usd_per_second(d.pop("usd_per_second", UNSET))

        variable_pricing = []
        _variable_pricing = d.pop("variable_pricing", UNSET)
        for variable_pricing_item_data in _variable_pricing or []:
            variable_pricing_item = PriceRule.from_dict(variable_pricing_item_data)

            variable_pricing.append(variable_pricing_item)

        model_pricing = cls(
            base_cost_usd=base_cost_usd,
            default_seconds=default_seconds,
            markup_percent=markup_percent,
            usd_per_second=usd_per_second,
            variable_pricing=variable_pricing,
        )

        model_pricing.additional_properties = d
        return model_pricing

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

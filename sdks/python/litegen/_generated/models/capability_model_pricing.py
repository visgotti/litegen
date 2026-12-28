from typing import TYPE_CHECKING, Any, Dict, List, Type, TypeVar, Union, cast

from attrs import define as _attrs_define

from ..types import UNSET, Unset

if TYPE_CHECKING:
    from ..models.price_rule import PriceRule


T = TypeVar("T", bound="CapabilityModelPricing")


@_attrs_define
class CapabilityModelPricing:
    """
    Attributes:
        base_cost_usd (float): The vendor's price for the model's default request.
        markup_percent (Union[None, Unset, float]): What the gateway adds to the vendor's price, in percent: a request
            is
            quoted and charged its price times `1 + markup_percent / 100`. Absent
            where nothing is added. `GET /v1/models/{id}` says it. It is a setting
            of the gateway's, not of a model: a catalog row that has it is refused,
            and the admin API reads and ignores it.
        variable_pricing (Union[Unset, List['PriceRule']]): How the price follows the request: rules applied in
            order to a running price that starts at `base_cost_usd`. The quote,
            the quota reservation and the charge all come from them.
    """

    base_cost_usd: float
    markup_percent: Union[None, Unset, float] = UNSET
    variable_pricing: Union[Unset, List["PriceRule"]] = UNSET

    def to_dict(self) -> Dict[str, Any]:
        base_cost_usd = self.base_cost_usd

        markup_percent: Union[None, Unset, float]
        if isinstance(self.markup_percent, Unset):
            markup_percent = UNSET
        else:
            markup_percent = self.markup_percent

        variable_pricing: Union[Unset, List[Dict[str, Any]]] = UNSET
        if not isinstance(self.variable_pricing, Unset):
            variable_pricing = []
            for variable_pricing_item_data in self.variable_pricing:
                variable_pricing_item = variable_pricing_item_data.to_dict()
                variable_pricing.append(variable_pricing_item)

        field_dict: Dict[str, Any] = {}
        field_dict.update(
            {
                "base_cost_usd": base_cost_usd,
            }
        )
        if markup_percent is not UNSET:
            field_dict["markup_percent"] = markup_percent
        if variable_pricing is not UNSET:
            field_dict["variable_pricing"] = variable_pricing

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.price_rule import PriceRule

        d = src_dict.copy()
        base_cost_usd = d.pop("base_cost_usd")

        def _parse_markup_percent(data: object) -> Union[None, Unset, float]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, float], data)

        markup_percent = _parse_markup_percent(d.pop("markup_percent", UNSET))

        variable_pricing = []
        _variable_pricing = d.pop("variable_pricing", UNSET)
        for variable_pricing_item_data in _variable_pricing or []:
            variable_pricing_item = PriceRule.from_dict(variable_pricing_item_data)

            variable_pricing.append(variable_pricing_item)

        capability_model_pricing = cls(
            base_cost_usd=base_cost_usd,
            markup_percent=markup_percent,
            variable_pricing=variable_pricing,
        )

        return capability_model_pricing

from typing import Any, Dict, List, Type, TypeVar, Union, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

T = TypeVar("T", bound="RouteDeployment")


@_attrs_define
class RouteDeployment:
    """One provider a route can send a request to.

    Attributes:
        provider (str):
        max_retries (Union[Unset, int]): How many times it is asked again after a failure that may pass, 0 to 100.
        model (Union[None, Unset, str]): The model it runs, one of this provider's (`fal/gpt-image-2.6-flare` for
            a route of `openai/gpt-image-2.6-flare`): a request is held to that
            model's params and costs its price. Left out, it runs the model that was asked for when
            that is its own or in its `model_mapping`, else its model of the same
            name.
        rpm_limit (Union[Unset, int]): Requests a minute it is sent, retries included, over every replica that
            shares a Redis. Past it the next deployment serves. 0 is no limit.
        timeout_seconds (Union[Unset, int]): How long it has to answer, 1 to 86400 seconds.
        weight (Union[Unset, int]): Its share of the requests under `weighted_round_robin`, 1 to 10000.
    """

    provider: str
    max_retries: Union[Unset, int] = UNSET
    model: Union[None, Unset, str] = UNSET
    rpm_limit: Union[Unset, int] = UNSET
    timeout_seconds: Union[Unset, int] = UNSET
    weight: Union[Unset, int] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        provider = self.provider

        max_retries = self.max_retries

        model: Union[None, Unset, str]
        if isinstance(self.model, Unset):
            model = UNSET
        else:
            model = self.model

        rpm_limit = self.rpm_limit

        timeout_seconds = self.timeout_seconds

        weight = self.weight

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "provider": provider,
            }
        )
        if max_retries is not UNSET:
            field_dict["max_retries"] = max_retries
        if model is not UNSET:
            field_dict["model"] = model
        if rpm_limit is not UNSET:
            field_dict["rpm_limit"] = rpm_limit
        if timeout_seconds is not UNSET:
            field_dict["timeout_seconds"] = timeout_seconds
        if weight is not UNSET:
            field_dict["weight"] = weight

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        d = src_dict.copy()
        provider = d.pop("provider")

        max_retries = d.pop("max_retries", UNSET)

        def _parse_model(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        model = _parse_model(d.pop("model", UNSET))

        rpm_limit = d.pop("rpm_limit", UNSET)

        timeout_seconds = d.pop("timeout_seconds", UNSET)

        weight = d.pop("weight", UNSET)

        route_deployment = cls(
            provider=provider,
            max_retries=max_retries,
            model=model,
            rpm_limit=rpm_limit,
            timeout_seconds=timeout_seconds,
            weight=weight,
        )

        route_deployment.additional_properties = d
        return route_deployment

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

from typing import Any, Dict, List, Type, TypeVar, Union, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field

T = TypeVar("T", bound="OpenCircuit")


@_attrs_define
class OpenCircuit:
    """What is left alone for a while because it kept failing (its circuit breaker
    is open), in `GET /health`.

        Attributes:
            for_seconds (int): How long it stays so.
            model (Union[None, str]): The model that is sent nothing there. Null: every one, for requests on
                the gateway's own key; an organization's own goes on being served.
            provider (str):
    """

    for_seconds: int
    model: Union[None, str]
    provider: str
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        for_seconds = self.for_seconds

        model: Union[None, str]
        model = self.model

        provider = self.provider

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "for_seconds": for_seconds,
                "model": model,
                "provider": provider,
            }
        )

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        d = src_dict.copy()
        for_seconds = d.pop("for_seconds")

        def _parse_model(data: object) -> Union[None, str]:
            if data is None:
                return data
            return cast(Union[None, str], data)

        model = _parse_model(d.pop("model"))

        provider = d.pop("provider")

        open_circuit = cls(
            for_seconds=for_seconds,
            model=model,
            provider=provider,
        )

        open_circuit.additional_properties = d
        return open_circuit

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

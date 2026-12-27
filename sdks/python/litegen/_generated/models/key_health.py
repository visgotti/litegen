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

from ..models.key_verdict import KeyVerdict

if TYPE_CHECKING:
    from ..models.key_left_alone import KeyLeftAlone


T = TypeVar("T", bound="KeyHealth")


@_attrs_define
class KeyHealth:
    """One of the gateway's keys at a provider, in `GET /health`.

    Attributes:
        key (KeyVerdict): What a vendor said about a key.
        left_alone (Union['KeyLeftAlone', None]): Null, unless requests go out on the provider's other keys for now,
            since
            the vendor turned one down on this.
        message (str):
        name (str): Its label, or `…` and its last four characters.
        no_credit (bool): The vendor takes it, and its account can't pay.
    """

    key: KeyVerdict
    left_alone: Union["KeyLeftAlone", None]
    message: str
    name: str
    no_credit: bool
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        from ..models.key_left_alone import KeyLeftAlone

        key = self.key.value

        left_alone: Union[Dict[str, Any], None]
        if isinstance(self.left_alone, KeyLeftAlone):
            left_alone = self.left_alone.to_dict()
        else:
            left_alone = self.left_alone

        message = self.message

        name = self.name

        no_credit = self.no_credit

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "key": key,
                "left_alone": left_alone,
                "message": message,
                "name": name,
                "no_credit": no_credit,
            }
        )

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.key_left_alone import KeyLeftAlone

        d = src_dict.copy()
        key = KeyVerdict(d.pop("key"))

        def _parse_left_alone(data: object) -> Union["KeyLeftAlone", None]:
            if data is None:
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                left_alone_type_1 = KeyLeftAlone.from_dict(data)

                return left_alone_type_1
            except:  # noqa: E722
                pass
            return cast(Union["KeyLeftAlone", None], data)

        left_alone = _parse_left_alone(d.pop("left_alone"))

        message = d.pop("message")

        name = d.pop("name")

        no_credit = d.pop("no_credit")

        key_health = cls(
            key=key,
            left_alone=left_alone,
            message=message,
            name=name,
            no_credit=no_credit,
        )

        key_health.additional_properties = d
        return key_health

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

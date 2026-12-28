import datetime
from typing import TYPE_CHECKING, Any, Dict, List, Type, TypeVar, Union, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field
from dateutil.parser import isoparse

from ..models.key_verdict import KeyVerdict
from ..models.keys_of import KeysOf
from ..models.media_type import MediaType
from ..types import UNSET, Unset

if TYPE_CHECKING:
    from ..models.key_health import KeyHealth
    from ..models.recent_requests import RecentRequests


T = TypeVar("T", bound="ProviderHealth")


@_attrs_define
class ProviderHealth:
    """
    Attributes:
        healthy (bool): Whether the vendor takes one of these keys, on an account that can
            pay. It says nothing of any one model: see `circuits` and `recent`.
        key (KeyVerdict): What a vendor said about a key.
        keys (List['KeyHealth']): Each of these keys at the provider.
        modality (MediaType):
        no_credit (bool): The vendor takes the key, and its account can't pay: nothing is made on
            it until somebody tops it up. The vendor says so when it is asked, or
            said so to a request in the last minutes.
        provider (str):
        recent (Union['RecentRequests', None]): What came of the last minutes' requests that this provider was to serve
            in this modality. Null when the request log can't be read.
        whose (KeysOf): Whose vendor keys an entry of `GET /health` is about.
        last_checked (Union[None, Unset, datetime.datetime]):
        latency_ms (Union[None, Unset, int]): How long the vendor took to answer the check.
        message (Union[None, Unset, str]):
    """

    healthy: bool
    key: KeyVerdict
    keys: List["KeyHealth"]
    modality: MediaType
    no_credit: bool
    provider: str
    recent: Union["RecentRequests", None]
    whose: KeysOf
    last_checked: Union[None, Unset, datetime.datetime] = UNSET
    latency_ms: Union[None, Unset, int] = UNSET
    message: Union[None, Unset, str] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        from ..models.recent_requests import RecentRequests

        healthy = self.healthy

        key = self.key.value

        keys = []
        for keys_item_data in self.keys:
            keys_item = keys_item_data.to_dict()
            keys.append(keys_item)

        modality = self.modality.value

        no_credit = self.no_credit

        provider = self.provider

        recent: Union[Dict[str, Any], None]
        if isinstance(self.recent, RecentRequests):
            recent = self.recent.to_dict()
        else:
            recent = self.recent

        whose = self.whose.value

        last_checked: Union[None, Unset, str]
        if isinstance(self.last_checked, Unset):
            last_checked = UNSET
        elif isinstance(self.last_checked, datetime.datetime):
            last_checked = self.last_checked.isoformat()
        else:
            last_checked = self.last_checked

        latency_ms: Union[None, Unset, int]
        if isinstance(self.latency_ms, Unset):
            latency_ms = UNSET
        else:
            latency_ms = self.latency_ms

        message: Union[None, Unset, str]
        if isinstance(self.message, Unset):
            message = UNSET
        else:
            message = self.message

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "healthy": healthy,
                "key": key,
                "keys": keys,
                "modality": modality,
                "no_credit": no_credit,
                "provider": provider,
                "recent": recent,
                "whose": whose,
            }
        )
        if last_checked is not UNSET:
            field_dict["last_checked"] = last_checked
        if latency_ms is not UNSET:
            field_dict["latency_ms"] = latency_ms
        if message is not UNSET:
            field_dict["message"] = message

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.key_health import KeyHealth
        from ..models.recent_requests import RecentRequests

        d = src_dict.copy()
        healthy = d.pop("healthy")

        key = KeyVerdict(d.pop("key"))

        keys = []
        _keys = d.pop("keys")
        for keys_item_data in _keys:
            keys_item = KeyHealth.from_dict(keys_item_data)

            keys.append(keys_item)

        modality = MediaType(d.pop("modality"))

        no_credit = d.pop("no_credit")

        provider = d.pop("provider")

        def _parse_recent(data: object) -> Union["RecentRequests", None]:
            if data is None:
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                recent_type_1 = RecentRequests.from_dict(data)

                return recent_type_1
            except:  # noqa: E722
                pass
            return cast(Union["RecentRequests", None], data)

        recent = _parse_recent(d.pop("recent"))

        whose = KeysOf(d.pop("whose"))

        def _parse_last_checked(data: object) -> Union[None, Unset, datetime.datetime]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, str):
                    raise TypeError()
                last_checked_type_0 = isoparse(data)

                return last_checked_type_0
            except:  # noqa: E722
                pass
            return cast(Union[None, Unset, datetime.datetime], data)

        last_checked = _parse_last_checked(d.pop("last_checked", UNSET))

        def _parse_latency_ms(data: object) -> Union[None, Unset, int]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, int], data)

        latency_ms = _parse_latency_ms(d.pop("latency_ms", UNSET))

        def _parse_message(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        message = _parse_message(d.pop("message", UNSET))

        provider_health = cls(
            healthy=healthy,
            key=key,
            keys=keys,
            modality=modality,
            no_credit=no_credit,
            provider=provider,
            recent=recent,
            whose=whose,
            last_checked=last_checked,
            latency_ms=latency_ms,
            message=message,
        )

        provider_health.additional_properties = d
        return provider_health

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

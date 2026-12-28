import datetime
from typing import TYPE_CHECKING, Any, Dict, List, Type, TypeVar, Union, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field
from dateutil.parser import isoparse

from ..models.create_api_key_request_scopes_type_0_item import (
    CreateApiKeyRequestScopesType0Item,
)
from ..types import UNSET, Unset

if TYPE_CHECKING:
    from ..models.limits_input import LimitsInput


T = TypeVar("T", bound="CreateApiKeyRequest")


@_attrs_define
class CreateApiKeyRequest:
    """
    Attributes:
        name (str): A name to tell the key by.
        expires_at (Union[None, Unset, datetime.datetime]): When the key stops working. Left out, never.
        limits (Union['LimitsInput', None, Unset]): Limits the key has from its first request on, as `PUT
            /v1/keys/{id}/limits` takes them: a budget for a day or a month, the models
            it may use, how many requests at once. Limits that are refused make no key.
        rpm_limit (Union[None, Unset, int]): Requests-per-minute cap, at least 1 (`400 invalid_limits` for 0: to
            stop a key, block it); None = unlimited.
        scopes (Union[List[CreateApiKeyRequestScopesType0Item], Unset, str]): What the key may do: `["generate",
            "read"]`, or as text, `generate,read`, which it is when left out. `generate`: create generations, quote costs,
            and read the model catalog and the generations of the key's app, prompts included, so a `generate` key is an AI-
            only key. `read`: read the catalog, generations, request logs, stats, spend, limits and end users. `admin`:
            manage keys, budgets, end users and settings, and read the request logs, stats, spend and limits. A key gets
            only scopes its creator may grant, and reads what its creator may: made by a Member, their own generations and
            requests alone.
        token_quota (Union[None, Unset, float]): The most the key may spend in its whole life, in USD: once it has, it
            stops for good. For a budget that starts again, each month say, use
            `limits`. Left out, there is no such cap.
        webhook_url (Union[None, Unset, str]): Webhook URL for async callbacks; `""` or none sets no webhook.
    """

    name: str
    expires_at: Union[None, Unset, datetime.datetime] = UNSET
    limits: Union["LimitsInput", None, Unset] = UNSET
    rpm_limit: Union[None, Unset, int] = UNSET
    scopes: Union[List[CreateApiKeyRequestScopesType0Item], Unset, str] = UNSET
    token_quota: Union[None, Unset, float] = UNSET
    webhook_url: Union[None, Unset, str] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        from ..models.limits_input import LimitsInput

        name = self.name

        expires_at: Union[None, Unset, str]
        if isinstance(self.expires_at, Unset):
            expires_at = UNSET
        elif isinstance(self.expires_at, datetime.datetime):
            expires_at = self.expires_at.isoformat()
        else:
            expires_at = self.expires_at

        limits: Union[Dict[str, Any], None, Unset]
        if isinstance(self.limits, Unset):
            limits = UNSET
        elif isinstance(self.limits, LimitsInput):
            limits = self.limits.to_dict()
        else:
            limits = self.limits

        rpm_limit: Union[None, Unset, int]
        if isinstance(self.rpm_limit, Unset):
            rpm_limit = UNSET
        else:
            rpm_limit = self.rpm_limit

        scopes: Union[List[str], Unset, str]
        if isinstance(self.scopes, Unset):
            scopes = UNSET
        elif isinstance(self.scopes, list):
            scopes = []
            for scopes_type_0_item_data in self.scopes:
                scopes_type_0_item = scopes_type_0_item_data.value
                scopes.append(scopes_type_0_item)

        else:
            scopes = self.scopes

        token_quota: Union[None, Unset, float]
        if isinstance(self.token_quota, Unset):
            token_quota = UNSET
        else:
            token_quota = self.token_quota

        webhook_url: Union[None, Unset, str]
        if isinstance(self.webhook_url, Unset):
            webhook_url = UNSET
        else:
            webhook_url = self.webhook_url

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "name": name,
            }
        )
        if expires_at is not UNSET:
            field_dict["expires_at"] = expires_at
        if limits is not UNSET:
            field_dict["limits"] = limits
        if rpm_limit is not UNSET:
            field_dict["rpm_limit"] = rpm_limit
        if scopes is not UNSET:
            field_dict["scopes"] = scopes
        if token_quota is not UNSET:
            field_dict["token_quota"] = token_quota
        if webhook_url is not UNSET:
            field_dict["webhook_url"] = webhook_url

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.limits_input import LimitsInput

        d = src_dict.copy()
        name = d.pop("name")

        def _parse_expires_at(data: object) -> Union[None, Unset, datetime.datetime]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, str):
                    raise TypeError()
                expires_at_type_0 = isoparse(data)

                return expires_at_type_0
            except:  # noqa: E722
                pass
            return cast(Union[None, Unset, datetime.datetime], data)

        expires_at = _parse_expires_at(d.pop("expires_at", UNSET))

        def _parse_limits(data: object) -> Union["LimitsInput", None, Unset]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                limits_type_1 = LimitsInput.from_dict(data)

                return limits_type_1
            except:  # noqa: E722
                pass
            return cast(Union["LimitsInput", None, Unset], data)

        limits = _parse_limits(d.pop("limits", UNSET))

        def _parse_rpm_limit(data: object) -> Union[None, Unset, int]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, int], data)

        rpm_limit = _parse_rpm_limit(d.pop("rpm_limit", UNSET))

        def _parse_scopes(
            data: object,
        ) -> Union[List[CreateApiKeyRequestScopesType0Item], Unset, str]:
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, list):
                    raise TypeError()
                scopes_type_0 = []
                _scopes_type_0 = data
                for scopes_type_0_item_data in _scopes_type_0:
                    scopes_type_0_item = CreateApiKeyRequestScopesType0Item(
                        scopes_type_0_item_data
                    )

                    scopes_type_0.append(scopes_type_0_item)

                return scopes_type_0
            except:  # noqa: E722
                pass
            return cast(
                Union[List[CreateApiKeyRequestScopesType0Item], Unset, str], data
            )

        scopes = _parse_scopes(d.pop("scopes", UNSET))

        def _parse_token_quota(data: object) -> Union[None, Unset, float]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, float], data)

        token_quota = _parse_token_quota(d.pop("token_quota", UNSET))

        def _parse_webhook_url(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        webhook_url = _parse_webhook_url(d.pop("webhook_url", UNSET))

        create_api_key_request = cls(
            name=name,
            expires_at=expires_at,
            limits=limits,
            rpm_limit=rpm_limit,
            scopes=scopes,
            token_quota=token_quota,
            webhook_url=webhook_url,
        )

        create_api_key_request.additional_properties = d
        return create_api_key_request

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

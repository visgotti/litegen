import datetime
from typing import Any, Dict, List, Type, TypeVar, Union, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field
from dateutil.parser import isoparse

from ..models.update_api_key_request_scopes_type_0_item import (
    UpdateApiKeyRequestScopesType0Item,
)
from ..types import UNSET, Unset

T = TypeVar("T", bound="UpdateApiKeyRequest")


@_attrs_define
class UpdateApiKeyRequest:
    """Request body for PATCH /v1/keys/{id}, a JSON merge patch: a field left
    out stays as it is, `null` clears `token_quota`, `rpm_limit`,
    `webhook_url` and `expires_at`, and a value sets it. `name`, `scopes` and
    `is_active` can't be cleared: `null` leaves them as they are.

        Attributes:
            expires_at (Union[None, Unset, datetime.datetime]): When the key stops working; `null` removes the expiry (it
                never
                expires).
            is_active (Union[None, Unset, bool]): `false` blocks the key, `true` unblocks it, as `POST
                /v1/keys/{id}/block` and `POST /v1/keys/{id}/unblock` do: a revoked key stays off (`409
                key_revoked`), and you can't lift a block somebody else made on your
                own key (`403 blocked_by_another`), unless you are the organization's
                Owner.
            name (Union[None, Unset, str]): A name to tell the key by.
            rpm_limit (Union[None, Unset, int]): Requests-per-minute cap, at least 1 (`400 invalid_limits` for 0: to
                stop a key, block it); `null` removes it (no limit). Asking how a job is
                doing doesn't count: a key may do that ten times as often.
            scopes (Union[List[UpdateApiKeyRequestScopesType0Item], Unset, str]): Replace the key's scopes, as a list or as
                text, `generate,read`: the same values and the same check as on create (an unknown scope is a 400, one the
                caller may not grant a 403).
            token_quota (Union[None, Unset, float]): The most it may spend in its whole life, in USD: once it has, it stops
                for good. `null` takes that off. A budget that starts
                again, each month say, is in its limits (`PUT /v1/keys/{id}/limits`). What somebody else set of your own key,
                here and in
                `rpm_limit`, `expires_at` and `scopes`, you can only tighten (`403 limited_by_another`), unless you may write
                every key.
            webhook_url (Union[None, Unset, str]): The key's webhook URL, held to the same address rules as on create;
                `null` or `""` removes it (the key then shows `webhook_url: null`).
    """

    expires_at: Union[None, Unset, datetime.datetime] = UNSET
    is_active: Union[None, Unset, bool] = UNSET
    name: Union[None, Unset, str] = UNSET
    rpm_limit: Union[None, Unset, int] = UNSET
    scopes: Union[List[UpdateApiKeyRequestScopesType0Item], Unset, str] = UNSET
    token_quota: Union[None, Unset, float] = UNSET
    webhook_url: Union[None, Unset, str] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        expires_at: Union[None, Unset, str]
        if isinstance(self.expires_at, Unset):
            expires_at = UNSET
        elif isinstance(self.expires_at, datetime.datetime):
            expires_at = self.expires_at.isoformat()
        else:
            expires_at = self.expires_at

        is_active: Union[None, Unset, bool]
        if isinstance(self.is_active, Unset):
            is_active = UNSET
        else:
            is_active = self.is_active

        name: Union[None, Unset, str]
        if isinstance(self.name, Unset):
            name = UNSET
        else:
            name = self.name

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
        field_dict.update({})
        if expires_at is not UNSET:
            field_dict["expires_at"] = expires_at
        if is_active is not UNSET:
            field_dict["is_active"] = is_active
        if name is not UNSET:
            field_dict["name"] = name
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
        d = src_dict.copy()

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

        def _parse_is_active(data: object) -> Union[None, Unset, bool]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, bool], data)

        is_active = _parse_is_active(d.pop("is_active", UNSET))

        def _parse_name(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        name = _parse_name(d.pop("name", UNSET))

        def _parse_rpm_limit(data: object) -> Union[None, Unset, int]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, int], data)

        rpm_limit = _parse_rpm_limit(d.pop("rpm_limit", UNSET))

        def _parse_scopes(
            data: object,
        ) -> Union[List[UpdateApiKeyRequestScopesType0Item], Unset, str]:
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, list):
                    raise TypeError()
                scopes_type_0 = []
                _scopes_type_0 = data
                for scopes_type_0_item_data in _scopes_type_0:
                    scopes_type_0_item = UpdateApiKeyRequestScopesType0Item(
                        scopes_type_0_item_data
                    )

                    scopes_type_0.append(scopes_type_0_item)

                return scopes_type_0
            except:  # noqa: E722
                pass
            return cast(
                Union[List[UpdateApiKeyRequestScopesType0Item], Unset, str], data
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

        update_api_key_request = cls(
            expires_at=expires_at,
            is_active=is_active,
            name=name,
            rpm_limit=rpm_limit,
            scopes=scopes,
            token_quota=token_quota,
            webhook_url=webhook_url,
        )

        update_api_key_request.additional_properties = d
        return update_api_key_request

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

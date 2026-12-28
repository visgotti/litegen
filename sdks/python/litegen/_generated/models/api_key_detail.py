import datetime
from typing import TYPE_CHECKING, Any, Dict, List, Type, TypeVar, Union, cast
from uuid import UUID

from attrs import define as _attrs_define
from attrs import field as _attrs_field
from dateutil.parser import isoparse

from ..models.key_status import KeyStatus
from ..types import UNSET, Unset

if TYPE_CHECKING:
    from ..models.entity_limits import EntityLimits


T = TypeVar("T", bound="ApiKeyDetail")


@_attrs_define
class ApiKeyDetail:
    """Full key detail for GET /v1/keys/{id} and PATCH /v1/keys/{id} responses.

    Attributes:
        created_at (datetime.datetime):
        id (UUID):
        is_active (bool): False once it is blocked or revoked. `status` says which, and whether it has
            expired.
        key_prefix (str): How its secret begins, to tell it by.
        limits (Union['EntityLimits', None]): The limits set for it (`PUT /v1/keys/{id}/limits`), and what it has spent
            of their budget. Null: none. What its
            application, its organization and its owner may spend holds it too.
        name (str):
        scopes (str): What it may do, separated by commas, such as `generate,read`.
        status (KeyStatus): Whether an API key works, and why not.
        tokens_used (float): What it has spent since it was made, in USD.
        expires_at (Union[None, Unset, datetime.datetime]):
        revoked_at (Union[None, Unset, datetime.datetime]): When the key was revoked, which nothing undoes; `null` while
            it isn't.
        rpm_limit (Union[None, Unset, int]): How many requests a minute it may make. Null: no limit.
        token_quota (Union[None, Unset, float]): The most it may spend in its whole life, in USD, beside what `limits`
            say. Null: no such cap.
        webhook_url (Union[None, Unset, str]): Where litegen reports its finished jobs. Null: nowhere.
    """

    created_at: datetime.datetime
    id: UUID
    is_active: bool
    key_prefix: str
    limits: Union["EntityLimits", None]
    name: str
    scopes: str
    status: KeyStatus
    tokens_used: float
    expires_at: Union[None, Unset, datetime.datetime] = UNSET
    revoked_at: Union[None, Unset, datetime.datetime] = UNSET
    rpm_limit: Union[None, Unset, int] = UNSET
    token_quota: Union[None, Unset, float] = UNSET
    webhook_url: Union[None, Unset, str] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        from ..models.entity_limits import EntityLimits

        created_at = self.created_at.isoformat()

        id = str(self.id)

        is_active = self.is_active

        key_prefix = self.key_prefix

        limits: Union[Dict[str, Any], None]
        if isinstance(self.limits, EntityLimits):
            limits = self.limits.to_dict()
        else:
            limits = self.limits

        name = self.name

        scopes = self.scopes

        status = self.status.value

        tokens_used = self.tokens_used

        expires_at: Union[None, Unset, str]
        if isinstance(self.expires_at, Unset):
            expires_at = UNSET
        elif isinstance(self.expires_at, datetime.datetime):
            expires_at = self.expires_at.isoformat()
        else:
            expires_at = self.expires_at

        revoked_at: Union[None, Unset, str]
        if isinstance(self.revoked_at, Unset):
            revoked_at = UNSET
        elif isinstance(self.revoked_at, datetime.datetime):
            revoked_at = self.revoked_at.isoformat()
        else:
            revoked_at = self.revoked_at

        rpm_limit: Union[None, Unset, int]
        if isinstance(self.rpm_limit, Unset):
            rpm_limit = UNSET
        else:
            rpm_limit = self.rpm_limit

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
                "created_at": created_at,
                "id": id,
                "is_active": is_active,
                "key_prefix": key_prefix,
                "limits": limits,
                "name": name,
                "scopes": scopes,
                "status": status,
                "tokens_used": tokens_used,
            }
        )
        if expires_at is not UNSET:
            field_dict["expires_at"] = expires_at
        if revoked_at is not UNSET:
            field_dict["revoked_at"] = revoked_at
        if rpm_limit is not UNSET:
            field_dict["rpm_limit"] = rpm_limit
        if token_quota is not UNSET:
            field_dict["token_quota"] = token_quota
        if webhook_url is not UNSET:
            field_dict["webhook_url"] = webhook_url

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.entity_limits import EntityLimits

        d = src_dict.copy()
        created_at = isoparse(d.pop("created_at"))

        id = UUID(d.pop("id"))

        is_active = d.pop("is_active")

        key_prefix = d.pop("key_prefix")

        def _parse_limits(data: object) -> Union["EntityLimits", None]:
            if data is None:
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                limits_type_1 = EntityLimits.from_dict(data)

                return limits_type_1
            except:  # noqa: E722
                pass
            return cast(Union["EntityLimits", None], data)

        limits = _parse_limits(d.pop("limits"))

        name = d.pop("name")

        scopes = d.pop("scopes")

        status = KeyStatus(d.pop("status"))

        tokens_used = d.pop("tokens_used")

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

        def _parse_revoked_at(data: object) -> Union[None, Unset, datetime.datetime]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, str):
                    raise TypeError()
                revoked_at_type_0 = isoparse(data)

                return revoked_at_type_0
            except:  # noqa: E722
                pass
            return cast(Union[None, Unset, datetime.datetime], data)

        revoked_at = _parse_revoked_at(d.pop("revoked_at", UNSET))

        def _parse_rpm_limit(data: object) -> Union[None, Unset, int]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, int], data)

        rpm_limit = _parse_rpm_limit(d.pop("rpm_limit", UNSET))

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

        api_key_detail = cls(
            created_at=created_at,
            id=id,
            is_active=is_active,
            key_prefix=key_prefix,
            limits=limits,
            name=name,
            scopes=scopes,
            status=status,
            tokens_used=tokens_used,
            expires_at=expires_at,
            revoked_at=revoked_at,
            rpm_limit=rpm_limit,
            token_quota=token_quota,
            webhook_url=webhook_url,
        )

        api_key_detail.additional_properties = d
        return api_key_detail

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

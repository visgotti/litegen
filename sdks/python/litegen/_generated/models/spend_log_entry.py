import datetime
from typing import Any, Dict, List, Type, TypeVar, Union, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field
from dateutil.parser import isoparse

from ..types import UNSET, Unset

T = TypeVar("T", bound="SpendLogEntry")


@_attrs_define
class SpendLogEntry:
    """One request in the spend log, with its attribution.

    Attributes:
        app_name (Union[None, str]): The application's name. Null when the caller may not read it.
        cache_hit (bool): Whether this request was answered from the cache (an image's
            `X-Litegen-Cache: hit`): the hit has a row of its own, at what it was
            charged. False on every other row, older rows included.
        cost_usd (float): What it was charged.
        created_at (datetime.datetime):
        error (Union[None, str]): Why it failed, at most 2 KB of it: `GET /v1/logs/{id}` has it all. Null
            for a request that didn't, and for one whose log the caller may not read:
            a Member, a Viewer and a key that acts for one read their own.
        id (str):
        key_name (Union[None, str]): The key's name. Null when there is no such key any more, or when the
            caller may not read it (`GET /v1/keys`).
        latency_ms (int): How long the caller waited for the result: for a video or a 3D model, until
            the job was done.
        media_type (str):
        model (str):
        org_name (Union[None, str]): The organization's name.
        provider (str):
        status (str):
        tags (List[str]): Its tags (`X-Litegen-Tags`).
        user_email (Union[None, str]): The person's e-mail address. Null when they are no member any more, or
            when the caller may not read the members.
        app_id (Union[None, Unset, str]):
        end_user (Union[None, Unset, str]): The end user it was for (`X-Litegen-End-User`), if it named one.
        key_id (Union[None, Unset, str]): The API key it was made with. Null when it was made signed in, or with the
            master key.
        org_id (Union[None, Unset, str]):
        user_id (Union[None, Unset, str]): The person who made it: signed in, or whose key it was.
    """

    app_name: Union[None, str]
    cache_hit: bool
    cost_usd: float
    created_at: datetime.datetime
    error: Union[None, str]
    id: str
    key_name: Union[None, str]
    latency_ms: int
    media_type: str
    model: str
    org_name: Union[None, str]
    provider: str
    status: str
    tags: List[str]
    user_email: Union[None, str]
    app_id: Union[None, Unset, str] = UNSET
    end_user: Union[None, Unset, str] = UNSET
    key_id: Union[None, Unset, str] = UNSET
    org_id: Union[None, Unset, str] = UNSET
    user_id: Union[None, Unset, str] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        app_name: Union[None, str]
        app_name = self.app_name

        cache_hit = self.cache_hit

        cost_usd = self.cost_usd

        created_at = self.created_at.isoformat()

        error: Union[None, str]
        error = self.error

        id = self.id

        key_name: Union[None, str]
        key_name = self.key_name

        latency_ms = self.latency_ms

        media_type = self.media_type

        model = self.model

        org_name: Union[None, str]
        org_name = self.org_name

        provider = self.provider

        status = self.status

        tags = self.tags

        user_email: Union[None, str]
        user_email = self.user_email

        app_id: Union[None, Unset, str]
        if isinstance(self.app_id, Unset):
            app_id = UNSET
        else:
            app_id = self.app_id

        end_user: Union[None, Unset, str]
        if isinstance(self.end_user, Unset):
            end_user = UNSET
        else:
            end_user = self.end_user

        key_id: Union[None, Unset, str]
        if isinstance(self.key_id, Unset):
            key_id = UNSET
        else:
            key_id = self.key_id

        org_id: Union[None, Unset, str]
        if isinstance(self.org_id, Unset):
            org_id = UNSET
        else:
            org_id = self.org_id

        user_id: Union[None, Unset, str]
        if isinstance(self.user_id, Unset):
            user_id = UNSET
        else:
            user_id = self.user_id

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "app_name": app_name,
                "cache_hit": cache_hit,
                "cost_usd": cost_usd,
                "created_at": created_at,
                "error": error,
                "id": id,
                "key_name": key_name,
                "latency_ms": latency_ms,
                "media_type": media_type,
                "model": model,
                "org_name": org_name,
                "provider": provider,
                "status": status,
                "tags": tags,
                "user_email": user_email,
            }
        )
        if app_id is not UNSET:
            field_dict["app_id"] = app_id
        if end_user is not UNSET:
            field_dict["end_user"] = end_user
        if key_id is not UNSET:
            field_dict["key_id"] = key_id
        if org_id is not UNSET:
            field_dict["org_id"] = org_id
        if user_id is not UNSET:
            field_dict["user_id"] = user_id

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        d = src_dict.copy()

        def _parse_app_name(data: object) -> Union[None, str]:
            if data is None:
                return data
            return cast(Union[None, str], data)

        app_name = _parse_app_name(d.pop("app_name"))

        cache_hit = d.pop("cache_hit")

        cost_usd = d.pop("cost_usd")

        created_at = isoparse(d.pop("created_at"))

        def _parse_error(data: object) -> Union[None, str]:
            if data is None:
                return data
            return cast(Union[None, str], data)

        error = _parse_error(d.pop("error"))

        id = d.pop("id")

        def _parse_key_name(data: object) -> Union[None, str]:
            if data is None:
                return data
            return cast(Union[None, str], data)

        key_name = _parse_key_name(d.pop("key_name"))

        latency_ms = d.pop("latency_ms")

        media_type = d.pop("media_type")

        model = d.pop("model")

        def _parse_org_name(data: object) -> Union[None, str]:
            if data is None:
                return data
            return cast(Union[None, str], data)

        org_name = _parse_org_name(d.pop("org_name"))

        provider = d.pop("provider")

        status = d.pop("status")

        tags = cast(List[str], d.pop("tags"))

        def _parse_user_email(data: object) -> Union[None, str]:
            if data is None:
                return data
            return cast(Union[None, str], data)

        user_email = _parse_user_email(d.pop("user_email"))

        def _parse_app_id(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        app_id = _parse_app_id(d.pop("app_id", UNSET))

        def _parse_end_user(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        end_user = _parse_end_user(d.pop("end_user", UNSET))

        def _parse_key_id(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        key_id = _parse_key_id(d.pop("key_id", UNSET))

        def _parse_org_id(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        org_id = _parse_org_id(d.pop("org_id", UNSET))

        def _parse_user_id(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        user_id = _parse_user_id(d.pop("user_id", UNSET))

        spend_log_entry = cls(
            app_name=app_name,
            cache_hit=cache_hit,
            cost_usd=cost_usd,
            created_at=created_at,
            error=error,
            id=id,
            key_name=key_name,
            latency_ms=latency_ms,
            media_type=media_type,
            model=model,
            org_name=org_name,
            provider=provider,
            status=status,
            tags=tags,
            user_email=user_email,
            app_id=app_id,
            end_user=end_user,
            key_id=key_id,
            org_id=org_id,
            user_id=user_id,
        )

        spend_log_entry.additional_properties = d
        return spend_log_entry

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

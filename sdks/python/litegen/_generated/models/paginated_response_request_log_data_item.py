import datetime
from typing import Any, Dict, List, Type, TypeVar, Union, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field
from dateutil.parser import isoparse

from ..models.generation_status import GenerationStatus
from ..models.media_type import MediaType
from ..types import UNSET, Unset

T = TypeVar("T", bound="PaginatedResponseRequestLogDataItem")


@_attrs_define
class PaginatedResponseRequestLogDataItem:
    """
    Attributes:
        cache_hit (bool): Whether this request was answered from the cache (an image's
            `X-Litegen-Cache: hit`): the hit has a row of its own, at what it was
            charged. False on every other row, older rows included.
        cost_usd (float): What it was charged.
        created_at (datetime.datetime):
        end_user (Union[None, str]): The end user it was for (`X-Litegen-End-User`), if it named one.
        id (str):
        key_id (Union[None, str]): The API key it was made with. Null when it was made signed in, or with
            the master key.
        key_name (Union[None, str]): That key's name. Null when there is no such key any more, or when the
            caller may not read it (`GET /v1/keys`).
        latency_ms (int): How long the caller waited for the result: for a video or a 3D model, until
            the job was done.
        media_type (MediaType):
        model (str):
        provider (str):
        status (GenerationStatus):
        tags (List[str]): Its tags (`X-Litegen-Tags`).
        user_email (Union[None, str]): That person's e-mail address. Null when they are no member any more, or
            when the caller may not read the members.
        user_id (Union[None, str]): The person who made it: signed in, or whose key it was. Null for the
            master key, and for a key that belongs to its organization.
        error (Union[None, Unset, str]): Why it failed.
        left_out (Union[Unset, List[str]]): In a list, what isn't in this row because it is over 16 KiB, or found no
            room on a page that brings 4 MiB of such texts: `error` or `metadata`.
            `GET /v1/logs/{id}` has it. Absent when nothing was left out.
        metadata (Union[Unset, Any]):
    """

    cache_hit: bool
    cost_usd: float
    created_at: datetime.datetime
    end_user: Union[None, str]
    id: str
    key_id: Union[None, str]
    key_name: Union[None, str]
    latency_ms: int
    media_type: MediaType
    model: str
    provider: str
    status: GenerationStatus
    tags: List[str]
    user_email: Union[None, str]
    user_id: Union[None, str]
    error: Union[None, Unset, str] = UNSET
    left_out: Union[Unset, List[str]] = UNSET
    metadata: Union[Unset, Any] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        cache_hit = self.cache_hit

        cost_usd = self.cost_usd

        created_at = self.created_at.isoformat()

        end_user: Union[None, str]
        end_user = self.end_user

        id = self.id

        key_id: Union[None, str]
        key_id = self.key_id

        key_name: Union[None, str]
        key_name = self.key_name

        latency_ms = self.latency_ms

        media_type = self.media_type.value

        model = self.model

        provider = self.provider

        status = self.status.value

        tags = self.tags

        user_email: Union[None, str]
        user_email = self.user_email

        user_id: Union[None, str]
        user_id = self.user_id

        error: Union[None, Unset, str]
        if isinstance(self.error, Unset):
            error = UNSET
        else:
            error = self.error

        left_out: Union[Unset, List[str]] = UNSET
        if not isinstance(self.left_out, Unset):
            left_out = self.left_out

        metadata = self.metadata

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "cache_hit": cache_hit,
                "cost_usd": cost_usd,
                "created_at": created_at,
                "end_user": end_user,
                "id": id,
                "key_id": key_id,
                "key_name": key_name,
                "latency_ms": latency_ms,
                "media_type": media_type,
                "model": model,
                "provider": provider,
                "status": status,
                "tags": tags,
                "user_email": user_email,
                "user_id": user_id,
            }
        )
        if error is not UNSET:
            field_dict["error"] = error
        if left_out is not UNSET:
            field_dict["left_out"] = left_out
        if metadata is not UNSET:
            field_dict["metadata"] = metadata

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        d = src_dict.copy()
        cache_hit = d.pop("cache_hit")

        cost_usd = d.pop("cost_usd")

        created_at = isoparse(d.pop("created_at"))

        def _parse_end_user(data: object) -> Union[None, str]:
            if data is None:
                return data
            return cast(Union[None, str], data)

        end_user = _parse_end_user(d.pop("end_user"))

        id = d.pop("id")

        def _parse_key_id(data: object) -> Union[None, str]:
            if data is None:
                return data
            return cast(Union[None, str], data)

        key_id = _parse_key_id(d.pop("key_id"))

        def _parse_key_name(data: object) -> Union[None, str]:
            if data is None:
                return data
            return cast(Union[None, str], data)

        key_name = _parse_key_name(d.pop("key_name"))

        latency_ms = d.pop("latency_ms")

        media_type = MediaType(d.pop("media_type"))

        model = d.pop("model")

        provider = d.pop("provider")

        status = GenerationStatus(d.pop("status"))

        tags = cast(List[str], d.pop("tags"))

        def _parse_user_email(data: object) -> Union[None, str]:
            if data is None:
                return data
            return cast(Union[None, str], data)

        user_email = _parse_user_email(d.pop("user_email"))

        def _parse_user_id(data: object) -> Union[None, str]:
            if data is None:
                return data
            return cast(Union[None, str], data)

        user_id = _parse_user_id(d.pop("user_id"))

        def _parse_error(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        error = _parse_error(d.pop("error", UNSET))

        left_out = cast(List[str], d.pop("left_out", UNSET))

        metadata = d.pop("metadata", UNSET)

        paginated_response_request_log_data_item = cls(
            cache_hit=cache_hit,
            cost_usd=cost_usd,
            created_at=created_at,
            end_user=end_user,
            id=id,
            key_id=key_id,
            key_name=key_name,
            latency_ms=latency_ms,
            media_type=media_type,
            model=model,
            provider=provider,
            status=status,
            tags=tags,
            user_email=user_email,
            user_id=user_id,
            error=error,
            left_out=left_out,
            metadata=metadata,
        )

        paginated_response_request_log_data_item.additional_properties = d
        return paginated_response_request_log_data_item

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

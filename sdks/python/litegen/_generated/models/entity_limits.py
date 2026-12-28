import datetime
from typing import Any, Dict, List, Type, TypeVar, Union, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field
from dateutil.parser import isoparse

from ..models.entity_type import EntityType
from ..types import UNSET, Unset

T = TypeVar("T", bound="EntityLimits")


@_attrs_define
class EntityLimits:
    """Budget and access limits for one key, org, app, org member or end user, or
    what the gateway's operator lets an org use (`org_cap`).

    `spend_usd` is the spend inside the current budget window. With a
    `budget_duration` the window resets (spend back to 0) at `budget_reset_at`;
    without one the budget is a lifetime cap.

        Attributes:
            created_at (datetime.datetime):
            entity_id (str): Its id: an end user's is the name that the requests give it.
            entity_type (EntityType): Whose limits a row holds. `org_cap` is what the gateway's operator lets an
                organization use: its people can read it, and only the operator can change
                it (`/v1/admin/orgs/{id}/limits`). Its budget counts only what runs on the
                gateway's own vendor keys.
            spend_usd (float): Spend inside the current window, including in-flight reservations.
            updated_at (datetime.datetime):
            allowed_models (Union[List[str], None, Unset]): Model ids this principal may generate with. None = no
                restriction.
            budget_duration (Union[None, Unset, str]): Window length: `30s`, `30m`, `12h`, `30d`, `1w` or `1mo`. None =
                never resets.
            budget_reset_at (Union[None, Unset, datetime.datetime]): When the current window ends and `spend_usd` resets.
            entity_name (Union[None, Unset, str]): In a list, whom this row holds, by name: the key's, the application's or
                the organization's, the member's e-mail address, or the end user's alias,
                or else its id. Absent where there is nobody by that id any more, and
                where the caller may not read the name.
            follows_default (Union[Unset, bool]): Whether nobody set these limits: the budget is the gateway's default for
                an organization (`org_cap`) or an end user, and changes with it, while
                the spend stays. Setting limits of its own ends that.
            hard_budget_alerted_at (Union[None, Unset, datetime.datetime]): When the hard budget was found spent in the
                current window, if it was.
            left_out (Union[Unset, List[str]]): In a list, what isn't in this row, or not all of it, because it is large
                (these limits by themselves have it): `metadata` over 16 KiB, or for which
                a page of 4 MiB had no room, a `budget_duration` over 256 characters, which
                is cut, or `allowed_models` over 64 KiB, which then reads `[]`. Absent when
                nothing was left out.
            max_budget_usd (Union[None, Unset, float]): Hard cap in USD for the current window. Requests that would exceed
                it
                are refused with 402 `budget_exceeded`. Once it is used up, or has too
                little left for a request, a `budget.hard_limit_reached` audit entry says
                so and the gateway's alert webhook is told, once per window. A request
                that costs more than all of it is refused without. None = unlimited.
            max_parallel_requests (Union[None, Unset, int]): Concurrent in-flight generation cap. None = unlimited.
            metadata (Union[Unset, Any]): Free-form JSON object for the caller's own bookkeeping.
            org_id (Union[None, Unset, str]): Owning org (None only for keys minted with no tenant).
            rpm_limit (Union[None, Unset, int]): Requests-per-minute cap. None = unlimited.
            soft_budget_alerted_at (Union[None, Unset, datetime.datetime]): When the soft budget was crossed in the current
                window, if it was.
            soft_budget_usd (Union[None, Unset, float]): Alert threshold in USD. Crossing it records a
                `budget.soft_limit_reached`
                audit entry and fires the gateway's alert webhook once per window.
    """

    created_at: datetime.datetime
    entity_id: str
    entity_type: EntityType
    spend_usd: float
    updated_at: datetime.datetime
    allowed_models: Union[List[str], None, Unset] = UNSET
    budget_duration: Union[None, Unset, str] = UNSET
    budget_reset_at: Union[None, Unset, datetime.datetime] = UNSET
    entity_name: Union[None, Unset, str] = UNSET
    follows_default: Union[Unset, bool] = UNSET
    hard_budget_alerted_at: Union[None, Unset, datetime.datetime] = UNSET
    left_out: Union[Unset, List[str]] = UNSET
    max_budget_usd: Union[None, Unset, float] = UNSET
    max_parallel_requests: Union[None, Unset, int] = UNSET
    metadata: Union[Unset, Any] = UNSET
    org_id: Union[None, Unset, str] = UNSET
    rpm_limit: Union[None, Unset, int] = UNSET
    soft_budget_alerted_at: Union[None, Unset, datetime.datetime] = UNSET
    soft_budget_usd: Union[None, Unset, float] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        created_at = self.created_at.isoformat()

        entity_id = self.entity_id

        entity_type = self.entity_type.value

        spend_usd = self.spend_usd

        updated_at = self.updated_at.isoformat()

        allowed_models: Union[List[str], None, Unset]
        if isinstance(self.allowed_models, Unset):
            allowed_models = UNSET
        elif isinstance(self.allowed_models, list):
            allowed_models = self.allowed_models

        else:
            allowed_models = self.allowed_models

        budget_duration: Union[None, Unset, str]
        if isinstance(self.budget_duration, Unset):
            budget_duration = UNSET
        else:
            budget_duration = self.budget_duration

        budget_reset_at: Union[None, Unset, str]
        if isinstance(self.budget_reset_at, Unset):
            budget_reset_at = UNSET
        elif isinstance(self.budget_reset_at, datetime.datetime):
            budget_reset_at = self.budget_reset_at.isoformat()
        else:
            budget_reset_at = self.budget_reset_at

        entity_name: Union[None, Unset, str]
        if isinstance(self.entity_name, Unset):
            entity_name = UNSET
        else:
            entity_name = self.entity_name

        follows_default = self.follows_default

        hard_budget_alerted_at: Union[None, Unset, str]
        if isinstance(self.hard_budget_alerted_at, Unset):
            hard_budget_alerted_at = UNSET
        elif isinstance(self.hard_budget_alerted_at, datetime.datetime):
            hard_budget_alerted_at = self.hard_budget_alerted_at.isoformat()
        else:
            hard_budget_alerted_at = self.hard_budget_alerted_at

        left_out: Union[Unset, List[str]] = UNSET
        if not isinstance(self.left_out, Unset):
            left_out = self.left_out

        max_budget_usd: Union[None, Unset, float]
        if isinstance(self.max_budget_usd, Unset):
            max_budget_usd = UNSET
        else:
            max_budget_usd = self.max_budget_usd

        max_parallel_requests: Union[None, Unset, int]
        if isinstance(self.max_parallel_requests, Unset):
            max_parallel_requests = UNSET
        else:
            max_parallel_requests = self.max_parallel_requests

        metadata = self.metadata

        org_id: Union[None, Unset, str]
        if isinstance(self.org_id, Unset):
            org_id = UNSET
        else:
            org_id = self.org_id

        rpm_limit: Union[None, Unset, int]
        if isinstance(self.rpm_limit, Unset):
            rpm_limit = UNSET
        else:
            rpm_limit = self.rpm_limit

        soft_budget_alerted_at: Union[None, Unset, str]
        if isinstance(self.soft_budget_alerted_at, Unset):
            soft_budget_alerted_at = UNSET
        elif isinstance(self.soft_budget_alerted_at, datetime.datetime):
            soft_budget_alerted_at = self.soft_budget_alerted_at.isoformat()
        else:
            soft_budget_alerted_at = self.soft_budget_alerted_at

        soft_budget_usd: Union[None, Unset, float]
        if isinstance(self.soft_budget_usd, Unset):
            soft_budget_usd = UNSET
        else:
            soft_budget_usd = self.soft_budget_usd

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "created_at": created_at,
                "entity_id": entity_id,
                "entity_type": entity_type,
                "spend_usd": spend_usd,
                "updated_at": updated_at,
            }
        )
        if allowed_models is not UNSET:
            field_dict["allowed_models"] = allowed_models
        if budget_duration is not UNSET:
            field_dict["budget_duration"] = budget_duration
        if budget_reset_at is not UNSET:
            field_dict["budget_reset_at"] = budget_reset_at
        if entity_name is not UNSET:
            field_dict["entity_name"] = entity_name
        if follows_default is not UNSET:
            field_dict["follows_default"] = follows_default
        if hard_budget_alerted_at is not UNSET:
            field_dict["hard_budget_alerted_at"] = hard_budget_alerted_at
        if left_out is not UNSET:
            field_dict["left_out"] = left_out
        if max_budget_usd is not UNSET:
            field_dict["max_budget_usd"] = max_budget_usd
        if max_parallel_requests is not UNSET:
            field_dict["max_parallel_requests"] = max_parallel_requests
        if metadata is not UNSET:
            field_dict["metadata"] = metadata
        if org_id is not UNSET:
            field_dict["org_id"] = org_id
        if rpm_limit is not UNSET:
            field_dict["rpm_limit"] = rpm_limit
        if soft_budget_alerted_at is not UNSET:
            field_dict["soft_budget_alerted_at"] = soft_budget_alerted_at
        if soft_budget_usd is not UNSET:
            field_dict["soft_budget_usd"] = soft_budget_usd

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        d = src_dict.copy()
        created_at = isoparse(d.pop("created_at"))

        entity_id = d.pop("entity_id")

        entity_type = EntityType(d.pop("entity_type"))

        spend_usd = d.pop("spend_usd")

        updated_at = isoparse(d.pop("updated_at"))

        def _parse_allowed_models(data: object) -> Union[List[str], None, Unset]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, list):
                    raise TypeError()
                allowed_models_type_0 = cast(List[str], data)

                return allowed_models_type_0
            except:  # noqa: E722
                pass
            return cast(Union[List[str], None, Unset], data)

        allowed_models = _parse_allowed_models(d.pop("allowed_models", UNSET))

        def _parse_budget_duration(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        budget_duration = _parse_budget_duration(d.pop("budget_duration", UNSET))

        def _parse_budget_reset_at(
            data: object,
        ) -> Union[None, Unset, datetime.datetime]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, str):
                    raise TypeError()
                budget_reset_at_type_0 = isoparse(data)

                return budget_reset_at_type_0
            except:  # noqa: E722
                pass
            return cast(Union[None, Unset, datetime.datetime], data)

        budget_reset_at = _parse_budget_reset_at(d.pop("budget_reset_at", UNSET))

        def _parse_entity_name(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        entity_name = _parse_entity_name(d.pop("entity_name", UNSET))

        follows_default = d.pop("follows_default", UNSET)

        def _parse_hard_budget_alerted_at(
            data: object,
        ) -> Union[None, Unset, datetime.datetime]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, str):
                    raise TypeError()
                hard_budget_alerted_at_type_0 = isoparse(data)

                return hard_budget_alerted_at_type_0
            except:  # noqa: E722
                pass
            return cast(Union[None, Unset, datetime.datetime], data)

        hard_budget_alerted_at = _parse_hard_budget_alerted_at(
            d.pop("hard_budget_alerted_at", UNSET)
        )

        left_out = cast(List[str], d.pop("left_out", UNSET))

        def _parse_max_budget_usd(data: object) -> Union[None, Unset, float]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, float], data)

        max_budget_usd = _parse_max_budget_usd(d.pop("max_budget_usd", UNSET))

        def _parse_max_parallel_requests(data: object) -> Union[None, Unset, int]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, int], data)

        max_parallel_requests = _parse_max_parallel_requests(
            d.pop("max_parallel_requests", UNSET)
        )

        metadata = d.pop("metadata", UNSET)

        def _parse_org_id(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        org_id = _parse_org_id(d.pop("org_id", UNSET))

        def _parse_rpm_limit(data: object) -> Union[None, Unset, int]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, int], data)

        rpm_limit = _parse_rpm_limit(d.pop("rpm_limit", UNSET))

        def _parse_soft_budget_alerted_at(
            data: object,
        ) -> Union[None, Unset, datetime.datetime]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, str):
                    raise TypeError()
                soft_budget_alerted_at_type_0 = isoparse(data)

                return soft_budget_alerted_at_type_0
            except:  # noqa: E722
                pass
            return cast(Union[None, Unset, datetime.datetime], data)

        soft_budget_alerted_at = _parse_soft_budget_alerted_at(
            d.pop("soft_budget_alerted_at", UNSET)
        )

        def _parse_soft_budget_usd(data: object) -> Union[None, Unset, float]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, float], data)

        soft_budget_usd = _parse_soft_budget_usd(d.pop("soft_budget_usd", UNSET))

        entity_limits = cls(
            created_at=created_at,
            entity_id=entity_id,
            entity_type=entity_type,
            spend_usd=spend_usd,
            updated_at=updated_at,
            allowed_models=allowed_models,
            budget_duration=budget_duration,
            budget_reset_at=budget_reset_at,
            entity_name=entity_name,
            follows_default=follows_default,
            hard_budget_alerted_at=hard_budget_alerted_at,
            left_out=left_out,
            max_budget_usd=max_budget_usd,
            max_parallel_requests=max_parallel_requests,
            metadata=metadata,
            org_id=org_id,
            rpm_limit=rpm_limit,
            soft_budget_alerted_at=soft_budget_alerted_at,
            soft_budget_usd=soft_budget_usd,
        )

        entity_limits.additional_properties = d
        return entity_limits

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

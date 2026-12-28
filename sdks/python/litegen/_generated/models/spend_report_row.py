from typing import Any, Dict, List, Type, TypeVar, Union, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

T = TypeVar("T", bound="SpendReportRow")


@_attrs_define
class SpendReportRow:
    """One group of a spend report.

    Attributes:
        cost_usd (float):
        failed_requests (int):
        name (Union[None, str]): What the group is called, where `group` is an id: a key's, an
            application's or an organization's name, a person's e-mail address, or an
            end user's alias. Null when it has none or is gone, when the caller may
            not read it, and where `group` says it all.
        requests (int):
        deleted (Union[Unset, bool]): Whether these are the requests of applications that have been deleted, in
            a report by what nobody knows of those any more: `hour`, `app`, `key`,
            `user`, `end_user` or `tag`. `group` is null then. What such requests add
            up to stays, by day, model, provider, medium and status, and a report by
            one of those has them in its rows. Absent on every other row.
        group (Union[None, Unset, str]): The group value: an hour's start (`2026-10-01T14:00:00Z`) or a day
            (`2026-10-01`), both in UTC, a model id, a key id, and so on. Null for
            the requests that have none: by `key`, those made signed in or with the
            master key; by `user`, those of the master key and of keys that belong to
            their organization; by `end_user`, those that named none.
        org_id (Union[None, Unset, str]): Whose it is, in a report over every organization by `app`, `key`, `user`
            or `end_user`: the organization's id. Two organizations may have an end
            user of the same id, and then each has a row. Absent in any other report.
        org_name (Union[None, Unset, str]): That organization's name. Absent once it is gone.
    """

    cost_usd: float
    failed_requests: int
    name: Union[None, str]
    requests: int
    deleted: Union[Unset, bool] = UNSET
    group: Union[None, Unset, str] = UNSET
    org_id: Union[None, Unset, str] = UNSET
    org_name: Union[None, Unset, str] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        cost_usd = self.cost_usd

        failed_requests = self.failed_requests

        name: Union[None, str]
        name = self.name

        requests = self.requests

        deleted = self.deleted

        group: Union[None, Unset, str]
        if isinstance(self.group, Unset):
            group = UNSET
        else:
            group = self.group

        org_id: Union[None, Unset, str]
        if isinstance(self.org_id, Unset):
            org_id = UNSET
        else:
            org_id = self.org_id

        org_name: Union[None, Unset, str]
        if isinstance(self.org_name, Unset):
            org_name = UNSET
        else:
            org_name = self.org_name

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "cost_usd": cost_usd,
                "failed_requests": failed_requests,
                "name": name,
                "requests": requests,
            }
        )
        if deleted is not UNSET:
            field_dict["deleted"] = deleted
        if group is not UNSET:
            field_dict["group"] = group
        if org_id is not UNSET:
            field_dict["org_id"] = org_id
        if org_name is not UNSET:
            field_dict["org_name"] = org_name

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        d = src_dict.copy()
        cost_usd = d.pop("cost_usd")

        failed_requests = d.pop("failed_requests")

        def _parse_name(data: object) -> Union[None, str]:
            if data is None:
                return data
            return cast(Union[None, str], data)

        name = _parse_name(d.pop("name"))

        requests = d.pop("requests")

        deleted = d.pop("deleted", UNSET)

        def _parse_group(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        group = _parse_group(d.pop("group", UNSET))

        def _parse_org_id(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        org_id = _parse_org_id(d.pop("org_id", UNSET))

        def _parse_org_name(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        org_name = _parse_org_name(d.pop("org_name", UNSET))

        spend_report_row = cls(
            cost_usd=cost_usd,
            failed_requests=failed_requests,
            name=name,
            requests=requests,
            deleted=deleted,
            group=group,
            org_id=org_id,
            org_name=org_name,
        )

        spend_report_row.additional_properties = d
        return spend_report_row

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

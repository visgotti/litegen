import datetime
from typing import Any, Dict, List, Type, TypeVar, Union, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field
from dateutil.parser import isoparse

from ..types import UNSET, Unset

T = TypeVar("T", bound="ListedApplication")


@_attrs_define
class ListedApplication:
    """An application as a list has it.

    Attributes:
        created_at (datetime.datetime):
        id (str):
        name (str):
        org_id (str):
        slug (str):
        status (str):
        updated_at (datetime.datetime):
        left_out (Union[Unset, List[str]]): `name` or `slug`, where it has more than 256 characters: it is cut here,
            and ends in `…`. Absent when neither is.
    """

    created_at: datetime.datetime
    id: str
    name: str
    org_id: str
    slug: str
    status: str
    updated_at: datetime.datetime
    left_out: Union[Unset, List[str]] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        created_at = self.created_at.isoformat()

        id = self.id

        name = self.name

        org_id = self.org_id

        slug = self.slug

        status = self.status

        updated_at = self.updated_at.isoformat()

        left_out: Union[Unset, List[str]] = UNSET
        if not isinstance(self.left_out, Unset):
            left_out = self.left_out

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "created_at": created_at,
                "id": id,
                "name": name,
                "org_id": org_id,
                "slug": slug,
                "status": status,
                "updated_at": updated_at,
            }
        )
        if left_out is not UNSET:
            field_dict["left_out"] = left_out

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        d = src_dict.copy()
        created_at = isoparse(d.pop("created_at"))

        id = d.pop("id")

        name = d.pop("name")

        org_id = d.pop("org_id")

        slug = d.pop("slug")

        status = d.pop("status")

        updated_at = isoparse(d.pop("updated_at"))

        left_out = cast(List[str], d.pop("left_out", UNSET))

        listed_application = cls(
            created_at=created_at,
            id=id,
            name=name,
            org_id=org_id,
            slug=slug,
            status=status,
            updated_at=updated_at,
            left_out=left_out,
        )

        listed_application.additional_properties = d
        return listed_application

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

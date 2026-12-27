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

from ..types import UNSET, Unset

if TYPE_CHECKING:
    from ..models.suspension import Suspension


T = TypeVar("T", bound="OrgView")


@_attrs_define
class OrgView:
    """
    Attributes:
        id (str):
        name (str):
        plan (str):
        slug (str):
        status (str): `active`, or `suspended`.
        suspended (Union['Suspension', None, Unset]): Null unless the gateway's operator suspended it: then it reads
            what it
            has, and makes and changes nothing (403 `org_suspended`).
    """

    id: str
    name: str
    plan: str
    slug: str
    status: str
    suspended: Union["Suspension", None, Unset] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        from ..models.suspension import Suspension

        id = self.id

        name = self.name

        plan = self.plan

        slug = self.slug

        status = self.status

        suspended: Union[Dict[str, Any], None, Unset]
        if isinstance(self.suspended, Unset):
            suspended = UNSET
        elif isinstance(self.suspended, Suspension):
            suspended = self.suspended.to_dict()
        else:
            suspended = self.suspended

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "id": id,
                "name": name,
                "plan": plan,
                "slug": slug,
                "status": status,
            }
        )
        if suspended is not UNSET:
            field_dict["suspended"] = suspended

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.suspension import Suspension

        d = src_dict.copy()
        id = d.pop("id")

        name = d.pop("name")

        plan = d.pop("plan")

        slug = d.pop("slug")

        status = d.pop("status")

        def _parse_suspended(data: object) -> Union["Suspension", None, Unset]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                suspended_type_1 = Suspension.from_dict(data)

                return suspended_type_1
            except:  # noqa: E722
                pass
            return cast(Union["Suspension", None, Unset], data)

        suspended = _parse_suspended(d.pop("suspended", UNSET))

        org_view = cls(
            id=id,
            name=name,
            plan=plan,
            slug=slug,
            status=status,
            suspended=suspended,
        )

        org_view.additional_properties = d
        return org_view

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

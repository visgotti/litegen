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


T = TypeVar("T", bound="MeOrg")


@_attrs_define
class MeOrg:
    """One organization the person belongs to.

    Attributes:
        id (str):
        name (str):
        outranks (List[str]): The roles this person may act on here: change a member who has one,
            give one, remove a member who has one, or invite to one. An Owner:
            `admin`, `member` and `viewer`. An Admin: `member` and `viewer`.
            Anyone else, none.
        permissions (List[str]): The permissions this role holds acting in this organization, as the
            server checks them on every request (e.g. `org:write`,
            `generation:create`), for a client to offer only what will work. The
            deployment's own permissions (`system:config`, `cache:clear`,
            `user:read:any`, `user:write:any`, `user:delete:any`,
            `system:transfer_owner`) are listed only for the default org of a
            single-tenant deployment, and in hosted mode never. A sign-in through
            OAuth is also held to its scopes.
        role (str): The person's role in this organization: `owner`, `admin`, `member` or
            `viewer`.
        suspended (Union['Suspension', None, Unset]): Null unless the gateway's operator suspended this organization:
            then it
            reads what it has, and what would make or change something is refused
            (403 `org_suspended`), whatever `permissions` says.
    """

    id: str
    name: str
    outranks: List[str]
    permissions: List[str]
    role: str
    suspended: Union["Suspension", None, Unset] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        from ..models.suspension import Suspension

        id = self.id

        name = self.name

        outranks = self.outranks

        permissions = self.permissions

        role = self.role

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
                "outranks": outranks,
                "permissions": permissions,
                "role": role,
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

        outranks = cast(List[str], d.pop("outranks"))

        permissions = cast(List[str], d.pop("permissions"))

        role = d.pop("role")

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

        me_org = cls(
            id=id,
            name=name,
            outranks=outranks,
            permissions=permissions,
            role=role,
            suspended=suspended,
        )

        me_org.additional_properties = d
        return me_org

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

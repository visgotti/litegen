from typing import TYPE_CHECKING, Any, Dict, List, Type, TypeVar, Union, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

if TYPE_CHECKING:
    from ..models.entity_limits import EntityLimits
    from ..models.suspension import Suspension


T = TypeVar("T", bound="OrgCapView")


@_attrs_define
class OrgCapView:
    """An organization, and what the gateway's operator lets it use.

    Attributes:
        name (str):
        org_id (str):
        left_out (Union[Unset, List[str]]): `name`, when it has more than 256 characters and is cut here. Absent
            otherwise.
        limits (Union['EntityLimits', None, Unset]): The operator's limits for it: its own, or the gateway's default
            (`follows_default`). Null when nothing holds it.
        suspended (Union['Suspension', None, Unset]): Null unless you suspended it (`POST /v1/admin/orgs/{id}/suspend`).
    """

    name: str
    org_id: str
    left_out: Union[Unset, List[str]] = UNSET
    limits: Union["EntityLimits", None, Unset] = UNSET
    suspended: Union["Suspension", None, Unset] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        from ..models.entity_limits import EntityLimits
        from ..models.suspension import Suspension

        name = self.name

        org_id = self.org_id

        left_out: Union[Unset, List[str]] = UNSET
        if not isinstance(self.left_out, Unset):
            left_out = self.left_out

        limits: Union[Dict[str, Any], None, Unset]
        if isinstance(self.limits, Unset):
            limits = UNSET
        elif isinstance(self.limits, EntityLimits):
            limits = self.limits.to_dict()
        else:
            limits = self.limits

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
                "name": name,
                "org_id": org_id,
            }
        )
        if left_out is not UNSET:
            field_dict["left_out"] = left_out
        if limits is not UNSET:
            field_dict["limits"] = limits
        if suspended is not UNSET:
            field_dict["suspended"] = suspended

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.entity_limits import EntityLimits
        from ..models.suspension import Suspension

        d = src_dict.copy()
        name = d.pop("name")

        org_id = d.pop("org_id")

        left_out = cast(List[str], d.pop("left_out", UNSET))

        def _parse_limits(data: object) -> Union["EntityLimits", None, Unset]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                limits_type_1 = EntityLimits.from_dict(data)

                return limits_type_1
            except:  # noqa: E722
                pass
            return cast(Union["EntityLimits", None, Unset], data)

        limits = _parse_limits(d.pop("limits", UNSET))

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

        org_cap_view = cls(
            name=name,
            org_id=org_id,
            left_out=left_out,
            limits=limits,
            suspended=suspended,
        )

        org_cap_view.additional_properties = d
        return org_cap_view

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

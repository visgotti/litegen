from typing import TYPE_CHECKING, Any, Dict, List, Type, TypeVar

from attrs import define as _attrs_define
from attrs import field as _attrs_field

if TYPE_CHECKING:
    from ..models.org_view import OrgView
    from ..models.public_user import PublicUser


T = TypeVar("T", bound="SignupResponse")


@_attrs_define
class SignupResponse:
    """Who signed up, and the organization they own.

    Attributes:
        org (OrgView):
        user (PublicUser): Public user view returned from user management endpoints.
    """

    org: "OrgView"
    user: "PublicUser"
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        org = self.org.to_dict()

        user = self.user.to_dict()

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "org": org,
                "user": user,
            }
        )

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.org_view import OrgView
        from ..models.public_user import PublicUser

        d = src_dict.copy()
        org = OrgView.from_dict(d.pop("org"))

        user = PublicUser.from_dict(d.pop("user"))

        signup_response = cls(
            org=org,
            user=user,
        )

        signup_response.additional_properties = d
        return signup_response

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

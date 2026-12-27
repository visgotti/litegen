from typing import Any, Dict, List, Type, TypeVar

from attrs import define as _attrs_define
from attrs import field as _attrs_field

T = TypeVar("T", bound="ConnectionStart")


@_attrs_define
class ConnectionStart:
    """Where to send the browser to connect a provider.

    Attributes:
        authorize_url (str): The provider's page. It sends the browser back to `/account?connected=<provider>`, or to
            `/account?connect_error=<code>`: `access_denied`, `sign_in_expired`, `oauth_upstream_error`,
            `no_verified_email`,
            `email_mismatch` (the provider's address isn't the account's), `provider_in_use` (another account is connected
            to
            it), or `server_error`.
    """

    authorize_url: str
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        authorize_url = self.authorize_url

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "authorize_url": authorize_url,
            }
        )

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        d = src_dict.copy()
        authorize_url = d.pop("authorize_url")

        connection_start = cls(
            authorize_url=authorize_url,
        )

        connection_start.additional_properties = d
        return connection_start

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

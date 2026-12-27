from typing import Any, Dict, List, Type, TypeVar, Union, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..models.access_mode import AccessMode
from ..models.owner_scope import OwnerScope
from ..models.signed_links import SignedLinks
from ..types import UNSET, Unset

T = TypeVar("T", bound="AccessSettings")


@_attrs_define
class AccessSettings:
    """The stored-output settings in force.

    Attributes:
        keep_outputs (bool): Whether litegen keeps a copy of each output. `false`: answers carry
            the vendor's own link (video, 3D) or the image itself, and nothing is
            written.
        mode (AccessMode): How the URLs litegen hands out for stored files work.
        owner_scope (OwnerScope): Which API keys pass the owner check for a stored file.
        retention_days (int): Days after which kept files are deleted; 0 keeps them until deleted.
            0 too where nobody set a time: then `local_store_days` says what
            litegen's own disk does.
        signed_links (SignedLinks): Who signs a signed link.
        signed_url_ttl_seconds (int): How long a signed link works, in seconds.
        local_store_days (Union[None, Unset, int]): How many days litegen's own disk keeps a file while nobody set a
            `retention_days`: for the app, for the gateway or in `litegen.yaml`.
            Null once somebody did, which holds there as it does anywhere, and
            where litegen keeps files in a bucket.
    """

    keep_outputs: bool
    mode: AccessMode
    owner_scope: OwnerScope
    retention_days: int
    signed_links: SignedLinks
    signed_url_ttl_seconds: int
    local_store_days: Union[None, Unset, int] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        keep_outputs = self.keep_outputs

        mode = self.mode.value

        owner_scope = self.owner_scope.value

        retention_days = self.retention_days

        signed_links = self.signed_links.value

        signed_url_ttl_seconds = self.signed_url_ttl_seconds

        local_store_days: Union[None, Unset, int]
        if isinstance(self.local_store_days, Unset):
            local_store_days = UNSET
        else:
            local_store_days = self.local_store_days

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "keep_outputs": keep_outputs,
                "mode": mode,
                "owner_scope": owner_scope,
                "retention_days": retention_days,
                "signed_links": signed_links,
                "signed_url_ttl_seconds": signed_url_ttl_seconds,
            }
        )
        if local_store_days is not UNSET:
            field_dict["local_store_days"] = local_store_days

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        d = src_dict.copy()
        keep_outputs = d.pop("keep_outputs")

        mode = AccessMode(d.pop("mode"))

        owner_scope = OwnerScope(d.pop("owner_scope"))

        retention_days = d.pop("retention_days")

        signed_links = SignedLinks(d.pop("signed_links"))

        signed_url_ttl_seconds = d.pop("signed_url_ttl_seconds")

        def _parse_local_store_days(data: object) -> Union[None, Unset, int]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, int], data)

        local_store_days = _parse_local_store_days(d.pop("local_store_days", UNSET))

        access_settings = cls(
            keep_outputs=keep_outputs,
            mode=mode,
            owner_scope=owner_scope,
            retention_days=retention_days,
            signed_links=signed_links,
            signed_url_ttl_seconds=signed_url_ttl_seconds,
            local_store_days=local_store_days,
        )

        access_settings.additional_properties = d
        return access_settings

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

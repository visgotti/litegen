import datetime
from typing import Any, Dict, List, Type, TypeVar

from attrs import define as _attrs_define
from attrs import field as _attrs_field
from dateutil.parser import isoparse

T = TypeVar("T", bound="UploadLink")


@_attrs_define
class UploadLink:
    """A link that takes one file from your machine (`POST /v1/uploads`).

    Attributes:
        id (str): The upload's id: what a reference of `type` `upload` names once the
            file has been sent.
        max_bytes (int): The largest file it takes. An image may be at most 20 MiB.
        object_ (str): Always `upload`.
        upload_url (str): `PUT` the file here, raw: no JSON, base64 or multipart, and no
            `Authorization` header. The link is its own permission and takes one
            file. `curl -T photo.png "<upload_url>"` does it.
        upload_url_expires_at (datetime.datetime): When the link stops working: 15 minutes after it was made.
    """

    id: str
    max_bytes: int
    object_: str
    upload_url: str
    upload_url_expires_at: datetime.datetime
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        id = self.id

        max_bytes = self.max_bytes

        object_ = self.object_

        upload_url = self.upload_url

        upload_url_expires_at = self.upload_url_expires_at.isoformat()

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "id": id,
                "max_bytes": max_bytes,
                "object": object_,
                "upload_url": upload_url,
                "upload_url_expires_at": upload_url_expires_at,
            }
        )

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        d = src_dict.copy()
        id = d.pop("id")

        max_bytes = d.pop("max_bytes")

        object_ = d.pop("object")

        upload_url = d.pop("upload_url")

        upload_url_expires_at = isoparse(d.pop("upload_url_expires_at"))

        upload_link = cls(
            id=id,
            max_bytes=max_bytes,
            object_=object_,
            upload_url=upload_url,
            upload_url_expires_at=upload_url_expires_at,
        )

        upload_link.additional_properties = d
        return upload_link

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

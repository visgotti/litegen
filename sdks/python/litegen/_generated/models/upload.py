import datetime
from typing import TYPE_CHECKING, Any, Dict, List, Type, TypeVar, Union, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field
from dateutil.parser import isoparse

from ..models.upload_kind import UploadKind
from ..types import UNSET, Unset

if TYPE_CHECKING:
    from ..models.upload_reference import UploadReference


T = TypeVar("T", bound="Upload")


@_attrs_define
class Upload:
    """A file litegen received through an upload link.

    Attributes:
        expires_at (datetime.datetime): When litegen deletes the file: 24 hours after it arrived.
        id (str):
        kind (UploadKind): What an uploaded file is.
        object_ (str): Always `upload`.
        reference (UploadReference): How to name an upload as an input.
        size_bytes (int):
        content_type (Union[None, Unset, str]):
        format_ (Union[None, Unset, str]): Its container (`png`, `mp4`, `glb`, …) when litegen can tell. A mesh as
            text (`obj`, `stl`, `gltf`, `dae`) can't be told apart: name its
            `format` yourself where you use it.
        height (Union[None, Unset, int]): An image's height in pixels.
        width (Union[None, Unset, int]): An image's width in pixels. Absent for one that says no size, and where
            litegen was too busy to measure it: the upload is as good without.
    """

    expires_at: datetime.datetime
    id: str
    kind: UploadKind
    object_: str
    reference: "UploadReference"
    size_bytes: int
    content_type: Union[None, Unset, str] = UNSET
    format_: Union[None, Unset, str] = UNSET
    height: Union[None, Unset, int] = UNSET
    width: Union[None, Unset, int] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        expires_at = self.expires_at.isoformat()

        id = self.id

        kind = self.kind.value

        object_ = self.object_

        reference = self.reference.to_dict()

        size_bytes = self.size_bytes

        content_type: Union[None, Unset, str]
        if isinstance(self.content_type, Unset):
            content_type = UNSET
        else:
            content_type = self.content_type

        format_: Union[None, Unset, str]
        if isinstance(self.format_, Unset):
            format_ = UNSET
        else:
            format_ = self.format_

        height: Union[None, Unset, int]
        if isinstance(self.height, Unset):
            height = UNSET
        else:
            height = self.height

        width: Union[None, Unset, int]
        if isinstance(self.width, Unset):
            width = UNSET
        else:
            width = self.width

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "expires_at": expires_at,
                "id": id,
                "kind": kind,
                "object": object_,
                "reference": reference,
                "size_bytes": size_bytes,
            }
        )
        if content_type is not UNSET:
            field_dict["content_type"] = content_type
        if format_ is not UNSET:
            field_dict["format"] = format_
        if height is not UNSET:
            field_dict["height"] = height
        if width is not UNSET:
            field_dict["width"] = width

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.upload_reference import UploadReference

        d = src_dict.copy()
        expires_at = isoparse(d.pop("expires_at"))

        id = d.pop("id")

        kind = UploadKind(d.pop("kind"))

        object_ = d.pop("object")

        reference = UploadReference.from_dict(d.pop("reference"))

        size_bytes = d.pop("size_bytes")

        def _parse_content_type(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        content_type = _parse_content_type(d.pop("content_type", UNSET))

        def _parse_format_(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        format_ = _parse_format_(d.pop("format", UNSET))

        def _parse_height(data: object) -> Union[None, Unset, int]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, int], data)

        height = _parse_height(d.pop("height", UNSET))

        def _parse_width(data: object) -> Union[None, Unset, int]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, int], data)

        width = _parse_width(d.pop("width", UNSET))

        upload = cls(
            expires_at=expires_at,
            id=id,
            kind=kind,
            object_=object_,
            reference=reference,
            size_bytes=size_bytes,
            content_type=content_type,
            format_=format_,
            height=height,
            width=width,
        )

        upload.additional_properties = d
        return upload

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

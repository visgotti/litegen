from io import BytesIO
from typing import Any, Dict, List, Type, TypeVar, Union, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, File, FileJsonType, Unset

T = TypeVar("T", bound="ImageEditForm")


@_attrs_define
class ImageEditForm:
    """OpenAI's form for an edit. litegen's other image fields may stand beside these, each by its own name.

    Attributes:
        image (List[File]): The picture to edit: a PNG, a JPEG or a WebP. Several go as `image[]` each: the first is
            edited, and the model looks at the others.
        model (str): The model, by its id: one that edits a picture (`GET /v1/models?supports=image_to_image`).
        prompt (str): What to make of the picture.
        background (Union[None, Unset, str]): `transparent`, `opaque`, or `auto`.
        mask (Union[Unset, File]): Which part of the first picture to edit: a PNG of the same size that is transparent
            there. One in black and white, as `POST          /v1/images/generations` takes it, is refused.
        n (Union[None, Unset, int]): 1: litegen makes one picture a request.
        output_format (Union[None, Unset, str]): `png`, `webp` or `jpeg`, by the model.
        quality (Union[None, Unset, str]): How much work goes into the picture: one of the model's `params.quality`, or
            `auto`.
        response_format (Union[None, Unset, str]): What the answer holds of the picture: `url` or `b64_json`.
        size (Union[None, Unset, str]): Width and height in pixels, as `1024x1024`. `auto`, or none, leaves it to the
            model.
        user (Union[None, Unset, str]): Your own customer, as OpenAI has it. litegen keeps to budgets and blocks by the
            header `X-Litegen-End-User`.
    """

    image: List[File]
    model: str
    prompt: str
    background: Union[None, Unset, str] = UNSET
    mask: Union[Unset, File] = UNSET
    n: Union[None, Unset, int] = UNSET
    output_format: Union[None, Unset, str] = UNSET
    quality: Union[None, Unset, str] = UNSET
    response_format: Union[None, Unset, str] = UNSET
    size: Union[None, Unset, str] = UNSET
    user: Union[None, Unset, str] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        image = []
        for image_item_data in self.image:
            image_item = image_item_data.to_tuple()

            image.append(image_item)

        model = self.model

        prompt = self.prompt

        background: Union[None, Unset, str]
        if isinstance(self.background, Unset):
            background = UNSET
        else:
            background = self.background

        mask: Union[Unset, FileJsonType] = UNSET
        if not isinstance(self.mask, Unset):
            mask = self.mask.to_tuple()

        n: Union[None, Unset, int]
        if isinstance(self.n, Unset):
            n = UNSET
        else:
            n = self.n

        output_format: Union[None, Unset, str]
        if isinstance(self.output_format, Unset):
            output_format = UNSET
        else:
            output_format = self.output_format

        quality: Union[None, Unset, str]
        if isinstance(self.quality, Unset):
            quality = UNSET
        else:
            quality = self.quality

        response_format: Union[None, Unset, str]
        if isinstance(self.response_format, Unset):
            response_format = UNSET
        else:
            response_format = self.response_format

        size: Union[None, Unset, str]
        if isinstance(self.size, Unset):
            size = UNSET
        else:
            size = self.size

        user: Union[None, Unset, str]
        if isinstance(self.user, Unset):
            user = UNSET
        else:
            user = self.user

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "image": image,
                "model": model,
                "prompt": prompt,
            }
        )
        if background is not UNSET:
            field_dict["background"] = background
        if mask is not UNSET:
            field_dict["mask"] = mask
        if n is not UNSET:
            field_dict["n"] = n
        if output_format is not UNSET:
            field_dict["output_format"] = output_format
        if quality is not UNSET:
            field_dict["quality"] = quality
        if response_format is not UNSET:
            field_dict["response_format"] = response_format
        if size is not UNSET:
            field_dict["size"] = size
        if user is not UNSET:
            field_dict["user"] = user

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        d = src_dict.copy()
        image = []
        _image = d.pop("image")
        for image_item_data in _image:
            image_item = File(payload=BytesIO(image_item_data))

            image.append(image_item)

        model = d.pop("model")

        prompt = d.pop("prompt")

        def _parse_background(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        background = _parse_background(d.pop("background", UNSET))

        _mask = d.pop("mask", UNSET)
        mask: Union[Unset, File]
        if isinstance(_mask, Unset):
            mask = UNSET
        else:
            mask = File(payload=BytesIO(_mask))

        def _parse_n(data: object) -> Union[None, Unset, int]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, int], data)

        n = _parse_n(d.pop("n", UNSET))

        def _parse_output_format(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        output_format = _parse_output_format(d.pop("output_format", UNSET))

        def _parse_quality(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        quality = _parse_quality(d.pop("quality", UNSET))

        def _parse_response_format(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        response_format = _parse_response_format(d.pop("response_format", UNSET))

        def _parse_size(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        size = _parse_size(d.pop("size", UNSET))

        def _parse_user(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        user = _parse_user(d.pop("user", UNSET))

        image_edit_form = cls(
            image=image,
            model=model,
            prompt=prompt,
            background=background,
            mask=mask,
            n=n,
            output_format=output_format,
            quality=quality,
            response_format=response_format,
            size=size,
            user=user,
        )

        image_edit_form.additional_properties = d
        return image_edit_form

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

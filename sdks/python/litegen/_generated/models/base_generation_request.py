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
    from ..models.base_generation_request_metadata_type_0 import (
        BaseGenerationRequestMetadataType0,
    )
    from ..models.reference_image import ReferenceImage


T = TypeVar("T", bound="BaseGenerationRequest")


@_attrs_define
class BaseGenerationRequest:
    """
    Attributes:
        model (str): The model's id, as `GET /v1/models` lists it: `openai/gpt-image-2.6-flare`.
        extra (Union[Unset, Any]): Vendor fields with no canonical param, sent to the vendor as given:
            only the keys in the model's `extra_allowlist` (`GET /v1/models/{id}`),
            each of the type its `extra_params` entry gives, when it has one (a
            wrong value is refused in either mode, with `param: "extra.<key>"`).
            Strict mode refuses any other key (`extra_key_unsupported`); `strict:
            false` drops it and names it in `X-Litegen-Dropped-Params`. Where a
            job's result is sent or stored, and whether the vendor publishes it,
            are litegen's: it polls every job and fires your key's webhook. At most
            64 KiB as JSON.
        metadata (Union['BaseGenerationRequestMetadataType0', None, Unset]): Your own labels for the job: a map of
            string values,
            keys of letters, digits, `_`, `.` and `-`, at most 1 KB as JSON. Sent
            back as `metadata` on the answers to this request and its polls, kept on
            the generation as `metadata.request.metadata` (in `GET
            /v1/generations/{id}` and in the key's webhook), and filters
            `GET /v1/logs` and `GET /v1/stats` as `metadata.<key>=<value>`.
        n (Union[Unset, int]): One image, video or mesh per request: more than 1 is refused
            (`param_out_of_range`); send several requests for several. 0 is the
            same as 1.
        negative_prompt (Union[None, Unset, str]): What to keep out of the result, in words, on a model that takes it.
        prompt (Union[Unset, str]): What to make, in words. Whether a model needs a prompt is its
            `prompt.required` in `GET /v1/models/{id}`: one left out is the same as
            `""`, which an image-to-3D model with no prompt field (TRELLIS, Hunyuan3D
            v2) accepts and a text model answers with `prompt_required`.
        reference_images (Union[Unset, List['ReferenceImage']]): Images the model works from: one to edit, a mask, a
            style, the first
            frame of a clip. How many it takes, and in which roles, is its
            `ref_inputs` in `GET /v1/models/{id}`.
        seed (Union[None, Unset, int]): A number to start from, on a model that takes one: the same request with
            the same seed gives a like result.
        strict (Union[Unset, bool]): `true` (the default) refuses a field the request has no such name for,
            and a param the model does not take, with `param_unsupported`; `false`
            drops both and names them in `X-Litegen-Dropped-Params`. A field inside
            one of the request's objects is named by its path, such as
            `reference_images[0].weight`. A bad value for a param the model does
            take is refused either way. A top-level field the model passes through
            (its `extra_allowlist` in `GET /v1/models/{id}`, such as OpenAI's
            `user`) is sent on as if it were in `extra`, in both modes.
    """

    model: str
    extra: Union[Unset, Any] = UNSET
    metadata: Union["BaseGenerationRequestMetadataType0", None, Unset] = UNSET
    n: Union[Unset, int] = UNSET
    negative_prompt: Union[None, Unset, str] = UNSET
    prompt: Union[Unset, str] = UNSET
    reference_images: Union[Unset, List["ReferenceImage"]] = UNSET
    seed: Union[None, Unset, int] = UNSET
    strict: Union[Unset, bool] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        from ..models.base_generation_request_metadata_type_0 import (
            BaseGenerationRequestMetadataType0,
        )

        model = self.model

        extra = self.extra

        metadata: Union[Dict[str, Any], None, Unset]
        if isinstance(self.metadata, Unset):
            metadata = UNSET
        elif isinstance(self.metadata, BaseGenerationRequestMetadataType0):
            metadata = self.metadata.to_dict()
        else:
            metadata = self.metadata

        n = self.n

        negative_prompt: Union[None, Unset, str]
        if isinstance(self.negative_prompt, Unset):
            negative_prompt = UNSET
        else:
            negative_prompt = self.negative_prompt

        prompt = self.prompt

        reference_images: Union[Unset, List[Dict[str, Any]]] = UNSET
        if not isinstance(self.reference_images, Unset):
            reference_images = []
            for reference_images_item_data in self.reference_images:
                reference_images_item = reference_images_item_data.to_dict()
                reference_images.append(reference_images_item)

        seed: Union[None, Unset, int]
        if isinstance(self.seed, Unset):
            seed = UNSET
        else:
            seed = self.seed

        strict = self.strict

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "model": model,
            }
        )
        if extra is not UNSET:
            field_dict["extra"] = extra
        if metadata is not UNSET:
            field_dict["metadata"] = metadata
        if n is not UNSET:
            field_dict["n"] = n
        if negative_prompt is not UNSET:
            field_dict["negative_prompt"] = negative_prompt
        if prompt is not UNSET:
            field_dict["prompt"] = prompt
        if reference_images is not UNSET:
            field_dict["reference_images"] = reference_images
        if seed is not UNSET:
            field_dict["seed"] = seed
        if strict is not UNSET:
            field_dict["strict"] = strict

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.base_generation_request_metadata_type_0 import (
            BaseGenerationRequestMetadataType0,
        )
        from ..models.reference_image import ReferenceImage

        d = src_dict.copy()
        model = d.pop("model")

        extra = d.pop("extra", UNSET)

        def _parse_metadata(
            data: object,
        ) -> Union["BaseGenerationRequestMetadataType0", None, Unset]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                metadata_type_0 = BaseGenerationRequestMetadataType0.from_dict(data)

                return metadata_type_0
            except:  # noqa: E722
                pass
            return cast(Union["BaseGenerationRequestMetadataType0", None, Unset], data)

        metadata = _parse_metadata(d.pop("metadata", UNSET))

        n = d.pop("n", UNSET)

        def _parse_negative_prompt(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        negative_prompt = _parse_negative_prompt(d.pop("negative_prompt", UNSET))

        prompt = d.pop("prompt", UNSET)

        reference_images = []
        _reference_images = d.pop("reference_images", UNSET)
        for reference_images_item_data in _reference_images or []:
            reference_images_item = ReferenceImage.from_dict(reference_images_item_data)

            reference_images.append(reference_images_item)

        def _parse_seed(data: object) -> Union[None, Unset, int]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, int], data)

        seed = _parse_seed(d.pop("seed", UNSET))

        strict = d.pop("strict", UNSET)

        base_generation_request = cls(
            model=model,
            extra=extra,
            metadata=metadata,
            n=n,
            negative_prompt=negative_prompt,
            prompt=prompt,
            reference_images=reference_images,
            seed=seed,
            strict=strict,
        )

        base_generation_request.additional_properties = d
        return base_generation_request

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

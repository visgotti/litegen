import datetime
from typing import TYPE_CHECKING, Any, Dict, List, Type, TypeVar, Union, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field
from dateutil.parser import isoparse

from ..models.generation_status import GenerationStatus
from ..types import UNSET, Unset

if TYPE_CHECKING:
    from ..models.model_3d_asset import Model3DAsset
    from ..models.model_3d_generation_response_metadata_type_0 import (
        Model3DGenerationResponseMetadataType0,
    )
    from ..models.usage_info import UsageInfo


T = TypeVar("T", bound="Model3DGenerationResponse")


@_attrs_define
class Model3DGenerationResponse:
    """A 3D generation's state — both the submit response and every poll
    response, since 3D generation is always async. Mirrors
    `VideoGenerationResponse`, with `video_url` replaced by `assets`.

        Attributes:
            created (int): Unix seconds when the generation was submitted.
            id (str): `litegen-3d-…`. Poll it at `GET /v1/models3d/{id}`; it is also the
                generation's id under `/v1/generations`.
            model (str):
            progress (int): 0–100. Vendors that only report queue state (fal) move in coarse steps.
            provider (str):
            status (GenerationStatus):
            assets (Union[Unset, List['Model3DAsset']]): Populated on `completed`; omitted while in flight and on `failed`,
                so a
                failed generation never looks half-usable.
            error (Union[None, Unset, str]): Why the generation failed, when it did. Vendor failures carry the
                vendor's message, with its machine-readable type in parentheses when it
                sent one.
            files_deleted_at (Union[None, Unset, datetime.datetime]): When litegen deleted the files, so that no link to one
                opens any more
                (`files_deleted_reason` in `GET /v1/generations/{id}` says why). Absent
                while they are kept.
            files_kept_until (Union[None, Unset, datetime.datetime]): Until when litegen keeps the files: it deletes them
                after that. Absent
                where they stay until somebody deletes them, where it kept none, and once
                they are gone.
            metadata (Union['Model3DGenerationResponseMetadataType0', None, Unset]): The request's `metadata`, as sent.
            usage (Union['UsageInfo', None, Unset]): The cost charged: quoted at submit, and 0 once a failed or cancelled
                generation has been refunded.
    """

    created: int
    id: str
    model: str
    progress: int
    provider: str
    status: GenerationStatus
    assets: Union[Unset, List["Model3DAsset"]] = UNSET
    error: Union[None, Unset, str] = UNSET
    files_deleted_at: Union[None, Unset, datetime.datetime] = UNSET
    files_kept_until: Union[None, Unset, datetime.datetime] = UNSET
    metadata: Union["Model3DGenerationResponseMetadataType0", None, Unset] = UNSET
    usage: Union["UsageInfo", None, Unset] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        from ..models.model_3d_generation_response_metadata_type_0 import (
            Model3DGenerationResponseMetadataType0,
        )
        from ..models.usage_info import UsageInfo

        created = self.created

        id = self.id

        model = self.model

        progress = self.progress

        provider = self.provider

        status = self.status.value

        assets: Union[Unset, List[Dict[str, Any]]] = UNSET
        if not isinstance(self.assets, Unset):
            assets = []
            for assets_item_data in self.assets:
                assets_item = assets_item_data.to_dict()
                assets.append(assets_item)

        error: Union[None, Unset, str]
        if isinstance(self.error, Unset):
            error = UNSET
        else:
            error = self.error

        files_deleted_at: Union[None, Unset, str]
        if isinstance(self.files_deleted_at, Unset):
            files_deleted_at = UNSET
        elif isinstance(self.files_deleted_at, datetime.datetime):
            files_deleted_at = self.files_deleted_at.isoformat()
        else:
            files_deleted_at = self.files_deleted_at

        files_kept_until: Union[None, Unset, str]
        if isinstance(self.files_kept_until, Unset):
            files_kept_until = UNSET
        elif isinstance(self.files_kept_until, datetime.datetime):
            files_kept_until = self.files_kept_until.isoformat()
        else:
            files_kept_until = self.files_kept_until

        metadata: Union[Dict[str, Any], None, Unset]
        if isinstance(self.metadata, Unset):
            metadata = UNSET
        elif isinstance(self.metadata, Model3DGenerationResponseMetadataType0):
            metadata = self.metadata.to_dict()
        else:
            metadata = self.metadata

        usage: Union[Dict[str, Any], None, Unset]
        if isinstance(self.usage, Unset):
            usage = UNSET
        elif isinstance(self.usage, UsageInfo):
            usage = self.usage.to_dict()
        else:
            usage = self.usage

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "created": created,
                "id": id,
                "model": model,
                "progress": progress,
                "provider": provider,
                "status": status,
            }
        )
        if assets is not UNSET:
            field_dict["assets"] = assets
        if error is not UNSET:
            field_dict["error"] = error
        if files_deleted_at is not UNSET:
            field_dict["files_deleted_at"] = files_deleted_at
        if files_kept_until is not UNSET:
            field_dict["files_kept_until"] = files_kept_until
        if metadata is not UNSET:
            field_dict["metadata"] = metadata
        if usage is not UNSET:
            field_dict["usage"] = usage

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.model_3d_asset import Model3DAsset
        from ..models.model_3d_generation_response_metadata_type_0 import (
            Model3DGenerationResponseMetadataType0,
        )
        from ..models.usage_info import UsageInfo

        d = src_dict.copy()
        created = d.pop("created")

        id = d.pop("id")

        model = d.pop("model")

        progress = d.pop("progress")

        provider = d.pop("provider")

        status = GenerationStatus(d.pop("status"))

        assets = []
        _assets = d.pop("assets", UNSET)
        for assets_item_data in _assets or []:
            assets_item = Model3DAsset.from_dict(assets_item_data)

            assets.append(assets_item)

        def _parse_error(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        error = _parse_error(d.pop("error", UNSET))

        def _parse_files_deleted_at(
            data: object,
        ) -> Union[None, Unset, datetime.datetime]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, str):
                    raise TypeError()
                files_deleted_at_type_0 = isoparse(data)

                return files_deleted_at_type_0
            except:  # noqa: E722
                pass
            return cast(Union[None, Unset, datetime.datetime], data)

        files_deleted_at = _parse_files_deleted_at(d.pop("files_deleted_at", UNSET))

        def _parse_files_kept_until(
            data: object,
        ) -> Union[None, Unset, datetime.datetime]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, str):
                    raise TypeError()
                files_kept_until_type_0 = isoparse(data)

                return files_kept_until_type_0
            except:  # noqa: E722
                pass
            return cast(Union[None, Unset, datetime.datetime], data)

        files_kept_until = _parse_files_kept_until(d.pop("files_kept_until", UNSET))

        def _parse_metadata(
            data: object,
        ) -> Union["Model3DGenerationResponseMetadataType0", None, Unset]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                metadata_type_0 = Model3DGenerationResponseMetadataType0.from_dict(data)

                return metadata_type_0
            except:  # noqa: E722
                pass
            return cast(
                Union["Model3DGenerationResponseMetadataType0", None, Unset], data
            )

        metadata = _parse_metadata(d.pop("metadata", UNSET))

        def _parse_usage(data: object) -> Union["UsageInfo", None, Unset]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                usage_type_1 = UsageInfo.from_dict(data)

                return usage_type_1
            except:  # noqa: E722
                pass
            return cast(Union["UsageInfo", None, Unset], data)

        usage = _parse_usage(d.pop("usage", UNSET))

        model_3d_generation_response = cls(
            created=created,
            id=id,
            model=model,
            progress=progress,
            provider=provider,
            status=status,
            assets=assets,
            error=error,
            files_deleted_at=files_deleted_at,
            files_kept_until=files_kept_until,
            metadata=metadata,
            usage=usage,
        )

        model_3d_generation_response.additional_properties = d
        return model_3d_generation_response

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

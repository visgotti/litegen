import datetime
from typing import Any, Dict, List, Type, TypeVar, Union, cast
from uuid import UUID

from attrs import define as _attrs_define
from attrs import field as _attrs_field
from dateutil.parser import isoparse

from ..models.generation_status import GenerationStatus
from ..types import UNSET, Unset

T = TypeVar("T", bound="CancelledGeneration")


@_attrs_define
class CancelledGeneration:
    """`PATCH /v1/generations/{id}`'s answer: the cancelled generation as
    settled, and whether its vendor took the cancel.

        Attributes:
            cost_usd (float):
            created_at (datetime.datetime):
            id (str): Locally-minted ID (e.g. "litegen-vid-<uuid>").
            media_type (str):
            model (str):
            progress (int):
            provider (str):
            status (GenerationStatus):
            vendor_cancelled (bool): True when the vendor accepted the cancel, so a queued job will not run;
                false when it has no cancel, had already finished, or did not answer
                within 5 seconds. The job is `cancelled` and refunded either way; only
                what the gateway's operator lets the organization use (`org_cap`) goes on
                counting one that its vendor may still bill.
            app_id (Union[None, Unset, str]): Owning application. None for pre-tenancy / untenanted rows.
            completed_at (Union[None, Unset, datetime.datetime]):
            error_message (Union[None, Unset, str]):
            files_deleted_at (Union[None, Unset, datetime.datetime]): When litegen deleted this generation's kept files:
                `files_deleted_reason` says why. The record stays. Absent while they
                are kept.
            files_deleted_reason (Union[None, Unset, str]): Why they were deleted. `deleted`: on request. `retention`: after
                the
                `retention_days` somebody set, for the app, the gateway or in
                `litegen.yaml`. `local_store`: nobody set one, and litegen's own disk
                had kept them for its days (`local_store_days` in the app's access
                settings).
            files_kept_until (Union[None, Unset, datetime.datetime]): Until when litegen keeps this generation's files: the
                first of its hourly
                sweeps after that deletes them. That is the `retention_days` after
                `created_at` that somebody set for the app or the gateway, or in
                `litegen.yaml`, or where nobody did, the days litegen's own disk keeps a
                file (`local_store_days` in the app's access settings). Absent where they
                stay until somebody deletes them, where litegen kept none, and once they
                are gone (`files_deleted_at`).
            files_left (Union[None, Unset, int]): How many of its kept files litegen couldn't delete with the rest,
                because no store it uses now holds them: they are in a bucket the app
                has given up, say, and stay there. Absent when there were none.
            key_id (Union[None, UUID, Unset]): API key that submitted this generation; None when master key was used.
            left_out (Union[Unset, List[str]]): In a list, what isn't in this row because it is large:
                `metadata.request` (what was asked for) over 16 KiB, all of `metadata`
                when the rest of it is over 32 KiB, or `error_message`, `result_url` or
                `provider_job_id` over 16 KiB. Or it found no room on a page, which
                brings 4 MiB of them. Without `metadata` nobody can tell which files were
                kept, so `files_kept_until` is left out with it. `GET
                /v1/generations/{id}` has it all. Absent when nothing was left out.
            metadata (Union[Unset, Any]): What was asked for and what was made, as JSON: `request`, with your own labels in
                its `metadata`; `end_user`, whom it was
                for; `source`, the mesh it was made from; a clip's `segments`; `keep_outputs`, false where litegen kept no copy;
                and
                `assets`, its files.
            org_id (Union[None, Unset, str]): Owning tenant (organization). None for pre-tenancy / untenanted rows.
            provider_job_id (Union[None, Unset, str]): Provider-assigned job ID used for polling.
            result_url (Union[None, Unset, str]): Final result URL when completed.
    """

    cost_usd: float
    created_at: datetime.datetime
    id: str
    media_type: str
    model: str
    progress: int
    provider: str
    status: GenerationStatus
    vendor_cancelled: bool
    app_id: Union[None, Unset, str] = UNSET
    completed_at: Union[None, Unset, datetime.datetime] = UNSET
    error_message: Union[None, Unset, str] = UNSET
    files_deleted_at: Union[None, Unset, datetime.datetime] = UNSET
    files_deleted_reason: Union[None, Unset, str] = UNSET
    files_kept_until: Union[None, Unset, datetime.datetime] = UNSET
    files_left: Union[None, Unset, int] = UNSET
    key_id: Union[None, UUID, Unset] = UNSET
    left_out: Union[Unset, List[str]] = UNSET
    metadata: Union[Unset, Any] = UNSET
    org_id: Union[None, Unset, str] = UNSET
    provider_job_id: Union[None, Unset, str] = UNSET
    result_url: Union[None, Unset, str] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        cost_usd = self.cost_usd

        created_at = self.created_at.isoformat()

        id = self.id

        media_type = self.media_type

        model = self.model

        progress = self.progress

        provider = self.provider

        status = self.status.value

        vendor_cancelled = self.vendor_cancelled

        app_id: Union[None, Unset, str]
        if isinstance(self.app_id, Unset):
            app_id = UNSET
        else:
            app_id = self.app_id

        completed_at: Union[None, Unset, str]
        if isinstance(self.completed_at, Unset):
            completed_at = UNSET
        elif isinstance(self.completed_at, datetime.datetime):
            completed_at = self.completed_at.isoformat()
        else:
            completed_at = self.completed_at

        error_message: Union[None, Unset, str]
        if isinstance(self.error_message, Unset):
            error_message = UNSET
        else:
            error_message = self.error_message

        files_deleted_at: Union[None, Unset, str]
        if isinstance(self.files_deleted_at, Unset):
            files_deleted_at = UNSET
        elif isinstance(self.files_deleted_at, datetime.datetime):
            files_deleted_at = self.files_deleted_at.isoformat()
        else:
            files_deleted_at = self.files_deleted_at

        files_deleted_reason: Union[None, Unset, str]
        if isinstance(self.files_deleted_reason, Unset):
            files_deleted_reason = UNSET
        else:
            files_deleted_reason = self.files_deleted_reason

        files_kept_until: Union[None, Unset, str]
        if isinstance(self.files_kept_until, Unset):
            files_kept_until = UNSET
        elif isinstance(self.files_kept_until, datetime.datetime):
            files_kept_until = self.files_kept_until.isoformat()
        else:
            files_kept_until = self.files_kept_until

        files_left: Union[None, Unset, int]
        if isinstance(self.files_left, Unset):
            files_left = UNSET
        else:
            files_left = self.files_left

        key_id: Union[None, Unset, str]
        if isinstance(self.key_id, Unset):
            key_id = UNSET
        elif isinstance(self.key_id, UUID):
            key_id = str(self.key_id)
        else:
            key_id = self.key_id

        left_out: Union[Unset, List[str]] = UNSET
        if not isinstance(self.left_out, Unset):
            left_out = self.left_out

        metadata = self.metadata

        org_id: Union[None, Unset, str]
        if isinstance(self.org_id, Unset):
            org_id = UNSET
        else:
            org_id = self.org_id

        provider_job_id: Union[None, Unset, str]
        if isinstance(self.provider_job_id, Unset):
            provider_job_id = UNSET
        else:
            provider_job_id = self.provider_job_id

        result_url: Union[None, Unset, str]
        if isinstance(self.result_url, Unset):
            result_url = UNSET
        else:
            result_url = self.result_url

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "cost_usd": cost_usd,
                "created_at": created_at,
                "id": id,
                "media_type": media_type,
                "model": model,
                "progress": progress,
                "provider": provider,
                "status": status,
                "vendor_cancelled": vendor_cancelled,
            }
        )
        if app_id is not UNSET:
            field_dict["app_id"] = app_id
        if completed_at is not UNSET:
            field_dict["completed_at"] = completed_at
        if error_message is not UNSET:
            field_dict["error_message"] = error_message
        if files_deleted_at is not UNSET:
            field_dict["files_deleted_at"] = files_deleted_at
        if files_deleted_reason is not UNSET:
            field_dict["files_deleted_reason"] = files_deleted_reason
        if files_kept_until is not UNSET:
            field_dict["files_kept_until"] = files_kept_until
        if files_left is not UNSET:
            field_dict["files_left"] = files_left
        if key_id is not UNSET:
            field_dict["key_id"] = key_id
        if left_out is not UNSET:
            field_dict["left_out"] = left_out
        if metadata is not UNSET:
            field_dict["metadata"] = metadata
        if org_id is not UNSET:
            field_dict["org_id"] = org_id
        if provider_job_id is not UNSET:
            field_dict["provider_job_id"] = provider_job_id
        if result_url is not UNSET:
            field_dict["result_url"] = result_url

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        d = src_dict.copy()
        cost_usd = d.pop("cost_usd")

        created_at = isoparse(d.pop("created_at"))

        id = d.pop("id")

        media_type = d.pop("media_type")

        model = d.pop("model")

        progress = d.pop("progress")

        provider = d.pop("provider")

        status = GenerationStatus(d.pop("status"))

        vendor_cancelled = d.pop("vendor_cancelled")

        def _parse_app_id(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        app_id = _parse_app_id(d.pop("app_id", UNSET))

        def _parse_completed_at(data: object) -> Union[None, Unset, datetime.datetime]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, str):
                    raise TypeError()
                completed_at_type_0 = isoparse(data)

                return completed_at_type_0
            except:  # noqa: E722
                pass
            return cast(Union[None, Unset, datetime.datetime], data)

        completed_at = _parse_completed_at(d.pop("completed_at", UNSET))

        def _parse_error_message(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        error_message = _parse_error_message(d.pop("error_message", UNSET))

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

        def _parse_files_deleted_reason(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        files_deleted_reason = _parse_files_deleted_reason(
            d.pop("files_deleted_reason", UNSET)
        )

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

        def _parse_files_left(data: object) -> Union[None, Unset, int]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, int], data)

        files_left = _parse_files_left(d.pop("files_left", UNSET))

        def _parse_key_id(data: object) -> Union[None, UUID, Unset]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, str):
                    raise TypeError()
                key_id_type_0 = UUID(data)

                return key_id_type_0
            except:  # noqa: E722
                pass
            return cast(Union[None, UUID, Unset], data)

        key_id = _parse_key_id(d.pop("key_id", UNSET))

        left_out = cast(List[str], d.pop("left_out", UNSET))

        metadata = d.pop("metadata", UNSET)

        def _parse_org_id(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        org_id = _parse_org_id(d.pop("org_id", UNSET))

        def _parse_provider_job_id(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        provider_job_id = _parse_provider_job_id(d.pop("provider_job_id", UNSET))

        def _parse_result_url(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        result_url = _parse_result_url(d.pop("result_url", UNSET))

        cancelled_generation = cls(
            cost_usd=cost_usd,
            created_at=created_at,
            id=id,
            media_type=media_type,
            model=model,
            progress=progress,
            provider=provider,
            status=status,
            vendor_cancelled=vendor_cancelled,
            app_id=app_id,
            completed_at=completed_at,
            error_message=error_message,
            files_deleted_at=files_deleted_at,
            files_deleted_reason=files_deleted_reason,
            files_kept_until=files_kept_until,
            files_left=files_left,
            key_id=key_id,
            left_out=left_out,
            metadata=metadata,
            org_id=org_id,
            provider_job_id=provider_job_id,
            result_url=result_url,
        )

        cancelled_generation.additional_properties = d
        return cancelled_generation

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

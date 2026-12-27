import datetime
from typing import Any, Dict, List, Type, TypeVar, Union, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field
from dateutil.parser import isoparse

from ..types import UNSET, Unset

T = TypeVar("T", bound="PaginatedResponseWebhookDeliveryDataItem")


@_attrs_define
class PaginatedResponseWebhookDeliveryDataItem:
    """One row in the `webhook_deliveries` table.

    Attributes:
        attempt_number (int): Which attempt of its delivery it is, from 1.
        created_at (datetime.datetime):
        generation_id (str):
        id (str):
        key_id (str): The key whose webhook it is.
        payload_json (str): The body that was sent.
        success (bool): Whether this attempt was successful (HTTP 2xx).
        url (str):
        delivery_id (Union[None, Unset, str]): The delivery this attempt belongs to, `whd-` and a UUID: the
            `X-Litegen-Delivery-Id` the receiver got. Every attempt of one
            delivery has the same one. `null` on attempts recorded before
            migration 029.
        error_message (Union[None, Unset, str]): What went wrong. Null when nothing did.
        left_out (Union[Unset, List[str]]): In a list, what isn't in this row because it is over 16 KiB, or found no
            room on a page that brings 4 MiB of such texts: `payload_json` (then
            `""`), `response_body` or `error_message`. Or a `url` of more than 2,048
            characters, which is cut. `GET /v1/keys/{id}/webhook-deliveries/{attempt_id}`
            has it. Absent when nothing was left out.
        response_body (Union[None, Unset, str]): The first 16 KiB of the endpoint's reply, cut at a character boundary.
            The rest is never read.
        status_code (Union[None, Unset, int]): What the endpoint answered. Null when no answer came.
    """

    attempt_number: int
    created_at: datetime.datetime
    generation_id: str
    id: str
    key_id: str
    payload_json: str
    success: bool
    url: str
    delivery_id: Union[None, Unset, str] = UNSET
    error_message: Union[None, Unset, str] = UNSET
    left_out: Union[Unset, List[str]] = UNSET
    response_body: Union[None, Unset, str] = UNSET
    status_code: Union[None, Unset, int] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        attempt_number = self.attempt_number

        created_at = self.created_at.isoformat()

        generation_id = self.generation_id

        id = self.id

        key_id = self.key_id

        payload_json = self.payload_json

        success = self.success

        url = self.url

        delivery_id: Union[None, Unset, str]
        if isinstance(self.delivery_id, Unset):
            delivery_id = UNSET
        else:
            delivery_id = self.delivery_id

        error_message: Union[None, Unset, str]
        if isinstance(self.error_message, Unset):
            error_message = UNSET
        else:
            error_message = self.error_message

        left_out: Union[Unset, List[str]] = UNSET
        if not isinstance(self.left_out, Unset):
            left_out = self.left_out

        response_body: Union[None, Unset, str]
        if isinstance(self.response_body, Unset):
            response_body = UNSET
        else:
            response_body = self.response_body

        status_code: Union[None, Unset, int]
        if isinstance(self.status_code, Unset):
            status_code = UNSET
        else:
            status_code = self.status_code

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "attempt_number": attempt_number,
                "created_at": created_at,
                "generation_id": generation_id,
                "id": id,
                "key_id": key_id,
                "payload_json": payload_json,
                "success": success,
                "url": url,
            }
        )
        if delivery_id is not UNSET:
            field_dict["delivery_id"] = delivery_id
        if error_message is not UNSET:
            field_dict["error_message"] = error_message
        if left_out is not UNSET:
            field_dict["left_out"] = left_out
        if response_body is not UNSET:
            field_dict["response_body"] = response_body
        if status_code is not UNSET:
            field_dict["status_code"] = status_code

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        d = src_dict.copy()
        attempt_number = d.pop("attempt_number")

        created_at = isoparse(d.pop("created_at"))

        generation_id = d.pop("generation_id")

        id = d.pop("id")

        key_id = d.pop("key_id")

        payload_json = d.pop("payload_json")

        success = d.pop("success")

        url = d.pop("url")

        def _parse_delivery_id(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        delivery_id = _parse_delivery_id(d.pop("delivery_id", UNSET))

        def _parse_error_message(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        error_message = _parse_error_message(d.pop("error_message", UNSET))

        left_out = cast(List[str], d.pop("left_out", UNSET))

        def _parse_response_body(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        response_body = _parse_response_body(d.pop("response_body", UNSET))

        def _parse_status_code(data: object) -> Union[None, Unset, int]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, int], data)

        status_code = _parse_status_code(d.pop("status_code", UNSET))

        paginated_response_webhook_delivery_data_item = cls(
            attempt_number=attempt_number,
            created_at=created_at,
            generation_id=generation_id,
            id=id,
            key_id=key_id,
            payload_json=payload_json,
            success=success,
            url=url,
            delivery_id=delivery_id,
            error_message=error_message,
            left_out=left_out,
            response_body=response_body,
            status_code=status_code,
        )

        paginated_response_webhook_delivery_data_item.additional_properties = d
        return paginated_response_webhook_delivery_data_item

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

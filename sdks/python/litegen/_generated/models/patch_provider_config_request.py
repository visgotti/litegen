from typing import TYPE_CHECKING, Any, Dict, List, Type, TypeVar, Union, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

if TYPE_CHECKING:
    from ..models.patch_provider_config_request_credentials_extra_type_0 import (
        PatchProviderConfigRequestCredentialsExtraType0,
    )
    from ..models.patch_provider_config_request_extra_headers_type_0 import (
        PatchProviderConfigRequestExtraHeadersType0,
    )
    from ..models.patch_provider_config_request_model_mapping_type_0 import (
        PatchProviderConfigRequestModelMappingType0,
    )


T = TypeVar("T", bound="PatchProviderConfigRequest")


@_attrs_define
class PatchProviderConfigRequest:
    """Request body for `PATCH /v1/admin/providers/{name}`: a field sent is set,
    `null` clears it, a field left out keeps its stored value. A key
    (`api_key`, `api_keys`, `key_id`, `key_secret`) left out or `null` keeps
    its stored value, and one sent as `""` removes it, so the env/YAML key
    applies again.

        Attributes:
            api_base (Union[None, Unset, str]): Where the vendor's API is reached, when that isn't its own address: a
                proxy, as an http(s) URL.
            api_key (Union[None, Unset, str]): The vendor's API key. It is stored encrypted and never shown back.
            api_keys (Union[None, Unset, str]): Several keys that share the requests by weight, in the place of
                `api_key`: `key:weight,key:weight`.
            credentials_extra (Union['PatchProviderConfigRequestCredentialsExtraType0', None, Unset]): What the vendor needs
                to know beside the key, by name: Alibaba's
                `workspace_id`. It is shown back, so never a secret.
            enabled (Union[None, Unset, bool]): False takes the provider out of service until re-enabled.
            extra_headers (Union['PatchProviderConfigRequestExtraHeadersType0', None, Unset]): Headers to send with every
                request to the vendor, by name. Their values
                aren't shown back.
            key_id (Union[None, Unset, str]): The id of a key pair, for a vendor that has them (Bedrock, Tencent).
            key_secret (Union[None, Unset, str]): The secret of a key pair. It is stored encrypted and never shown back.
            model_mapping (Union['PatchProviderConfigRequestModelMappingType0', None, Unset]): The vendor's own name for a
                model, by the model's id, where it isn't the
                part of the id after `<provider>/`.
            options (Union[Unset, Any]): What the provider's adapter reads beside the key and the address, by name. At most
                64 KiB as JSON.
            region (Union[None, Unset, str]): The region its requests are signed for, such as `us-west-2` (Bedrock,
                Tencent).
    """

    api_base: Union[None, Unset, str] = UNSET
    api_key: Union[None, Unset, str] = UNSET
    api_keys: Union[None, Unset, str] = UNSET
    credentials_extra: Union[
        "PatchProviderConfigRequestCredentialsExtraType0", None, Unset
    ] = UNSET
    enabled: Union[None, Unset, bool] = UNSET
    extra_headers: Union["PatchProviderConfigRequestExtraHeadersType0", None, Unset] = (
        UNSET
    )
    key_id: Union[None, Unset, str] = UNSET
    key_secret: Union[None, Unset, str] = UNSET
    model_mapping: Union["PatchProviderConfigRequestModelMappingType0", None, Unset] = (
        UNSET
    )
    options: Union[Unset, Any] = UNSET
    region: Union[None, Unset, str] = UNSET
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        from ..models.patch_provider_config_request_credentials_extra_type_0 import (
            PatchProviderConfigRequestCredentialsExtraType0,
        )
        from ..models.patch_provider_config_request_extra_headers_type_0 import (
            PatchProviderConfigRequestExtraHeadersType0,
        )
        from ..models.patch_provider_config_request_model_mapping_type_0 import (
            PatchProviderConfigRequestModelMappingType0,
        )

        api_base: Union[None, Unset, str]
        if isinstance(self.api_base, Unset):
            api_base = UNSET
        else:
            api_base = self.api_base

        api_key: Union[None, Unset, str]
        if isinstance(self.api_key, Unset):
            api_key = UNSET
        else:
            api_key = self.api_key

        api_keys: Union[None, Unset, str]
        if isinstance(self.api_keys, Unset):
            api_keys = UNSET
        else:
            api_keys = self.api_keys

        credentials_extra: Union[Dict[str, Any], None, Unset]
        if isinstance(self.credentials_extra, Unset):
            credentials_extra = UNSET
        elif isinstance(
            self.credentials_extra, PatchProviderConfigRequestCredentialsExtraType0
        ):
            credentials_extra = self.credentials_extra.to_dict()
        else:
            credentials_extra = self.credentials_extra

        enabled: Union[None, Unset, bool]
        if isinstance(self.enabled, Unset):
            enabled = UNSET
        else:
            enabled = self.enabled

        extra_headers: Union[Dict[str, Any], None, Unset]
        if isinstance(self.extra_headers, Unset):
            extra_headers = UNSET
        elif isinstance(
            self.extra_headers, PatchProviderConfigRequestExtraHeadersType0
        ):
            extra_headers = self.extra_headers.to_dict()
        else:
            extra_headers = self.extra_headers

        key_id: Union[None, Unset, str]
        if isinstance(self.key_id, Unset):
            key_id = UNSET
        else:
            key_id = self.key_id

        key_secret: Union[None, Unset, str]
        if isinstance(self.key_secret, Unset):
            key_secret = UNSET
        else:
            key_secret = self.key_secret

        model_mapping: Union[Dict[str, Any], None, Unset]
        if isinstance(self.model_mapping, Unset):
            model_mapping = UNSET
        elif isinstance(
            self.model_mapping, PatchProviderConfigRequestModelMappingType0
        ):
            model_mapping = self.model_mapping.to_dict()
        else:
            model_mapping = self.model_mapping

        options = self.options

        region: Union[None, Unset, str]
        if isinstance(self.region, Unset):
            region = UNSET
        else:
            region = self.region

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({})
        if api_base is not UNSET:
            field_dict["api_base"] = api_base
        if api_key is not UNSET:
            field_dict["api_key"] = api_key
        if api_keys is not UNSET:
            field_dict["api_keys"] = api_keys
        if credentials_extra is not UNSET:
            field_dict["credentials_extra"] = credentials_extra
        if enabled is not UNSET:
            field_dict["enabled"] = enabled
        if extra_headers is not UNSET:
            field_dict["extra_headers"] = extra_headers
        if key_id is not UNSET:
            field_dict["key_id"] = key_id
        if key_secret is not UNSET:
            field_dict["key_secret"] = key_secret
        if model_mapping is not UNSET:
            field_dict["model_mapping"] = model_mapping
        if options is not UNSET:
            field_dict["options"] = options
        if region is not UNSET:
            field_dict["region"] = region

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.patch_provider_config_request_credentials_extra_type_0 import (
            PatchProviderConfigRequestCredentialsExtraType0,
        )
        from ..models.patch_provider_config_request_extra_headers_type_0 import (
            PatchProviderConfigRequestExtraHeadersType0,
        )
        from ..models.patch_provider_config_request_model_mapping_type_0 import (
            PatchProviderConfigRequestModelMappingType0,
        )

        d = src_dict.copy()

        def _parse_api_base(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        api_base = _parse_api_base(d.pop("api_base", UNSET))

        def _parse_api_key(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        api_key = _parse_api_key(d.pop("api_key", UNSET))

        def _parse_api_keys(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        api_keys = _parse_api_keys(d.pop("api_keys", UNSET))

        def _parse_credentials_extra(
            data: object,
        ) -> Union["PatchProviderConfigRequestCredentialsExtraType0", None, Unset]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                credentials_extra_type_0 = (
                    PatchProviderConfigRequestCredentialsExtraType0.from_dict(data)
                )

                return credentials_extra_type_0
            except:  # noqa: E722
                pass
            return cast(
                Union["PatchProviderConfigRequestCredentialsExtraType0", None, Unset],
                data,
            )

        credentials_extra = _parse_credentials_extra(d.pop("credentials_extra", UNSET))

        def _parse_enabled(data: object) -> Union[None, Unset, bool]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, bool], data)

        enabled = _parse_enabled(d.pop("enabled", UNSET))

        def _parse_extra_headers(
            data: object,
        ) -> Union["PatchProviderConfigRequestExtraHeadersType0", None, Unset]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                extra_headers_type_0 = (
                    PatchProviderConfigRequestExtraHeadersType0.from_dict(data)
                )

                return extra_headers_type_0
            except:  # noqa: E722
                pass
            return cast(
                Union["PatchProviderConfigRequestExtraHeadersType0", None, Unset], data
            )

        extra_headers = _parse_extra_headers(d.pop("extra_headers", UNSET))

        def _parse_key_id(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        key_id = _parse_key_id(d.pop("key_id", UNSET))

        def _parse_key_secret(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        key_secret = _parse_key_secret(d.pop("key_secret", UNSET))

        def _parse_model_mapping(
            data: object,
        ) -> Union["PatchProviderConfigRequestModelMappingType0", None, Unset]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                model_mapping_type_0 = (
                    PatchProviderConfigRequestModelMappingType0.from_dict(data)
                )

                return model_mapping_type_0
            except:  # noqa: E722
                pass
            return cast(
                Union["PatchProviderConfigRequestModelMappingType0", None, Unset], data
            )

        model_mapping = _parse_model_mapping(d.pop("model_mapping", UNSET))

        options = d.pop("options", UNSET)

        def _parse_region(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        region = _parse_region(d.pop("region", UNSET))

        patch_provider_config_request = cls(
            api_base=api_base,
            api_key=api_key,
            api_keys=api_keys,
            credentials_extra=credentials_extra,
            enabled=enabled,
            extra_headers=extra_headers,
            key_id=key_id,
            key_secret=key_secret,
            model_mapping=model_mapping,
            options=options,
            region=region,
        )

        patch_provider_config_request.additional_properties = d
        return patch_provider_config_request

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

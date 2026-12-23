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

from ..types import UNSET, Unset

if TYPE_CHECKING:
    from ..models.import_provider_keys_request_variables import (
        ImportProviderKeysRequestVariables,
    )


T = TypeVar("T", bound="ImportProviderKeysRequest")


@_attrs_define
class ImportProviderKeysRequest:
    """Request body for `POST /v1/admin/providers/import-keys`.

    Attributes:
        check (Union[Unset, bool]): Show each key to its vendor first, on a dry run too, with a request
            that costs nothing, and don't store one the vendor refuses. A vendor
            that can't be asked stops nothing. Default: true.
        dry_run (Union[Unset, bool]): Say what an import would do, and store nothing.
        file (Union[None, Unset, str]): The file to read, on the server's own disk: one the operator listed in
            `provider_key_files`, or one in a directory listed there. Leave it out
            when only one file is listed.
        overwrite (Union[Unset, bool]): Replace a different key that is already stored. Default: keep it.
        providers (Union[List[str], None, Unset]): Import only these providers' keys. Default: every provider the file
            has
            a key for.
        variables (Union[Unset, ImportProviderKeysRequestVariables]): Whose key a variable of the file holds, when its
            name doesn't say:
            `{"MY_IMAGE_KEY": "fal"}`, or `"bedrock.key_id"` and
            `"bedrock.key_secret"` for a key pair.
    """

    check: Union[Unset, bool] = UNSET
    dry_run: Union[Unset, bool] = UNSET
    file: Union[None, Unset, str] = UNSET
    overwrite: Union[Unset, bool] = UNSET
    providers: Union[List[str], None, Unset] = UNSET
    variables: Union[Unset, "ImportProviderKeysRequestVariables"] = UNSET

    def to_dict(self) -> Dict[str, Any]:
        check = self.check

        dry_run = self.dry_run

        file: Union[None, Unset, str]
        if isinstance(self.file, Unset):
            file = UNSET
        else:
            file = self.file

        overwrite = self.overwrite

        providers: Union[List[str], None, Unset]
        if isinstance(self.providers, Unset):
            providers = UNSET
        elif isinstance(self.providers, list):
            providers = self.providers

        else:
            providers = self.providers

        variables: Union[Unset, Dict[str, Any]] = UNSET
        if not isinstance(self.variables, Unset):
            variables = self.variables.to_dict()

        field_dict: Dict[str, Any] = {}
        field_dict.update({})
        if check is not UNSET:
            field_dict["check"] = check
        if dry_run is not UNSET:
            field_dict["dry_run"] = dry_run
        if file is not UNSET:
            field_dict["file"] = file
        if overwrite is not UNSET:
            field_dict["overwrite"] = overwrite
        if providers is not UNSET:
            field_dict["providers"] = providers
        if variables is not UNSET:
            field_dict["variables"] = variables

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.import_provider_keys_request_variables import (
            ImportProviderKeysRequestVariables,
        )

        d = src_dict.copy()
        check = d.pop("check", UNSET)

        dry_run = d.pop("dry_run", UNSET)

        def _parse_file(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        file = _parse_file(d.pop("file", UNSET))

        overwrite = d.pop("overwrite", UNSET)

        def _parse_providers(data: object) -> Union[List[str], None, Unset]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, list):
                    raise TypeError()
                providers_type_0 = cast(List[str], data)

                return providers_type_0
            except:  # noqa: E722
                pass
            return cast(Union[List[str], None, Unset], data)

        providers = _parse_providers(d.pop("providers", UNSET))

        _variables = d.pop("variables", UNSET)
        variables: Union[Unset, ImportProviderKeysRequestVariables]
        if isinstance(_variables, Unset):
            variables = UNSET
        else:
            variables = ImportProviderKeysRequestVariables.from_dict(_variables)

        import_provider_keys_request = cls(
            check=check,
            dry_run=dry_run,
            file=file,
            overwrite=overwrite,
            providers=providers,
            variables=variables,
        )

        return import_provider_keys_request

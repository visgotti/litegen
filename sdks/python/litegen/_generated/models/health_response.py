from typing import TYPE_CHECKING, Any, Dict, List, Type, TypeVar

from attrs import define as _attrs_define
from attrs import field as _attrs_field

if TYPE_CHECKING:
    from ..models.cache_status import CacheStatus
    from ..models.open_circuit import OpenCircuit
    from ..models.provider_health import ProviderHealth
    from ..models.version_info import VersionInfo


T = TypeVar("T", bound="HealthResponse")


@_attrs_define
class HealthResponse:
    """Response for `GET /health`.

    Attributes:
        cache (CacheStatus): Cache state included in the health response.
        circuits (List['OpenCircuit']): What litegen sends nothing to now, on any replica that shares its Redis.
        providers (List['ProviderHealth']):
        status (str): `healthy`, or `degraded`: a provider isn't healthy, or something is left
            alone (`circuits`).
        version (VersionInfo): A version of litegen, and what it was built from.
    """

    cache: "CacheStatus"
    circuits: List["OpenCircuit"]
    providers: List["ProviderHealth"]
    status: str
    version: "VersionInfo"
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        cache = self.cache.to_dict()

        circuits = []
        for circuits_item_data in self.circuits:
            circuits_item = circuits_item_data.to_dict()
            circuits.append(circuits_item)

        providers = []
        for providers_item_data in self.providers:
            providers_item = providers_item_data.to_dict()
            providers.append(providers_item)

        status = self.status

        version = self.version.to_dict()

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "cache": cache,
                "circuits": circuits,
                "providers": providers,
                "status": status,
                "version": version,
            }
        )

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.cache_status import CacheStatus
        from ..models.open_circuit import OpenCircuit
        from ..models.provider_health import ProviderHealth
        from ..models.version_info import VersionInfo

        d = src_dict.copy()
        cache = CacheStatus.from_dict(d.pop("cache"))

        circuits = []
        _circuits = d.pop("circuits")
        for circuits_item_data in _circuits:
            circuits_item = OpenCircuit.from_dict(circuits_item_data)

            circuits.append(circuits_item)

        providers = []
        _providers = d.pop("providers")
        for providers_item_data in _providers:
            providers_item = ProviderHealth.from_dict(providers_item_data)

            providers.append(providers_item)

        status = d.pop("status")

        version = VersionInfo.from_dict(d.pop("version"))

        health_response = cls(
            cache=cache,
            circuits=circuits,
            providers=providers,
            status=status,
            version=version,
        )

        health_response.additional_properties = d
        return health_response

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

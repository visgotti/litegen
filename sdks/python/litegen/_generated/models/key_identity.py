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
from uuid import UUID

from attrs import define as _attrs_define
from attrs import field as _attrs_field

if TYPE_CHECKING:
    from ..models.where_it_acts import WhereItActs


T = TypeVar("T", bound="KeyIdentity")


@_attrs_define
class KeyIdentity:
    """Who a key is, and what it may do.

    Attributes:
        app (Union['WhereItActs', None]): The application it acts in.
        id (Union[None, UUID]): Null for the master key, which is no issued key.
        name (Union[None, str]):
        operator (bool): Whether it runs the gateway (`/v1/admin/…`): the master key does, and in
            single-tenant mode a key of the deployment's organization with `admin`.
        org (Union['WhereItActs', None]): The organization it acts in. Null for a hosted gateway's master key,
            which acts in none.
        permissions (List[str]): What it may do, in the words `GET /v1/auth/me` has for a person: `org:read`
            for the logs, the spend and the limits, `generation:create`,
            `key:write:any`… Without `generation:read:any` it finds only the requests
            and generations of whoever it belongs to. What only a signed-in person may
            do isn't among them.
        scopes (List[str]): What it holds of `generate`, `read` and `admin`: what it was given, as far
            as the role of whoever it belongs to lets it.
    """

    app: Union["WhereItActs", None]
    id: Union[None, UUID]
    name: Union[None, str]
    operator: bool
    org: Union["WhereItActs", None]
    permissions: List[str]
    scopes: List[str]
    additional_properties: Dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        from ..models.where_it_acts import WhereItActs

        app: Union[Dict[str, Any], None]
        if isinstance(self.app, WhereItActs):
            app = self.app.to_dict()
        else:
            app = self.app

        id: Union[None, str]
        if isinstance(self.id, UUID):
            id = str(self.id)
        else:
            id = self.id

        name: Union[None, str]
        name = self.name

        operator = self.operator

        org: Union[Dict[str, Any], None]
        if isinstance(self.org, WhereItActs):
            org = self.org.to_dict()
        else:
            org = self.org

        permissions = self.permissions

        scopes = self.scopes

        field_dict: Dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "app": app,
                "id": id,
                "name": name,
                "operator": operator,
                "org": org,
                "permissions": permissions,
                "scopes": scopes,
            }
        )

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        from ..models.where_it_acts import WhereItActs

        d = src_dict.copy()

        def _parse_app(data: object) -> Union["WhereItActs", None]:
            if data is None:
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                app_type_1 = WhereItActs.from_dict(data)

                return app_type_1
            except:  # noqa: E722
                pass
            return cast(Union["WhereItActs", None], data)

        app = _parse_app(d.pop("app"))

        def _parse_id(data: object) -> Union[None, UUID]:
            if data is None:
                return data
            try:
                if not isinstance(data, str):
                    raise TypeError()
                id_type_0 = UUID(data)

                return id_type_0
            except:  # noqa: E722
                pass
            return cast(Union[None, UUID], data)

        id = _parse_id(d.pop("id"))

        def _parse_name(data: object) -> Union[None, str]:
            if data is None:
                return data
            return cast(Union[None, str], data)

        name = _parse_name(d.pop("name"))

        operator = d.pop("operator")

        def _parse_org(data: object) -> Union["WhereItActs", None]:
            if data is None:
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                org_type_1 = WhereItActs.from_dict(data)

                return org_type_1
            except:  # noqa: E722
                pass
            return cast(Union["WhereItActs", None], data)

        org = _parse_org(d.pop("org"))

        permissions = cast(List[str], d.pop("permissions"))

        scopes = cast(List[str], d.pop("scopes"))

        key_identity = cls(
            app=app,
            id=id,
            name=name,
            operator=operator,
            org=org,
            permissions=permissions,
            scopes=scopes,
        )

        key_identity.additional_properties = d
        return key_identity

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

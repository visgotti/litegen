from enum import Enum


class DeploymentMode(str, Enum):
    HOSTED = "hosted"
    SINGLE_TENANT = "single_tenant"

    def __str__(self) -> str:
        return str(self.value)

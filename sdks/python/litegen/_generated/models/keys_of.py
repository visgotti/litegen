from enum import Enum


class KeysOf(str, Enum):
    GATEWAY = "gateway"
    ORGANIZATION = "organization"

    def __str__(self) -> str:
        return str(self.value)

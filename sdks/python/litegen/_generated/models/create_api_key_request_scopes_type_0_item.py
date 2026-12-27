from enum import Enum


class CreateApiKeyRequestScopesType0Item(str, Enum):
    ADMIN = "admin"
    GENERATE = "generate"
    READ = "read"

    def __str__(self) -> str:
        return str(self.value)

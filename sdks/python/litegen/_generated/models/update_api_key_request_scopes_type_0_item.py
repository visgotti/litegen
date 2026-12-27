from enum import Enum


class UpdateApiKeyRequestScopesType0Item(str, Enum):
    ADMIN = "admin"
    GENERATE = "generate"
    READ = "read"

    def __str__(self) -> str:
        return str(self.value)

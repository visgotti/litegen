from enum import Enum


class ProviderKeyImportStatus(str, Enum):
    IMPORTED = "imported"
    INCOMPLETE = "incomplete"
    KEPT = "kept"
    REFUSED = "refused"
    REPLACED = "replaced"
    UNCHANGED = "unchanged"

    def __str__(self) -> str:
        return str(self.value)

from enum import Enum


class KeyTrouble(str, Enum):
    BUSY = "busy"
    NOT_ALLOWED = "not_allowed"
    NO_CREDIT = "no_credit"
    REFUSED = "refused"

    def __str__(self) -> str:
        return str(self.value)

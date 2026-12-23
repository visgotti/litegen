from enum import Enum


class UploadKind(str, Enum):
    IMAGE = "image"
    MODEL3D = "model3d"
    UNKNOWN = "unknown"
    VIDEO = "video"

    def __str__(self) -> str:
        return str(self.value)

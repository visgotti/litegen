from enum import Enum


class Model3DFbxEncoding(str, Enum):
    ASCII = "ascii"
    BINARY = "binary"

    def __str__(self) -> str:
        return str(self.value)

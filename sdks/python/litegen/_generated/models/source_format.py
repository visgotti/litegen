from enum import Enum


class SourceFormat(str, Enum):
    DAE = "dae"
    FBX = "fbx"
    GIF = "gif"
    GLB = "glb"
    GLTF = "gltf"
    MOV = "mov"
    MP4 = "mp4"
    OBJ = "obj"
    PLY = "ply"
    STL = "stl"
    USDA = "usda"
    USDC = "usdc"
    USDZ = "usdz"
    VALUE_9 = "3mf"
    WEBM = "webm"

    def __str__(self) -> str:
        return str(self.value)

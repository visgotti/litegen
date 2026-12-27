from typing import (
    Any,
    Dict,
    List,
    Type,
    TypeVar,
    Union,
    cast,
)

from attrs import define as _attrs_define

from ..models.keyframe_timing import KeyframeTiming
from ..models.mask_convention import MaskConvention
from ..types import UNSET, Unset

T = TypeVar("T", bound="RefRoleSpec")


@_attrs_define
class RefRoleSpec:
    """
    Attributes:
        max_count (int): The most images of this role.
        min_count (int): The fewest images of this role, where a request carries any.
        convention (Union[MaskConvention, None, Unset]): The mask role's VENDOR convention: which pixels it edits.
            Callers
            always send white-edits masks; litegen converts.
        max_time_s (Union[None, Unset, float]): The latest a `keyframe` may sit, for a model with no duration param
            to bound its clip: the longest clip it makes or prices.
        native_grow (Union[Unset, bool]): The mask role's vendor grows masks itself (FLUX erase's `dilate_pixels`):
            `mask_grow_px` goes to it, explicitly, instead of litegen dilating.
        needs_first_frame (Union[Unset, bool]): On a video model's `last_frame` or `reference` role: its vendor takes
            an image of this role only in a clip that starts from a first frame
            (it ends a clip on a last frame only after a first one; Runway's
            Kling O3 takes reference images only on image-to-video), so a request
            with an image of this role and no `first_frame` (or `init`) image is
            refused with `ref_role_required` before anything is quoted or
            reserved. Absent (false): an image of this role goes to the vendor
            without a first frame.
        not_with (Union[Unset, List[str]]): Roles this role can't be sent with in one request: its vendor takes
            one or the other (Vidu: first/last frames, or reference images), so
            a request with an image of this role and one of a role named here is
            refused with `ref_role_conflict` before anything is quoted or
            reserved. Absent (empty): images of any roles go to the vendor
            together.
        required (Union[Unset, bool]): Whether a request must carry one.
        time_step_s (Union[None, Unset, float]): The `keyframe` role's time grid, when the vendor takes only multiples
            of it (PixVerse: whole seconds). A time off it is refused.
        timing (Union[KeyframeTiming, None, Unset]): The `keyframe` role's timing: `any` time each, or `even`
            spacing over the clip. Required on that role, refused on others.
    """

    max_count: int
    min_count: int
    convention: Union[MaskConvention, None, Unset] = UNSET
    max_time_s: Union[None, Unset, float] = UNSET
    native_grow: Union[Unset, bool] = UNSET
    needs_first_frame: Union[Unset, bool] = UNSET
    not_with: Union[Unset, List[str]] = UNSET
    required: Union[Unset, bool] = UNSET
    time_step_s: Union[None, Unset, float] = UNSET
    timing: Union[KeyframeTiming, None, Unset] = UNSET

    def to_dict(self) -> Dict[str, Any]:
        max_count = self.max_count

        min_count = self.min_count

        convention: Union[None, Unset, str]
        if isinstance(self.convention, Unset):
            convention = UNSET
        elif isinstance(self.convention, MaskConvention):
            convention = self.convention.value
        else:
            convention = self.convention

        max_time_s: Union[None, Unset, float]
        if isinstance(self.max_time_s, Unset):
            max_time_s = UNSET
        else:
            max_time_s = self.max_time_s

        native_grow = self.native_grow

        needs_first_frame = self.needs_first_frame

        not_with: Union[Unset, List[str]] = UNSET
        if not isinstance(self.not_with, Unset):
            not_with = self.not_with

        required = self.required

        time_step_s: Union[None, Unset, float]
        if isinstance(self.time_step_s, Unset):
            time_step_s = UNSET
        else:
            time_step_s = self.time_step_s

        timing: Union[None, Unset, str]
        if isinstance(self.timing, Unset):
            timing = UNSET
        elif isinstance(self.timing, KeyframeTiming):
            timing = self.timing.value
        else:
            timing = self.timing

        field_dict: Dict[str, Any] = {}
        field_dict.update(
            {
                "max_count": max_count,
                "min_count": min_count,
            }
        )
        if convention is not UNSET:
            field_dict["convention"] = convention
        if max_time_s is not UNSET:
            field_dict["max_time_s"] = max_time_s
        if native_grow is not UNSET:
            field_dict["native_grow"] = native_grow
        if needs_first_frame is not UNSET:
            field_dict["needs_first_frame"] = needs_first_frame
        if not_with is not UNSET:
            field_dict["not_with"] = not_with
        if required is not UNSET:
            field_dict["required"] = required
        if time_step_s is not UNSET:
            field_dict["time_step_s"] = time_step_s
        if timing is not UNSET:
            field_dict["timing"] = timing

        return field_dict

    @classmethod
    def from_dict(cls: Type[T], src_dict: Dict[str, Any]) -> T:
        d = src_dict.copy()
        max_count = d.pop("max_count")

        min_count = d.pop("min_count")

        def _parse_convention(data: object) -> Union[MaskConvention, None, Unset]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, str):
                    raise TypeError()
                convention_type_1 = MaskConvention(data)

                return convention_type_1
            except:  # noqa: E722
                pass
            return cast(Union[MaskConvention, None, Unset], data)

        convention = _parse_convention(d.pop("convention", UNSET))

        def _parse_max_time_s(data: object) -> Union[None, Unset, float]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, float], data)

        max_time_s = _parse_max_time_s(d.pop("max_time_s", UNSET))

        native_grow = d.pop("native_grow", UNSET)

        needs_first_frame = d.pop("needs_first_frame", UNSET)

        not_with = cast(List[str], d.pop("not_with", UNSET))

        required = d.pop("required", UNSET)

        def _parse_time_step_s(data: object) -> Union[None, Unset, float]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, float], data)

        time_step_s = _parse_time_step_s(d.pop("time_step_s", UNSET))

        def _parse_timing(data: object) -> Union[KeyframeTiming, None, Unset]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, str):
                    raise TypeError()
                timing_type_1 = KeyframeTiming(data)

                return timing_type_1
            except:  # noqa: E722
                pass
            return cast(Union[KeyframeTiming, None, Unset], data)

        timing = _parse_timing(d.pop("timing", UNSET))

        ref_role_spec = cls(
            max_count=max_count,
            min_count=min_count,
            convention=convention,
            max_time_s=max_time_s,
            native_grow=native_grow,
            needs_first_frame=needs_first_frame,
            not_with=not_with,
            required=required,
            time_step_s=time_step_s,
            timing=timing,
        )

        return ref_role_spec

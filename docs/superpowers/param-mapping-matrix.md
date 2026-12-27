# Param mapping matrix

> **A record, as of December 2026.** Nobody keeps it up any more: read it for
> how a mapping was decided and proven then, not for what litegen does now.
> What each model takes is its row in `models/*.yaml`; what it becomes on the
> wire, and the proof, are its adapter and that adapter's tests; that a row
> promises only what its adapter sends is `tests/catalog_conformance.rs`'s to
> check, at every test run.

**What this is:** for every parameter litegen advertises, where it comes from,
what validates it, what it becomes on the wire to each provider, and what test
proves that. Tick a row only when you have SEEN the mapping work — a green unit
test on the validator is not evidence the provider sends the right field name.

**Legend:** ✅ verified (test named) · 🟡 implemented, unverified against a live
vendor · ⬜ not implemented · — not applicable to this family

**How this was generated:** the row inventory (media_type, param, kind) is the
literal output of a one-off script over `models/*.yaml` (recorded below), not
hand-transcribed. The ✅/🟡/⬜ status per row was assigned by reading the actual
test files named in each cell — `src/api/middleware/validator_tests.rs`,
`tests/catalog_conformance.rs`, and each provider's `#[cfg(test)] mod tests` —
not by inspecting the implementation and assuming it is covered.

## How a request flows

```
  POST /v1/{family}/generations
    → Validated{Image,Video,Model3d} extractor        (validator.rs)
        · deserialize into the family's request struct
        · check_prompt / per-param spec check
        · strict=true  → 4xx `param_unsupported`
          strict=false → drop + record in X-Litegen-Dropped-Params
        · check_refs   (roles vs. ref_inputs)
        · check_extra  (keys vs. extra_allowlist)
    → materializer   (ref images → url | base64 | multipart per provider_format)
    → {Image,Video,Model3d}Extras                     (handlers/mod.rs)
    → router dispatch → provider.generate(schema, base, extras, materialized)
    → provider maps extras → the vendor's own field names   ← THE MAPPING
    → async families: handle stored, poller drives to terminal
```

## Verification recipe

For ONE (param, provider) cell, ✅ requires all four that apply:
1. The model YAML advertises it with the right `ParamSpec` kind.
2. A validator test asserts both strict-reject and lax-drop for it.
3. A provider test (wiremock or unit) asserts the OUTBOUND field name and value.
4. `catalog_conformance` asserts any enum values against the vendor's documented set (n/a for non-enum kinds).

Name the test in the cell, e.g. `stability::tests::image_to_image_sends_mode_image_to_image`.

**A structural note on criterion 2, read before trusting any ✅ below:**
`validate_image`'s per-param dispatch is one shared macro (`check_param!` in
`src/api/middleware/validator.rs`). Its "model doesn't declare this param at
all → strict rejects / lax drops" branch is IDENTICAL generated code for every
param that goes through it, and is exercised by exactly one pair of tests,
`unsupported_param_strict_rejects` / `unsupported_param_lax_drops`, using
`steps` as the literal example. Once a param IS declared, its *value* rule
(range/enum/length) always errors regardless of `strict` — there is no lax
variant for an out-of-range value, so "strict-reject and lax-drop" as literally
written cannot apply to a value-rule test. Below, ✅ on a range/enum/length
param means: a test named in the cell asserts that specific value rule
(param-specific, not the shared drop mechanism) AND a provider test proves the
outbound mapping. The shared drop mechanism itself is proven exactly once, via
`steps`, and is **not** re-claimed as separate evidence for every other row —
doing so would be exactly the "looks right so I ticked it" mistake this doc
exists to prevent.

**`validate_video` has no dedicated test file at all** — `validator_tests.rs`
only builds `ImageGenerationRequest`s. Every video param below is therefore
capped at 🟡 regardless of how well its provider mapping is proven, because
criterion 2 is unmet for the whole family. This is a real, no-code-change gap
worth a follow-up test file (`validate_video` unit tests mirroring
`validator_tests.rs`'s image coverage).

## Catalog fields

Fields a client reads off `GET /v1/models` (`capabilities`) and
`GET /v1/models/{id}` to decide what a model can do. They map to no vendor
field, so the proof is the loader rule, the catalog-wide conformance check and
the wire shape both SDKs type.

| field | where | rule | proof | status |
|---|---|---|---|---|
| `task` | `ModelSchema.task`, `ModelCapabilities.task` (`ModelTask`) | One per model, from its modality's list (3D: `generate` \| `rig` \| `animate` \| `texture` \| `remesh` \| `segment`; image: `generate` \| `multiview` \| `background_swap` \| `segment`; video: `generate` \| `extend` \| `retake` \| `video_edit`). Omitted in yaml means `generate`. The `*_to_3d` flags are refused on anything but a 3D `generate` model. | loader: `task_defaults_to_generate`, `loads_a_3d_operation_task`, `rejects_a_task_from_another_modality`, `rejects_to_3d_flags_on_a_non_generate_task`, `rejects_an_unknown_task`. conformance: `every_model_declares_a_task_its_modality_has`. wire: `model_task_is_a_named_enum_on_the_schema_and_the_capabilities`, `the_listing_carries_each_models_task`. SDKs: `test_literal_values_match_the_schema_enum[ModelTask]` (Python), `names every catalog task` (TS type test). | ✅ |
| `native_orientation` | `ModelSchema.native_orientation` (`NativeOrientation {up, front, evidence}`) | 3D only. The axes the vendor builds along, each one of `+x` `-x` `+y` `-y` `+z` `-z` spelled exactly so, at right angles, with the evidence that showed them. Absent means unproven: the mesh is never turned and its manifest says `front: "unverified"`. Declared today only by `mock/rig-3d` (+y/+z) and `mock/turned-3d` (+y/+x); every vendor row stays unproven until a live run shows its axes (no vendor keys here). | loader: `a_3d_model_declares_its_proven_orientation`, `native_orientation_axes_are_signed_axes_at_right_angles`, `native_orientation_names_its_evidence`, `native_orientation_is_a_3d_field`. wire: `a_3d_asset_documents_its_manifest_and_the_original_kind`, `the_catalog_says_which_models_have_a_proven_orientation`. SDKs: TS `types a mesh's manifest and a model's proven orientation`. | ✅ (mock); vendor rows 🟡 unproven |
| `is_available` | `ModelInfo.is_available` on `GET /v1/models` | True when the model's provider can serve the caller: their org stored its own credential for it, or litegen holds a platform default for the model's medium that the org may use (not when the operator's budget for it there is 0) — the test a generation makes before answering `provider_not_configured` (L14). | HTTP `a_model_is_available_only_where_its_provider_can_serve_the_caller` (an org's own key flips its provider's models, and only those). | ✅ |
| `status`, `deprecated_at`, `retires_at`, `replaced_by` | `ModelSchema` (yaml dates, `YYYY-MM-DD`), `ModelInfo` | `status` is derived: `retired` strictly after `retires_at` (the vendor still serves it that day), `deprecated` once dated, else `active`. A retired model is neither listed nor resolved for a request; `replaced_by` names a catalog model that itself does not retire; a scheduled shutdown is its row's own `retires_at` (L14). | registry `a_model_past_its_retirement_is_no_longer_served`; loader `lifecycle_dates_are_calendar_days_and_a_model_is_not_its_own_replacement`; HTTP `the_listing_says_each_models_lifecycle`; conformance `every_scheduled_shutdown_is_its_rows_retires_at`, `every_replacement_is_a_catalog_model`; OpenAPI `the_listing_documents_lifecycle_limits_and_its_version` | ✅ |
| `max_reference_images` (`max_images` kept) | `ModelCapabilities` | The reference limit (`ref_inputs.max_total`); `max_images` carries the same number for old clients (L14). | HTTP `the_listing_reports_real_limits_and_a_catalog_version` | ✅ |
| `max_duration_seconds` | `ModelCapabilities` | The `duration_seconds` param's max (float or int); none where the model has no duration param. | same test | ✅ |
| `supports_segmentation`, `segmentation_prompts` | `ModelCapabilities` | True, and the row's `params.prompts.types` (`point` \| `box` \| `text`), exactly when the model is an image `segment` model with a `segmentation_prompts` spec — which the loader requires of those and refuses on any other (L7). | loader `a_segmentation_model_says_which_prompts_it_takes_and_makes_nothing_else`; HTTP `the_listing_says_which_models_segment_and_with_which_prompts`; SDKs TS `types prompts, masks and the catalog fields`, Python `test_literal_values_match_the_schema_enum[SegmentationPromptType]` | ✅ |
| `catalog_version` | `ModelListResponse` | The first 16 hex of SHA-256 over every served model (sorted by id): changes whenever any served field does. | registry `the_catalog_version_changes_with_any_field`; same HTTP test | ✅ |

## Request-time checks (L13)

What a model cannot do is refused before anything is billed, with a code that
says so, instead of failing (or being swapped) at the vendor.

| check | rule | proof | status |
|---|---|---|---|
| capability | 400 `capability_unsupported`: text alone on an image model without `text_to_image` or a video model without `text_to_video`; an `init` image on an image model with neither `image_to_image` nor `inpainting`; a frame (`first_frame`, `last_frame`, `init`, `keyframe`) on a video model without `image_to_video`; no reference on a 3D model without `text_to_3d` (a required `init` role still answers `ref_role_required` first) | validator `a_capability_the_model_lacks_is_refused_by_name` | ✅ |
| `n` | litegen returns one image per request, and a vendor asked for more bills them all, so `n > 1` is 400 `param_out_of_range` (param `n`) | validator `more_than_one_image_per_request_is_refused` | ✅ |
| a last frame alone | 400 `ref_role_required` (param `reference_images`) for a `last_frame` with no `first_frame` or `init` image on a video row whose `last_frame` role says `needs_first_frame` (every row of BytePlus, fal but HappyWan and MiniMax H3, Ideogram, Kling, PixVerse, Runway's resold models, TokenHub and Vidu), at validation, before the quote, reservation and prompt check; Luma, Bedrock's Ray 2 and MiniMax take a last frame alone (MiniMax's V2 page, 2026-12-23: `last_frame` "can be used alone for last-frame image-to-video, or paired with `first_frame`"). The adapters still refuse it as a backstop | loader `needs_first_frame_is_a_video_last_frame_rule`; HTTP `a_last_frame_without_a_first_is_refused_before_it_is_quoted_or_reserved` (every catalog row with a `last_frame` role) | ✅ |
| a reference without a first frame | 400 `ref_role_required` (param `reference_images`) for a `reference` image with no `first_frame` or `init` image on a video row whose `reference` role says `needs_first_frame`, in either mode, at validation, before the quote, reservation and prompt check: Runway's `klingO3_standard`, `klingO3_pro` and `klingO3_4k`, whose text-to-video branch takes no `references` and image-to-video up to 7, its frames counted (so the role takes 6). They used to quote and reserve it, then runway.rs refused it at submit ("reference images go with a start frame (image-to-video)"); it still does, as a backstop. Every other row with a `reference` role sends references without a frame. The loader takes the flag on a video row's `last_frame` or `reference` role beside a `first_frame` or `init` role only, and refuses one that `not_with` keeps from every such role | loader `needs_first_frame_goes_on_a_video_reference_role_beside_a_start_frame`, `a_role_that_needs_a_first_frame_can_be_sent_with_one`; validator `a_reference_that_needs_a_first_frame_is_refused_without_one`; HTTP `a_reference_that_needs_a_first_frame_is_refused_without_one_before_it_is_quoted_or_reserved` (every catalog video row with a `reference` role); adapter `the_catalog_says_which_references_need_a_start_frame_as_runway_does` (every resold row against `references_t2v` / `references_i2v`) | ✅ |
| a vendor rule the catalog can't say | 400 `request_unsupported` (retryable false) in the adapter's own words, at validation, for a video or image request its adapter's `VideoProvider::preflight` or `ImageProvider::preflight` refuses from the request alone (params, prompt, its images' roles; for an image, a region drawn as a mask counts as a mask): the quote and the generation ask it before anything is quoted or reserved, the model's own adapter or, with a model route, every deployment's (refused only when all refuse, in the first one's words, since a route sends a refused request on), and `generate` asks it first, so the quote and the submit refuse the same requests. TokenHub's two-field rules (Kling v2.5-turbo, v2.6, O1; MiniMax v2.3; PixVerse v5.6; Vidu q2, q2-pro, q2-turbo, q3-turbo, q4-preview), Kling direct (v2.5-turbo / v2.6 frames below 1080p, v2.6 native audio, 5 or 10 s, whole seconds), Luma (5 or 9 s, a loop with a last frame), PixVerse (transition models, 5 or 8 s, v3.5 8 s at 1080p), MiniMax Hailuo (6 or 10 s, 6 s at 1080P), Bedrock Ray 2 (a loop with a last frame, 5 or 9 s), Vidu direct (vidu2.0's lengths by endpoint and resolution; audio only on the endpoints with a switch: viduq1 text2video, viduq2-pro, viduq2-turbo and viduq1-classic img2video; viduq3-turbo references), FLUX 3 on fal (first-last and keyframe endpoints at 720p or 1080p only, keyframes never beside a first or last frame, two keyframes never on one 24 fps frame, LTX-2.3's discrete lengths and fps), MiniMax H3 through Ideogram (`prompt_expansion_mode` on reference to video only), Runway's resold models ([their table](#runway-resold-video-models-2026-11-10-re-read-2026-12-23)) and Hunyuan image-to-video (an image, fps 16, 24 or 30, which its row's `values` and required first_frame say first). They used to be quoted and reserved, then refused at submit. Where the endpoint hangs on the images, one function per adapter picks it by the images' roles and refuses (Vidu `endpoint`, fal `route`, Ideogram `mode`), and both the preflight and the submit ask it, so the two can't drift. Images, likewise (the Playground quotes before it generates): TokenHub (Seedream a tier or a size; Hy-Image a size, or a tier and/or ratio, and only tiers and ratios it has; Kling image v3 no negative prompt with an image; Kling and Vidu tiers), Kling (no negative prompt with an image; its tiers), Hunyuan image (four sizes and no seed with an image; a seed only with Revise 0), Ideogram 4.5 (`very_low` needs an image; with a mask no size and at most three other images; precise edit an init image and at most three references beside a mask), Runway (`edit` / `preciseEdit` and `very_low` need an image; a ratio its branch has a size for, and Bria FIBO Edit's only with two images), Stability (outpaint `expand`, search-and-replace `mask_prompt`, inpaint a mask or region, v1 masking an init image), fal (an init image for background removal, vectorize, upscale and outpaint, outpaint `expand`, FLUX 3 tiers, Fill and Erase a mask or region), BFL (FLUX 3 Image at most 4,194,304 pixels with an image; its tiers), Bedrock (Stable Image Core text only), OpenAI (the sizes a model makes), Replicate and Google (their tiers), Luma (jpeg or png), Tripo (an init image; its four views) and Recraft (an init image for background removal and swap). The image handler builds its extras from the same `validator::image_extras` the preflight reads (video: `video_extras`). No rule that reads only the request is left to the submit; what stays there needs the image's bytes: Bedrock Ray 2's keyframe JPEG or PNG and Leonardo's reference PNG, JPEG or WebP (read from the bytes), Runway's data-URI type and 3.3 MB cap, Tripo's upload type, each multipart part's content type (OpenAI, Ideogram, Recraft), PixelLab's drawn palette, and a mask litegen draws from a region on a box row (Ideogram precise edit's three references beside it: drawn only when the region isn't the vendor's window, which needs the init's size; `generate` asks the same preflight with the drawn mask among its roles). The mock adapter (not a vendor) keeps its own checks | router `a_video_preflight_refuses_only_what_every_adapter_it_may_reach_refuses`, `an_image_preflight_refuses_only_what_every_adapter_it_may_reach_refuses`; HTTP `a_request_the_vendor_refuses_across_two_fields_is_refused_at_the_quote_in_its_words`, `a_direct_vendors_two_field_rule_is_refused_at_the_quote_in_its_words`, `a_rule_of_the_endpoint_the_images_choose_is_refused_at_the_quote_in_its_words`, `an_image_rule_the_catalog_cant_say_is_refused_at_the_quote_in_its_words`; adapter `the_image_to_video_rules_are_the_preflights` (Hunyuan); conformance `every_request_a_tokenhub_video_row_takes_reaches_tokenhub`, `a_direct_video_adapter_refuses_at_submit_only_what_its_preflight_refuses` (every generate row of the 13 direct video vendors, rules in `DIRECT_VIDEO_RULES`), `an_image_adapter_refuses_at_submit_only_what_its_preflight_refuses` (every row of the 19 image vendors, regions with their drawn mask, rules in `IMAGE_RULES`): the preflight refuses exactly what the submit refuses | ✅ |
| frames with references | 400 `ref_role_conflict` (param `reference_images`), in either mode, for an image of a role beside one of a role it names in `not_with` (a role-less image counts under `default_role`), at validation, before the quote, the reservation and the last-frame check. Set on the `reference` role of every Vidu row that takes a frame too: `vidu/viduq1`, `vidu2.0`, `viduq2-pro` and TokenHub's `vidu-video-q3-turbo`, `-q2-pro` name `first_frame` and `last_frame`; so does `vidu/viduq4-preview` (2026-12-23, when it got first/last-frame clips), and `tokenhub/vidu-video-q4-preview` names `first_frame`. Vidu takes frames on img2video and start-end2video and references on reference2video, so a mix went to reference2video with the frame as one more reference. The same rule (`first_frame` and `last_frame`) is on the other rows whose vendor takes frames or references, never both, where the adapter (or MiniMax) refused the mix only after the quote and the reservation: Ideogram's `minimax-h3`, `seedance-2`, `seedance-2-5` (frames and references go to different endpoints); TokenHub's `wand-vega-video-1.0-lite`, `minimax-video-h3`, `pixverse-video-v6.0`, `-c1`, `-v5.6`; Runway's resold `gemini_omni_flash_1.1`, `1.2`, `hailuo3`, `seedance2`, `seedance2_fast`, `seedance2_mini`, `seedance2_5`, `seedance2_5_flash`, `seedance2_6`, `wan3`, `wan3_prime`, `happywan`, `happywan_prime`, and `grok_imagine_1_5` and `pixverse_v7` (`first_frame` only: they take no last frame), whose image-to-video branch takes no `references`; MiniMax's seven `MiniMax-H3` video rows (frames and references "cannot be mixed"; minimax.rs sent the mix on); PixVerse's `v7`, `v6`, `c1`, `v5.6`, `v5.5`, whose fusion/ endpoint takes references and no frame. Runway's Kling 4, Kling 4 Flash and Kling O3 take references beside a frame, so they name none. No shipped row's strict aspect-ratio refusal says "unless a reference image goes with it" now. The loader refuses a `not_with` that names an undeclared role, the role itself, or a required role (or sits on one). vidu.rs, tokenhub.rs, ideogram.rs and runway.rs still refuse the mix as a backstop; MiniMax refuses it upstream | loader `a_role_can_name_the_roles_it_is_never_sent_with`, `not_with_names_another_optional_role_of_the_model`; validator `a_role_is_never_sent_with_a_role_it_names_in_not_with`, `a_refused_ratio_suggests_a_reference_only_where_one_may_go_with_the_frame` (the changed rows' strict ratio answer names no reference); HTTP `a_frame_with_a_reference_is_refused_before_it_is_quoted_or_reserved` (every Vidu row with both); adapter `a_frame_with_a_reference_is_refused_before_any_call`; conformance `every_vidu_row_keeps_its_frames_and_references_apart`, `every_other_row_whose_vendor_takes_frames_or_references_keeps_them_apart` (every other video row with a reference role beside a frame role is apart, refused by `validate_video` in both modes, or listed as taking both); OpenAPI `a_role_says_which_roles_it_is_never_sent_with` | ✅ |
| model ids | an id an adapter has no arm for is `ModelNotSupported`, never billed as another model: Runway (image, video, 3D), Leonardo (image, video), Luma (image, video), fal (image, video — `fal/video` is now an arm of its own) and Google image; Google video passes its id through | each adapter's `every_catalog_row_resolves_and_an_unknown_id_does_not` (every row has its own arm) | ✅ |
| sizes | refused, never snapped: a freeform size spec now carries `min_pixels`, `max_pixels` and `max_aspect`, and the GPT Image 2 rows declare OpenAI's (655,360–8,294,400 pixels, 3:1); the OpenAI adapter refuses anything else instead of snapping it | validator `a_size_the_vendor_cannot_make_is_refused_not_snapped`; adapter `gpt_image_2_sizes_follow_the_documented_constraints`; conformance `gpt_image_sizes_carry_every_openai_limit`; OpenAPI `a_freeform_size_documents_the_vendors_pixel_and_aspect_limits` | ✅ |

## Vendor errors (L15)

Once every attempt has failed, the adapter's last error decides what the
caller sees; every error body's `code` is a string (the error's `type` unless
a more specific code exists).

| vendor answer | litegen | body | proof | status |
|---|---|---|---|---|
| 4xx (but 401/403, 408, 429) | 400 `vendor_rejected`, `retryable: false` | `provider_error: {status, code, message}` read from the vendor's error shape (OpenAI `error.{code,message}`, fal `detail[0].{type,msg}`, `{code, message}` envelopes) | HTTP `a_vendors_4xx_is_a_litegen_4xx_that_names_the_vendors_reason` | ✅ wiremock |
| 401 / 403 (litegen's key refused) | 424 `vendor_rejected` | same | — | 🟡 |
| 5xx or no answer | 502 `vendor_error`, `retryable: true` | same | HTTP `a_vendors_5xx_is_a_502_that_says_to_retry` | ✅ wiremock |
| 429 | 429 `vendor_error`, `retryable: true` | same | — | 🟡 |
| timeout | 504 `vendor_timeout`, `retryable: true`, `vendor_job_id` when accepted | — | existing timeout tests | ✅ |
| refused before any call (`InvalidRequest`, `ModelNotSupported`, `PricingUnavailable`) | 400 `validation_error` / `request_unsupported`, `model`, `retryable: false`; does not spend an `Idempotency-Key`; never counts toward the circuit breaker (E9) | message | HTTP `an_adapter_refusal_does_not_spend_its_key`; router `a_refusal_before_any_call_is_not_a_vendor_attempt`, `an_adapter_refusal_does_not_count_against_the_breaker`; existing adapter tests | ✅ |
| no usable credential at call time (`NotConfigured`) | 400 `provider_not_configured`, naming the provider, with the adapter's advice (E9) | message | router `a_missing_credential_is_provider_not_configured`; handler `an_adapters_credential_advice_reaches_the_caller` | ✅ |
| every breaker on a route open, or every provider missing | 502, retryable, naming each skip; does not spend an `Idempotency-Key` (E9b) | message | router `a_route_whose_every_breaker_is_open_answers_a_retryable_502_and_spends_no_key` | ✅ |
| every `code` | a string | — | HTTP `every_error_code_is_a_string`; SDKs `test_a_vendor_rejection_carries_the_vendors_answer_and_whether_to_retry`, `carries the vendor's own answer and whether to retry`; OpenAPI `an_error_documents_the_vendors_own_answer_and_whether_to_retry` | ✅ |

## Prices that match the bill (3D doc §3G, L14)

A row's `pricing.base_cost_usd` is the vendor's price for its default request;
its `pricing.variable_pricing` rules follow the request from there. Rules
apply in order to a running price; a rule applies when every `when` entry
matches the request's facts — each param as sent or its default,
`extra.<field>` for allowlisted vendor fields, and the derived `views`,
`keyframes` and `animations` counts, `duration_seconds` (a keyframe model
without a duration param lasts until its last keyframe, and a video operation
without one as long as its source) and `megapixels`
(width × height ÷ 10⁶ of `size`, 1 when none is sent); a video operation also
has its source clip's `source_seconds`, `source_seconds_started` (rounded up)
and `source_megapixels`. Its one effect is a
price (`usd`), a rate (`per_second_usd`, `per_megapixel_usd`, `per_item_usd` ×
the `per_item` fact) or an adjustment (`multiply`, `add_usd`,
`add_per_item_usd` × the `per_item` fact).
`capabilities::pricing::request_price_usd` prices the `/cost` quote and the
quota reservation (× an image model's `n`), and the router charges the same
unit price per delivered output, so the three agree.

| what | rows | rule | proof | status |
|---|---|---|---|---|
| one price for quote, reservation and charge | every row | `request_price_usd` / `unit_price_usd` | HTTP `an_image_is_priced_by_its_megapixels_and_its_quality`, `a_video_is_priced_by_its_seconds_at_its_resolution`, `a_mesh_is_priced_by_its_multipliers_and_add_ons` (quote = charge); `a_reservation_holds_the_requests_own_price` (402 at the request's price, not the base); unit `capabilities::pricing::tests::*` | ✅ mock |
| the base is the default request's price | every priced row | conformance `every_base_price_is_what_the_rules_charge_for_the_default_request` | ✅ |
| rules are well formed | every row | one effect each; `per_item` with `per_item_usd` or `add_per_item_usd`; a source clip's facts only where the row takes one, a long prompt's tokens only where it takes a prompt; `when` names a param, an allowlisted `extra.<field>` or a derived fact; `per_second_usd` on video, `per_megapixel_usd` on images; nothing negative but `add_usd` | loader `a_pricing_rule_names_one_effect_over_facts_the_request_has` | ✅ |
| per megapixel | `fal/flux-pro` 0.04, `fal/flux-dev` 0.025, `fal/flux-schnell` 0.003, `fal/flux-2` 0.012, `-turbo` 0.008, `-flash` 0.005, `-klein-4b` 0.005 (edits 0.01), `-klein-9b` 0.006 (edits 0.011), `-klein-4b-base` 0.009, `-klein-9b-base` 0.011; the FLUX.2 edits add each input image at its 1 MP ("Input images will be resized to 1MP") | `per_megapixel_usd`, `add_usd` by `references` | fal's `megapixel` price tables (llms.txt); how fal counts or rounds megapixels is undocumented **(unverified)** | 🟡 |
| per second | `runway/gen4.5` 0.12, `runway/gen4-turbo` 0.05; `kling/video-kling-v2-5-turbo`, `-v2-6`, `-v3` by `resolution` / `audio` (2026-11-03; `extra.mode` / `extra.sound` before); `minimax/MiniMax-H3`, `-H3-Max` by `resolution`; `vidu/viduq3-turbo` 0.06 (540p 0.035, 1080p 0.065), `viduq3-pro` 0.10 (540p 0.045, 1080p 0.12), `viduq2-pro-fast` $0.03 + $0.01/s (1080p $0.06 + $0.02/s) (2026-11-09: Vidu's credits a second, `varying_rows_price_the_variant_asked_for`); `fal/ltx-2.3`, `fal/ltx-2.5-pro` and `-fast` by `resolution`; `fal/flux-3.1-video` and `-video-fast` by `resolution` and `references.reference`; `fal/flux-3-extend-video` (0.41, 1080p 0.53) and its draft (0.12) by the seconds added; fal's 62 resold video rows by `resolution`, `audio`, `extra.hdr` and the images sent (`fal_resold_video_rows_bill_what_fal_charges`); `pixverse/v6`, `pixverse/c1` by `resolution` and `extra.generate_audio_switch` | `per_second_usd` (+ `add_usd`) | each row's quoted vendor rate | 🟡 |
| fixed tiers | `pixverse/v5` (5 s / 8 s × resolution), `pixverse/v5-multi-transition` (1–10, 15, 20, 25, 30 s × resolution), `ideogram/ideogram-4-5-precise-edit` (quality), `hunyuan/hunyuan-video-i2v` (480p 2 credits, 720p and 1080p 5) | `usd` by value | rows' quoted tables; conformance `a_480p_hunyuan_image_to_video_job_is_billed_at_two_credits` | 🟡 |
| multipliers and add-ons | `fal/recraft-v3` vector style ×2, `fal/hyper3d-rodin` HighPack ×3, `fal/hunyuan3d-v2` textured ×3, `fal/hunyuan3d-v3.1-pro` +$0.20 each for PBR, views, a face count, `fal/tripo-h3.1-multiview` $0.20 untextured; the 2026-12-23 mesh rows by texture, texture size, geometry and references | `multiply`, `add_usd`, `usd` | fal llms.txt quotes | 🟡 |
| by the clip an operation is given | 26 rows on fal, xAI, Alibaba and BFL (`pricing::priced_by_source`; 2026-12-23) | `add_per_item_usd` × `source_seconds`, or `per_second_usd` on an edit as long as its source; the quote reads and measures the clip as the generation does, and the extras both price record what was measured. The clip is as long as it plays (`ffprobe`'s length), its other length claims must agree within 0.25 s, and the bytes measured are the bytes sent (design: `specs/2026-12-23-source-priced-clips-design.md`) | conformance `an_operation_billed_by_its_clip_costs_what_the_vendors_example_says` (each vendor's own worked examples), `an_operation_billed_by_its_clip_takes_what_the_vendor_takes`; HTTP `an_edit_priced_by_its_source_is_quoted_and_charged_by_the_clip_it_is_given`, `a_clip_an_edit_cant_be_priced_by_is_refused_at_the_quote_as_at_the_generation`; `video_probe::tests::a_priced_clip_*` | ✅ mock |
| by a long prompt | 28 rows whose vendor bills text by the token: OpenAI's and Google's image models, MiniMax H3 Image, and on fal GPT Image, Nano Banana 3, 2.1 and Lite, MAI-Image, MiniMax H3 Image and Gemini Omni Flash 1.2 | `add_per_item_usd` × `prompt_tokens_over_1000`: the UTF-8 bytes of the prompt, the negative prompt and `extra.system_prompt` over 4, past the first 1,000, which are part of the base; an estimate | the vendors' text input rates: conformance `a_model_billed_by_the_token_charges_for_a_long_prompt`; HTTP `a_long_prompt_is_quoted_held_and_charged_alike` (quote = charge) | ✅ mock |
| per clip | `tripo/animate` $0.10, `meshy/animate` $0.06 | `per_item_usd` × `animations` | Tripo pricing; Meshy provisional | 🟡 |

PixVerse states "225 Credits = USD 1" (2026-10-30); its rows were priced at
$0.01 a credit from a page that is now gone, so every PixVerse price fell to
that reference. Not converted, for want of a re-readable formula: BFL's FLUX.2
rows (its price page renders the numbers client-side), MiniMax Hailuo's
per-clip tiers and Vidu's other resolutions.

## Request headers

Headers every billed POST (`/v1/images/generations`, `/v1/videos/generations`,
`/v1/models3d/generations`) honours, whatever the model. They reach no vendor.

| header | rule | proof | status |
|---|---|---|---|
| `Idempotency-Key` | 1–255 visible ASCII characters, scoped to the caller's org, app and key. Same key + same request (method, path, canonical body) within 24 h: the stored response, byte for byte, with `Idempotent-Replayed: true`, and nothing runs or bills. Same key + another request: 409 `idempotency_key_reused`. Same request still running: 409 `idempotency_request_in_progress` with `Retry-After`. A request refused before any vendor call (validation, auth, quota, unconfigured provider) does not spend the key. A record in progress is held with a 2-minute lease its replica renews while the request runs (migration 030): once the lease lapses (the replica died), the retry runs; a record without one (from before 030, or an older replica's during a rolling upgrade) is abandoned after 15 min. Every billed POST, with a key or without one, runs to its end in a task of its own: a client that hangs up mid-call does not cancel the vendor call, the request is charged only if it succeeds, its reservations are settled, and it shows in the request log, `GET /v1/generations` and the key's webhook as if the client had stayed. | HTTP: `tests/idempotency_api.rs` (all three families replay with one vendor job and one log row; conflict; unspent key on a validation error; malformed key; a timed-out call replayed as its 504; `a_client_that_hangs_up_without_a_key_leaves_nothing_reserved`). Drop guards: `an_unsettled_guard_releases_its_reservations_when_dropped`, `an_unsettled_quota_hold_is_given_back_when_dropped`; span: `a_billed_request_keeps_its_span_in_its_own_task`. leases: `an_idempotency_key_whose_request_died_is_free_once_its_lease_lapsed`, `a_renewed_idempotency_key_stays_in_progress`, `an_idempotency_key_held_without_a_lease_keeps_the_15_minute_rule` (SQLite and Postgres), HTTP `a_keyed_request_holds_its_idempotency_key_with_a_lease_it_renews` (`tests/reservations_api.rs`). storage: `a_finished_request_replays_and_a_new_body_conflicts`, `a_released_key_can_run_again`, `a_record_older_than_a_day_is_forgotten_and_a_stale_run_abandoned`, `racing_first_requests_start_exactly_once`, Postgres `idempotency_records_against_postgres`. hashing: `a_json_body_hashes_the_same_whatever_its_layout`, `a_multipart_body_hashes_the_same_whatever_its_boundary`, `keys_belong_to_their_owner`. wire: `every_billed_post_documents_its_idempotency_key`. SDKs: `idempotencyKey` (TS `Idempotency-Key` tests), `idempotency_key` (Python, sync and async). | ✅ |

**Vendor calls are never re-sent once they may have been billed** (L1). A call
that ran past `server.vendor_timeout_secs` (default 120) answers 504
`vendor_timeout` with the vendor's job id when it had accepted one, and is
neither retried nor handed to the next deployment. A failure after an adapter
recorded the vendor's job id is not retried either, and a route goes on to its
next deployment only when that vendor says itself that the job came to nothing.
Proof: `a_timed_out_attempt_is_never_sent_again`,
`a_deployment_that_timed_out_does_not_fall_through_to_the_next`,
`a_job_the_vendor_accepted_is_never_sent_again`,
`a_route_goes_on_after_a_job_only_on_its_vendors_word_that_it_came_to_nothing`, and
`a_timed_out_vendor_call_is_never_resent` over HTTP with `mock/slow-image`
(one vendor call). Every image adapter that polls records the job id the moment
the vendor accepts it — bfl, kling, hunyuan, leonardo, luma, replicate, runway —
each asserted in its own polling test.

## Response headers (L19)

Every one is exposed to cross-origin scripts (`api::cors`), so a browser SDK
reads what a server-side one does. The SDKs hand every response to
`onResponse` / `on_response`, read these with `readResponseMeta` /
`response_meta`, and put an error's headers on `LiteGenAPIError.headers`.

| header | when | SDK field | proof | status |
|---|---|---|---|---|
| `X-Litegen-Dropped-Params` | `strict: false` dropped params | `droppedParams` / `dropped_params` | cors `a_browser_can_read_every_header_the_sdks_report`; TS and Python L19 contract tests | ✅ |
| `X-RateLimit-Limit`, `-Remaining`, `-Reset` (Unix seconds) | a key with an rpm limit | `rateLimit` / `rate_limit` | same | ✅ |
| `Idempotent-Replayed: true` | a stored answer replayed for an `Idempotency-Key` | `idempotentReplayed` / `idempotent_replayed` | same | ✅ |
| `Retry-After` | a 429 or 503 | `retryAfterMs` / `retry_after` | same | ✅ |
| `X-Litegen-Conversion-Losses`, `Content-Disposition` | a mesh conversion | `models3d.convert` | cors test; existing convert tests | ✅ |

A browser may send every header the SDKs set — `Idempotency-Key`,
`X-Litegen-Org-Id`, `X-Litegen-App-Id`, `X-Litegen-End-User`,
`X-Litegen-Tags`, `X-CSRF-Token`, `X-Litegen-Strict` — with every method they
use, PUT included (`a_browser_may_send_every_header_the_sdks_set_with_every_method_they_use`).

The SDKs' default timeouts cover the server's worst case: a request waits 6.5
minutes (three vendor attempts of up to 120 s), a poll 2 h 5 min (past the
poller's 2 h reap age).

## Request metadata (L17)

`metadata` is the caller's own labels for a call, on every generation
(image, video, 3D) and on segmentation. It never reaches a vendor.

| what | rule | proof | status |
|---|---|---|---|
| shape | a JSON object of string values; keys of 1–64 letters, digits, `_`, `.` and `-` (`param_out_of_range` otherwise); at most 1 KB as JSON (`param_too_long`); refused before billing | HTTP `a_jobs_metadata_is_kept_echoed_and_splits_logs_and_spend` | ✅ mock |
| kept | on the generation row as `metadata.request.metadata`, and on the request log as its `metadata` | same; Postgres `metadata_filters_and_refund_claims_against_postgres` | ✅ |
| echoed | `metadata` on the image, video, 3D and segmentation answers, at submit and on every read; webhooks carry the row, so `metadata.request.metadata` | same; poller `the_terminal_webhook_carries_the_callers_metadata`; handler `a_cancel_refunds_the_job_and_sends_its_webhook` | ✅ |
| filters | `metadata.<key>=<value>` on `GET /v1/logs` and `GET /v1/stats`, repeatable, every pair held; a key metadata cannot hold is a 400 | HTTP (sqlite, with an app) and Postgres (with and without one); SDKs `logs.list({ metadata })` / `stats.get({ metadata })`, Python `metadata=` (sync and async) | ✅ |

## Cancelling and refunds (L18)

`PATCH /v1/generations/{id}` with `{"status": "cancelled"}` cancels the row,
asks the vendor to stop (waiting up to 5 s for its answer), and reports
`vendor_cancelled`: true only when the vendor took it. A job that is
cancelled or fails — at any observer: the poller, a reap, a client's poll, a
cancel — gives back what it was billed at submit, once: the key's quota, the
limits of every principal it was charged against (recorded on the row at
submit as `billing.limits`), and the row's and log's `cost_usd`, so `usage`
and `/v1/stats` read 0. A cancel also sends the terminal webhook.

What the gateway's operator lets the org use (`billing.org_cap`) counts what a
vendor may bill the gateway for, so it gets the price back only on the vendor's
word that it made nothing, or bills nothing (`providers::Made`): a job it says
has failed, unless its documents say that it may bill such a failure (each
adapter quotes them); a cancel whose answer says that the job never ran
(`CancelOutcome::NeverRan`: fal's 200 `OK`, Replicate's `aborted` or a
`started_at` of null, Alibaba's 200); or a cancel that found the job over, or a
vendor that can't stop one, when it then says that the job had failed. What a
row says of a job is a round of the poller behind, so it decides nothing
(`a_cancelled_job_counts_where_its_vendor_may_bill_for_it`,
`a_cancel_that_finds_the_job_over_takes_its_vendors_word`,
`a_result_nobody_gets_counts_where_its_vendor_made_it`,
`an_image_nobody_gets_counts_where_its_vendor_made_it`,
`every_jobs_end_says_what_its_vendor_made`,
`only_the_vendors_word_gives_back_what_the_operator_lets_an_org_use`).

| vendor | cancel | `vendor_cancelled: true` when | proof | status |
|---|---|---|---|---|
| fal (video and 3D) | `PUT {response_url}/cancel` | 200 `OK` or 202 `CANCELLATION_REQUESTED`; 400 `ALREADY_COMPLETED` and 404 are false | `cancel_puts_to_the_jobs_queue_url_and_maps_fals_four_answers` (video), `cancel_maps_fals_four_answers` (3D) | ✅ wiremock |
| Replicate (video) | `POST /v1/predictions/{id}/cancel` | 2xx, unless the prediction it returns had already `succeeded` or `failed`; the reference documents no response **(unverified)** | `cancel_posts_to_the_predictions_cancel_endpoint` | 🟡 wiremock |
| Runway (video and 3D) | `GET /v1/tasks/{id}`, then `DELETE` only a task still `PENDING`, `THROTTLED` or `RUNNING` (the DELETE would delete a finished one, refunding nothing) | 204 | `cancel_deletes_a_task_that_has_not_finished`, `cancel_leaves_a_finished_task_alone_and_reports_one_that_is_gone` (video), `cancel_stops_a_running_task_and_leaves_a_finished_one` (3D) | ✅ wiremock |
| Alibaba (video) | `POST /tasks/{id}/cancel` | 200, which only a task still `PENDING` gets | `only_a_queued_task_can_be_cancelled` | ✅ wiremock |
| mock video | always taken | always | HTTP `a_cancelled_job_is_stopped_at_the_vendor_and_refunded` | ✅ |
| mock 3D and every other vendor | none wired | never | HTTP `a_failed_job_is_refunded_and_a_vendor_without_a_cancel_says_so` | — |

| refund | proof | status |
|---|---|---|
| on cancel: quota, row and log cost, stats | HTTP `a_cancelled_job_is_stopped_at_the_vendor_and_refunded`; handler `a_cancel_refunds_the_job_and_sends_its_webhook` | ✅ |
| on failure seen by a client's poll | HTTP `a_failed_job_is_refunded_and_a_vendor_without_a_cancel_says_so` (`mock/priced-fail-3d`, $0.25) | ✅ |
| on a reap, once however many observers settle it | poller `a_reaped_job_is_refunded_once` | ✅ |
| limits of every principal charged | management `a_cancelled_job_refunds_every_principal_it_was_charged_against` | ✅ |
| the claim, in Postgres | `metadata_filters_and_refund_claims_against_postgres` | ✅ |

## Dashboard Playground controls (Task 43)

Every request field a catalog row can take has a control in the Playground
(`dashboard/src/playground/`): a structured param edits a draft that
`wireValue` turns into the wire form, and a half-filled one is not sent; a
complete one goes as typed. Single mode runs image, segmentation
(`/v1/images/segmentations`), video and 3D models; Compare mode compares image
and 3D generation. Before Generate, the exact body goes to the family's quote
route (`/v1/{images,videos,models3d}/cost`, which validates as the generation
does and calls no vendor): a refusal holds Generate back in the server's words
(E11b; vitest `server-check.test.ts`, e2e `Single Mode: an operation with no
mesh to work on is held back, in the server's words`). The page keeps no copy
of the server's rules.

| field | control | proof | status |
|---|---|---|---|
| `region` | x / y / width / height in pixels of the input image | vitest `sends a region only once all four sides are whole pixels`; e2e `a region edit sends the box, the mask growth and the kept pixels` (`mock/region-image`) | ✅ mock |
| `mask_grow_px`, `preserve_unmasked`, `feather_px` | offered as `GET /v1/models/{id}` serves them in `litegen_params`, with their bounds (a model that takes a mask or a region; no catalog param declares them); the page derives none | vitest `takes each field and its bounds from litegen_params`, `derives nothing from the model's shape`; same e2e | ✅ mock |
| `expand` | pixels per side, up to `max_px` | vitest `sends the sides of an expand that grow…`; e2e `an expand sends the sides that grow` (`mock/expand-image`) | ✅ mock |
| `layout` | rows of kind, word or prompt, and a box as fractions, sent as typed once its four numbers are set; a box off the canvas is held back in the server's words | vitest `sends layout boxes as typed fractions…`; e2e `layout boxes go as fractions…` (`mock/layout-image`) | ✅ mock |
| `palette` | colour swatches, up to `max_colors`, sent as typed | vitest `sends a palette as typed…`; e2e `a palette constrains the pixel art…` (`mock/pixel-art-image`) | ✅ mock |
| `background`, `output_format`, `views`, `skeleton`, `joint_naming`, `camera`, `replace`, `direction` | the generic select or set | e2e `background and output format go as chosen`, `multiview views go as the set ticked`, `a mesh of mine is rigged…`, `a clip runs with its camera, audio and loop…` | ✅ mock |
| `duration_seconds` with listed `values` | only the listed lengths | e2e `a clip runs with its camera, audio and loop, at a listed length` (`mock/sprite-video`) | ✅ mock |
| `audio`, `loop` | checkboxes | same | ✅ mock |
| keyframe `reference_images[].time_s` | a time beside each keyframe image; blank lets the model spread them | vitest `sends each keyframe its time, and no other role one`; e2e `keyframes go with the times they are pinned at` (`mock/keyframe-video`) | ✅ mock |
| 3D `view-*` `reference_images` | an upload or URL row per view the model declares; Generate is held while the server's check refuses the body (`check_multiview_refs`: an input image beside views, views without the front, a gap in a model's `view_order`), in its words | e2e `Single Mode: multiview-to-3D from uploaded views, each under its own side` (`mock/all-params-3d`: "needs a view-front image", "not both") | ✅ mock |
| `source_model`, `source_video` | a picker of the caller's completed generations of that kind (by id), a pasted id, or a URL with its format | vitest `sends a source by generation id or URL…`; e2e `a mesh of mine is rigged, then animated…`, `a clip of mine is picked by generation id to extend, then to retake…` | ✅ mock |
| `time_range` | from / to in seconds, sent as typed | vitest `sends a time range as typed once both ends are numbers…`; same e2e (`mock/retake-video`) | ✅ mock |
| `animations` | rows of preset or motion prompt, name, loop, in place; a typed name goes as typed, a blank one not at all: the server names the clip (`mock:walk` → `walk`) and judges a typed name | vitest `sends a clip name as typed, and none for a blank one…`; same e2e (`mock/animate-3d`: sent unnamed, delivered `walk`) | ✅ mock |
| segmentation `prompts` | rows of point, box or text, of the kinds the model takes; which go together is the server's to say (a text prompt mixed with a point is refused at submit, in its words) | vitest `builds a segmentation request…`; e2e `an image is segmented by a point and a box…` (`mock/segment-image`) | ✅ mock |
| provider passthrough `extra` | one row per `extra_allowlist` key; a key typed in `extra_params` gets a control of its type (listed values, yes/no, a number) and goes as that type (fal FLUX's `safety_tolerance` as the string `"2"`), an untyped one as JSON where its text parses | vitest `typed passthrough fields (extra_params)` | ✅ mock |
| results | an image, a clip (a GIF as an image), masks with scores and boxes, or the 3D inspector with the scene manifest, clips and the vendor's `original` file | vitest `scene-manifest.test.ts`; e2e above (`playground-video`, `playground-masks`, `playground-mesh-scene`, `playground-mesh-clips`) | ✅ mock |
| model detail | `task`, every served capability flag, and the catalog facts (keyframes, durations, region input, mask convention, kept pixels, texture resolutions, layout and prompt kinds, lifecycle); segmentation's own endpoint and an operation's source in the copied curl | vitest `the catalog fields the drawer shows`, `segmentation and operation models`; e2e `states an operation's task, and a keyframe model's keyframes and lengths` | ✅ mock |

## Image / Video

Row inventory generated 2026-08-27, recounted 2026-10-30 (the same query, read with the `yaml` package), via:

```python
import glob, yaml, collections
rows = collections.defaultdict(set)
for f in sorted(glob.glob('models/*.yaml')):
    doc = yaml.safe_load(open(f))
    for m in doc.get('models') or []:
        for name, spec in (m.get('params') or {}).items():
            rows[(m['media_type'], name, spec.get('kind'))].add(m['id'])
for (media, name, kind), ids in sorted(rows.items()):
    print(f"{media}\t{name}\t{kind}\t{len(ids)}\t{sorted(ids)[0]}")
```

Output — 24 rows, all reproduced below (9 image, 8 model3d, 7 video; the
model3d rows are re-tabulated in the dedicated 3D section further down, not
repeated here):

```
image   aspect_ratio     aspect_ratio  29  bfl/flux-kontext-max
image   guidance_scale   float         13  fal/auraflow
image   negative_prompt  string        25  fal/sd35-medium
image   quality          string         6  ideogram/ideogram-4-5-precise-edit
image   seed             seed          49  bfl/flux-2-klein-9b
image   size             size          35  bfl/flux-2-klein-9b
image   steps            int           12  fal/auraflow
image   strength         float          5  leonardo/diffusion-xl
image   style            string        10  fal/recraft-v3
video   aspect_ratio     aspect_ratio  26  bytedance/doubao-seedance-1-0-pro-250528
video   duration_seconds float        39  bytedance/doubao-seedance-1-0-pro-250528
video   duration_seconds int            4  minimax/MiniMax-H3
video   fps              int            4  fal/ltx-2.3
video   negative_prompt  string         4  kling/video-kling-v2-5-turbo
video   resolution       string        31  bytedance/doubao-seedance-1-0-pro-250528
video   seed             seed          13  bytedance/doubao-seedance-1-0-pro-250528
```

### fal adapters (audit 2026-10-30)

| behaviour | rule | proof | status |
|---|---|---|---|
| owned fields | `extra` adds an endpoint's knobs but never replaces `prompt`, `image_size`, `seed`, `image_url`, `duration`, …; `num_images` and `sync_mode` are never sent (fal bills every image it makes; litegen keeps one) | `extra_cannot_replace_what_litegen_sends_and_num_images_is_never_sent` (image), `extra_cannot_replace_what_litegen_sends` (video) | ✅ wiremock |
| no second billed run | a send that may have reached fal, and any result download after a 2xx, is never retried; a sync 5xx follows `X-Fal-Needs-Retry` | `a_result_that_will_not_download_after_fal_ran_is_never_run_again`, `fals_errors_are_read_whole_whatever_their_shape` | ✅ wiremock |
| errors | every fal error shape (a `detail` array, a `detail` string with `error_type`, a gateway page) is read whole before its status is judged | same; video `fals_verdicts_fail_the_job_and_a_gateway_page_is_asked_again` | ✅ wiremock |
| queue URLs | the URLs fal returned only when they are on the configured base; else rebuilt with the app id (a URL with the endpoint path is a 405) | `a_job_is_polled_and_cancelled_at_the_configured_base_by_its_app_id` | ✅ wiremock |
| verdicts | `COMPLETED` with `error`, or a result answering the model's error, fails the job on every arm; a gateway page is asked again | `fals_verdicts_fail_the_job_and_a_gateway_page_is_asked_again` | ✅ wiremock |
| result downloads | public addresses only, at most 64 MiB, no redirects | `a_result_is_fetched_only_from_a_public_address` | ✅ |
| hosts | fal's quick image models run on its sync host (`https://fal.run`, or `options.sync_api_base`); `api_base` is the queue host that video, 3D and the resold image models share | `images_run_on_fals_sync_host_beside_its_queue_host`, `resold_models_run_on_fals_queue_host` | ✅ |
| health | every fal adapter checks the key by asking the Platform API for a price (`/v1/models/pricing`), or, through a proxy, the queue for a request that can't exist | `a_key_is_checked_by_asking_the_price_of_one_endpoint`, `a_proxy_api_base_keeps_the_key_off_fals_own_platform_api` (image, video, 3D) | ✅ wiremock |

### Google and OpenAI image adapters (audit 2026-10-30)

`extra` is filtered to the model's allowlist in both modes: strict refuses
another key (`extra_key_unsupported`), lax drops it and reports `extra.<key>`
in `X-Litegen-Dropped-Params` (`extra_lax_keeps_only_allowlisted_keys_and_reports_the_rest`).

| behaviour | rule | proof | status |
|---|---|---|---|
| one image asked for | Google sends no `candidateCount`, OpenAI `n: 1` on both paths: litegen returns and bills one | `one_image_is_asked_for_and_extra_cannot_replace_what_litegen_sets` (Google), `one_image_is_asked_for_and_extra_cannot_replace_what_litegen_sends` (OpenAI) | ✅ wiremock |
| owned fields | `extra` never replaces `model`, `prompt`, `n`, `size`, `quality`, `responseModalities`, `imageConfig`, …, nor puts a key of its own in Google's `imageConfig`; an allowlisted `moderation` goes on OpenAI's multipart edit too since 2026-12-23 (the endpoint took none before) | same | ✅ wiremock |
| the final image | Google's last non-`thought` image; with none, `finishReason` / `blockReason` is the error, with Google's answer | `the_last_finished_image_is_kept_and_a_refusal_says_why` | ✅ wiremock |
| reference types | a Google reference's `mimeType` is its bytes' type | `a_reference_is_labelled_with_its_real_type` | ✅ wiremock |
| no second billed call | a call that timed out may have run: only a connection that never opened is retried | `a_timed_out_call_is_never_sent_again` (Google, OpenAI) | ✅ wiremock |
| OpenAI URLs | built from the API root `api_base` (`https://api.openai.com/v1`; a generations URL still names the same root), health check included | `every_url_is_built_from_the_configured_root` | ✅ wiremock |
| result downloads | OpenAI's legacy URL results: public addresses only, at most 64 MiB | `a_result_url_is_fetched_only_from_a_public_address` | ✅ |
| catalog | `gemini-3.1-flash-lite-image` takes no `imageSize` (1K only); every Google and OpenAI row names its docs page; OpenAI rows take `safety_identifier` (`user` is deprecated) | `gemini_flash_lite_image_takes_no_image_size`, `every_google_and_openai_row_names_its_docs_url`, `openai_rows_take_a_safety_identifier` | ✅ |
| drift | a model the vendor's own page or spec says "was shut down" is not live (Veo 3.1 previews, `gpt-image-1`); Google's "(Shut down)" rows are skipped; OpenAI's deprecations page is a `lifecycle` source, and its spec's `x-openai-enum-deprecations` says which ids are gone (2026-12-23) | `scripts/model-drift/test/{shutdown,google}.test.mjs` | ✅ |

### ByteDance, MiniMax and Vidu adapters (audit 2026-10-30)

| behaviour | rule | proof | status |
|---|---|---|---|
| a last frame needs a first | Vidu img2video would use a lone last frame as the start; BytePlus requires two `image_url`s with roles: refused, nothing sent | `a_last_frame_without_a_first_is_refused_before_any_call` (Vidu, ByteDance) | ✅ wiremock |
| frame types | a base64 frame is a `data:` URI of its bytes' own type (all five adapters) | `a_base64_frame_is_sent_with_its_own_type`, `an_image_request_sends_only_what_its_endpoint_takes`, `frames_go_with_their_own_type_and_only_the_fields_their_mode_takes`, `the_answer_comes_inline_and_a_reference_goes_with_its_own_type` | ✅ wiremock |
| only what the endpoint takes | Vidu sends `aspect_ratio` only to text2video and reference2video; MiniMax S2V-01 gets no `duration`/`resolution`; Hailuo first-and-last-frame requests get no `fast_pretreatment`; MiniMax image gets no `n` | same; `subject_to_video_sends_no_duration`, `one_image_is_asked_for` | ✅ wiremock |
| Hailuo lengths | 6 or 10 s, and only 6 s at 1080P: any other length is refused | `a_hailuo_length_it_cannot_make_is_refused` | ✅ |
| owned fields | `extra` cannot replace `model`, `prompt`, `content`, `images`, `response_format`, … (Seedream's `response_format` is no longer allowlisted) | the tests above; conformance `seedream_rows_do_not_allowlist_response_format` | ✅ |
| honest endings | a success with no URL or file is `failed`; a finished job reads 100; BytePlus `cancelled`/`expired` and MiniMax's failed file lookups say so (a lookup failure is retried) | `a_finished_task_reads_100_and_says_why_it_ended`, `a_success_without_a_url_fails_and_a_finished_job_reads_100`, `a_success_without_a_file_fails_and_a_failed_lookup_is_retried` | ✅ wiremock |
| no second billed submit | a submit that timed out is never sent again | `a_timed_out_submit_is_never_sent_again` (all five) | ✅ wiremock |
| catalog | no Vidu row allowlists `off_peak` (48 h, against litegen's 2 h reap) or `style`; Q2's bodies have no `bgm`/`movement_amplitude`; Q1 takes 3:4 and 4:3; H3-Max takes ≤ 9 reference images; every row names its docs page | `vidu_rows_allowlist_only_fields_their_bodies_take`, `vidu_3_4_and_4_3_are_only_advertised_for_q1_and_q2_models`, `minimax_h3_max_has_no_2k_no_4s_and_takes_references`, `every_bytedance_minimax_and_vidu_row_names_its_docs_url` | ✅ |
| drift | BytePlus's restructured model list and pricing are read again (the check failed with exit 2); glued "new" badges and blockquote notes are not content | `scripts/model-drift/test/bytedance.test.mjs` | ✅ |

### Kling, PixVerse, Hunyuan and Luma adapters (audit 2026-10-30)

| behaviour | rule | proof | status |
|---|---|---|---|
| what a model cannot make | refused before any call or upload: a lone last frame (Kling, PixVerse); a PixVerse last frame outside c1, v6, v5.6 and v5 (v3.5 and v4.5 carry no `last_frame` role); a Kling 2.5 Turbo / 2.6 last frame below 1080p; a duration the model does not take (Kling 5 or 10 s and whole seconds; PixVerse v3.5 to v5 5 or 8 s, v5.5 and v5.6 5, 8 or 10 s, and no 8 s (v3.5, v4.5) or 10 s (v5.5, v5.6) at 1080p; Luma 5 or 9 s); a Luma loop with a last frame | `what_a_model_cannot_make_is_refused_before_any_call` (Kling), `what_a_model_cannot_make_is_refused_before_any_upload` (PixVerse), `what_luma_cannot_make_is_refused_before_any_call` | ✅ wiremock |
| only what the endpoint takes | Kling sends `aspect_ratio` to text-to-video only, PixVerse to text-to-video and fusion/; PixVerse's transition and fusion bodies have no `generate_multi_clip_switch`; Luma never sends `camera_motion`; Kling image sends `n: 1`, its subject reference as `image_reference: "subject"`, and refuses a negative prompt with a reference | `only_text_to_video_gets_an_aspect_ratio`, `the_transition_body_has_only_what_transition_takes`, `camera_motion_is_never_sent_as_a_field`, `one_image_is_asked_for_and_a_subject_is_sent_as_one`, `a_negative_prompt_with_a_reference_is_refused` | ✅ wiremock |
| owned fields | `extra` never replaces the fields each adapter writes (model, prompt, frames, duration, quality, …) | the tests above | ✅ wiremock |
| Hunyuan seed | a seed is 1 to 2147483647 (`Seed`: unset is random, a positive seed is fixed); it has no effect while `Revise` is on, the default, and never with a reference image | `only_a_positive_seed_is_sent`; conformance `hunyuan_image_seeds_are_positive` | ✅ wiremock |
| retries | a submit the vendor turned away (Kling 1302–1304 and 5000–5002, PixVerse 500010, 500044, 500069 and 712008, Luma 429, Tencent `InternalError`, `RequestLimitExceeded` and `ServiceUnavailable`) may be sent again; one that may have run is not | `a_rate_limited_submit_may_be_sent_again`, `a_turned_away_submit_may_be_sent_again` (Kling); `a_submit_turned_away_at_the_limit_may_be_sent_again` (PixVerse); `an_error_says_luma_s_detail_and_a_rate_limit_may_be_sent_again`; `a_passing_tencent_error_is_asked_again_and_a_verdict_is_not` | ✅ wiremock |
| honest polls | a poll error is an error that says whether to ask again (Kling, PixVerse `ErrCode`); PixVerse status 7 and 8 say which; a success without a URL fails; a failed Hunyuan image job gives `JobErrorMsg` | `a_poll_error_is_an_error_that_says_whether_to_ask_again`, `a_poll_error_is_an_error_and_a_failure_says_which`, `a_failed_job_says_why` | ✅ wiremock |
| hosts | Kling's default host is `https://api-singapore.klingai.com` | `the_default_host_is_kling_singapore` | ✅ |
| catalog | `hunyuan/hunyuan-image-3` is retired (its aiart actions were deleted 2026-09-22); a 480p Hunyuan I2V job bills its 2 credits; PixVerse prompts stop at 2048 (img/; V7's pages give no limit), v3.5 to v5 list 5 and 8 s, and no row allowlists `negative_prompt`, `motion_mode`, `style` or `template_id`; Hunyuan video is 5 s only; every Luma video row takes `loop` and a 3–5000-character prompt; every row of the four vendors names its docs page | `no_retired_model_ids_are_advertised`, `pixverse_v4_5_and_v3_5_take_no_last_frame`, `pixverse_prompts_stop_at_the_image_endpoint_s_2048`, `pixverse_v5_and_older_take_five_or_eight_seconds`, `pixverse_allowlists_name_only_fields_their_endpoints_bill_flat`, `hunyuan_video_rows_are_five_seconds_only`, `every_luma_video_row_takes_loop`, `luma_video_prompts_are_three_to_five_thousand_characters`, `every_kling_pixverse_hunyuan_and_luma_row_names_its_docs_url`, `a_480p_hunyuan_image_to_video_job_is_billed_at_two_credits` | ✅ |

### Runway, Leonardo and Replicate adapters (audit 2026-10-30)

| behaviour | rule | proof | status |
|---|---|---|---|
| owned fields | `extra` adds a vendor's knobs but never replaces what litegen sends: Runway's `model`, `promptText`, `ratio`, `promptImage`, `duration`, `seed`, `referenceImages`; Leonardo's `modelId` (no longer allowlisted: it would run any Leonardo model at Diffusion XL's price), `prompt`, `num_images`, `width`, `height`, `model`, `resolution`, `duration`; Replicate's `input` fields | `extra_cannot_replace_what_litegen_sends` (Runway image and video, Leonardo video, Replicate video), `one_plain_image_is_asked_for_and_extra_cannot_replace_what_litegen_sends` (Leonardo image), `the_input_says_what_each_model_takes_and_extra_cannot_replace_it` (Replicate image) | ✅ wiremock |
| Leonardo images | one image (`num_images` defaults to 4) and Alchemy off unless `extra.alchemy` asks (it defaults on and makes the output 1.75× `size`) | `one_plain_image_is_asked_for_and_extra_cannot_replace_what_litegen_sends` | ✅ wiremock |
| references | a Runway reference is a URL or a data URI of a JPEG, PNG or WebP of at most 5,242,880 characters (no GIF); a Leonardo upload names the image's own `extension`; a Replicate data URI has its bytes' type; anything a vendor cannot take is refused before any call | `a_reference_goes_with_its_own_type_and_one_runway_cannot_take_is_refused`, `a_frame_goes_with_its_own_type_and_one_runway_cannot_take_is_refused`, `a_reference_goes_up_as_its_own_type_and_a_gif_is_refused`, `the_input_says_what_each_model_takes_and_extra_cannot_replace_it` | ✅ wiremock |
| Replicate strength | img2img strength is `prompt_strength` | `the_input_says_what_each_model_takes_and_extra_cannot_replace_it` | ✅ wiremock |
| no second billed submit | a submit that timed out is never sent again; a 429 or 5xx was turned away and may be; Leonardo's errors carry its status | `a_timed_out_submit_is_never_sent_again_and_a_rate_limited_one_may_be` (Runway), `a_turned_away_create_says_so_and_a_timed_out_one_is_never_sent_again` (Leonardo), `a_timed_out_create_is_never_sent_again_and_a_throttled_one_may_be` (Replicate) | ✅ wiremock |
| honest polls | a poll error is that error, not a job still running (a 5xx or 429 inside an image call is asked again); Runway's `progress` is a fraction; Replicate's `aborted`, or a status outside its enum, is an ending; a success without an output (Runway, Replicate) or without `motionMP4URL` (Leonardo) fails | `a_poll_error_is_an_error` (Runway, Leonardo images), `a_poll_says_what_runway_said`, `a_poll_says_what_leonardo_said`, `an_aborted_prediction_is_an_ending`, `an_aborted_unknown_or_empty_prediction_fails` | ✅ wiremock |
| Replicate polls | at the configured `api_base` only, never at the `urls.get` a response names (the key would go to that host) | `a_prediction_is_polled_only_at_the_configured_base` | ✅ wiremock |
| model ids | `replicate/video` has its own arm and an unknown id is refused, not run as AnimateDiff | `every_catalog_row_resolves_and_an_unknown_id_does_not` | ✅ |
| result downloads | images are fetched without the key, from public addresses only, at most 64 MiB | `a_result_is_fetched_only_from_a_public_address` (Runway, Leonardo, Replicate) | ✅ |
| catalog | gen4.5 takes no `outputFormat` / `proresProfile` (other containers at a surcharge); gen4-turbo's prompt is optional and an empty one is not sent; Diffusion XL allowlists no `modelId` or `contrast`; Motion 2.0 says it is sent at 720p; every row names its docs page | `runway_gen4_5_returns_only_the_mp4_it_prices`, `runway_gen4_turbo_takes_an_optional_prompt`, `gen4_turbo_without_a_prompt_sends_no_prompt_text`, `leonardo_diffusion_xl_cannot_name_another_model_or_a_phoenix_knob`, `leonardo_motion2_says_it_is_sent_at_720p`, `every_runway_leonardo_and_replicate_row_names_its_docs_url` | ✅ |

### Runway resold image models (2026-11-10, re-read 2026-12-23)

Twenty-five third-party models on `POST /v1/text_to_image` (`image/runway.rs` `RESOLD`), each sent its own branch of the request union, and two one-image tools on endpoints of their own (`TOOLS`).

| behaviour | rule | proof | status |
|---|---|---|---|
| `aspect_ratio` × `resolution` → `ratio` | each cell is one size of the branch's `ratio` enum (generated table per model: the named aspect within 4.5 %, the tier by pixels, GPT Image by Runway's own 1K/2K/4K lists); the row's defaults when none is asked; a row with no default aspect (Ideogram 4.0 / 4.5, Bria FIBO Edit) sends none unless asked, Krea Image 3 `auto`; Ideogram Vector sends none; Ideogram 4.5 with references takes their own widescreen 1K sizes | `every_aspect_and_resolution_a_resold_row_offers_reaches_runway_as_its_size`, `a_resold_model_sends_its_own_branchs_fields`, `the_models_of_december_2026_send_their_own_branchs_fields`, `ideogram_4_5_with_references_takes_their_sizes_and_quality` | ✅ wiremock |
| `quality`, `background`, `output_format`, `seed`, `negative_prompt` | `quality`, `background`, `outputFormat`, `seed`, `negativePromptText` (Krea), only where the row declares them; Ideogram 4.5 with no quality asked is sent the one the row prices | same tests | ✅ wiremock |
| references | `referenceImages[]` as `{uri, tag}` on GPT Image, Gemini, Nano Banana and Muse Image 2 (`ref0`, `ref1`, …), `{uri}` elsewhere (`additionalProperties: false`); never `outputCount` | `a_resold_model_sends_its_own_branchs_fields`, `the_models_of_december_2026_send_their_own_branchs_fields` | ✅ wiremock |
| mask | Ideogram 4.5's (black edits) and Nano Banana 3's (white edits) mask → `maskUri`, not a reference image, and no `ratio` beside it | `an_ideogram_mask_goes_as_mask_uri`, `the_models_of_december_2026_send_their_own_branchs_fields` | ✅ wiremock |
| impossible requests | Bria FIBO Edit sizes only 2+ images; Ideogram 4.5 `very_low` needs a reference and no `preciseEdit`; Grok `edit` / Ideogram `preciseEdit` need a reference; a mask edit (or `preciseEdit`) takes no aspect or tier, at most 4 images on Ideogram and 1 on Nano Banana 3; `contextWindow: auto` needs a mask: refused before any call | `a_request_runway_documents_as_impossible_is_refused_before_any_call` | ✅ wiremock |
| one-image tools | `runway/nano_banana_3_upscale` → `/image_upscale` `{imageUri, resolution: 2k \| 4k}`; `runway/ideogram_vectorize` → `/image_to_vector` `{imageUri, vectorizationMode}`; no prompt | `a_one_image_tool_sends_the_image_to_its_own_endpoint`; conformance `runway_one_image_tools_take_one_image_and_no_prompt` | ✅ wiremock |
| errors | a 400's `error` with each of its `issues` as `field: message` (images, videos and 3D) | `a_refused_request_says_which_field_was_wrong` | ✅ wiremock |
| result type | read from the bytes: PNG, JPEG, WebP, or SVG (Ideogram Vector) | `the_result_is_labelled_by_its_bytes` | ✅ wiremock |
| price | per quality × tier (× aspect on GPT Image 2.5 / 2.6), + $0.01 per reference image on GPT 2.5 / 2.6 and Grok, by reference count on MiniMax H3 Image, 0.8 credits a reference rounded up on Seedream 5.5; Ideogram 4.5's default quality follows its references | `runway_resold_image_rows_are_carried_with_runways_contract` | ✅ |

### Runway resold video models (2026-11-10, re-read 2026-12-23)

Thirty-two third-party models on `POST /v1/text_to_video` and `/v1/image_to_video` (`video/runway.rs` `RESOLD`): a start frame sends image-to-video, otherwise text-to-video, each with its own branch's fields. Muse Video 2 has a text-to-video branch only.

| behaviour | rule | proof | status |
|---|---|---|---|
| `aspect_ratio` / `resolution` → `ratio` / `resolution` | per mode (`Shape`): a size of the branch's `ratio` enum (generated table), the aspect itself (MiniMax H3, Grok 1.5, PixVerse V7), `auto_<tier>` (Kling 4.0, 4.5, Grok 1.5 Lite and Wan image-to-video, HappyWan's when no aspect is asked), the default aspect's size for its tier alone (Seedance image-to-video, whose frame sets the shape), a `resolution` field (MiniMax H3 / H3 Max, Grok 1.5, PixVerse V7, HappyHorse image-to-video), or none where the image sets the shape | `every_aspect_and_resolution_a_resold_row_offers_reaches_runway_in_a_shape_it_takes`, `a_resold_model_sends_its_own_branchs_fields` | ✅ wiremock |
| frames | `first_frame` alone → `promptImage` string; with `last_frame` → `[{uri, position: first}, {uri, position: last}]` in that order; a last frame alone is refused | `a_resold_model_sends_its_own_branchs_fields`, `a_request_a_branch_cannot_take_is_refused_before_any_call` | ✅ wiremock |
| references | `reference` images → `references` [{uri}] on the mode that takes them (text-to-video, or image-to-video beside the frame on Kling O3 and 4.0); refused where the chosen mode has none | same two tests | ✅ wiremock |
| `duration_seconds`, `audio`, `seed`, `negative_prompt` | `duration` (int; Veo 4/6/8, Kling 2.5 5/10), `audio`, `seed`, `negativePrompt`, only where the row declares them; `audio` only when asked | `a_resold_model_sends_its_own_branchs_fields` | ✅ wiremock |
| prompt | where text-to-video requires `promptText` but image-to-video doesn't, the row's prompt is optional and says `required_for_text_to_video: true`: a request with no first frame and no prompt is refused at validation (`prompt_required`, N3), before it is quoted or reserved, and the adapter refuses it too; Kling 3.0/O3 and Seedance 2.5, whose text-to-video takes no `promptText`, leave it off | `a_request_a_branch_cannot_take_is_refused_before_any_call`; `the_catalog_says_which_text_to_video_needs_a_prompt_as_runway_does`; HTTP `a_text_to_video_request_with_no_prompt_is_refused_before_it_is_quoted_or_reserved` | ✅ wiremock |
| owned fields | `extra` can't replace `model`, `promptText`, `promptImage`, `duration`, `ratio`, `seed`, `references`, `resolution`, `audio`, `negativePrompt` | `a_resold_model_sends_its_own_branchs_fields` | ✅ wiremock |
| impossible requests | Kling 4.0 and 4.0 Flash references without a prompt, Kling 4.0 `hdr` at 720p, a Kling 4.5 last frame without a prompt, a Kling O3 last frame with `providerSettings.multiPrompt`, Grok 1.5 references at 1080p, HappyWan Prime `dynamicRange: hdr` below 4k and a frame at 16:9 4k, a PixVerse V7 prompt over 2,048 bytes: refused by the preflight, so at the quote, and before any call | `a_request_a_branch_cannot_take_is_refused_before_any_call`; conformance `a_direct_video_adapter_refuses_at_submit_only_what_its_preflight_refuses` | ✅ wiremock |
| price | per second by tier and audio; + credits per reference image or frame (MiniMax H3 2, Gemini Omni and Grok 1); Seedance 2.5 `draft` at the 480p rate; Kling 4.0 at list price, with its `hdr` surcharge; HappyWan Prime's 4K by `dynamicRange` | `runway_resold_video_rows_are_carried_with_runways_contract`, `runway_muse_video_2_makes_video_from_text_and_references_only` | ✅ |

### Runway resold 3D models (2026-12-23)

Four mesh models on `POST /v1/text_to_mesh` and `/v1/image_to_mesh` (`model3d/runway.rs` `MESHES`), one GLB a task, on the task API of Runway's images and videos.

| litegen | `trellis_2` | `tripo3d_h3_1`, `tripo3d_h3_5` | `hunyuan_3d_3_1_pro` | proof | status |
|---|---|---|---|---|---|
| `prompt` | — | `promptText` (text-to-mesh) | `promptText` (text-to-mesh) | `tripo_takes_a_prompt_or_named_views`, `hunyuan_maps_materials_faces_and_corner_views` | ✅ wiremock |
| `init` | `imageUri` | `referenceImages: [{uri}]` | `referenceImages: [{uri}]` | `trellis_sends_one_image_and_its_own_options`, `tripo_takes_a_prompt_or_named_views` | ✅ wiremock |
| `view-*` | — | `referenceImages: [{uri, type}]`, `front`, `left`, `back`, `right`, without gaps (`view_order`); whose left is not documented **(unverified)** | the same, eight sides; `front-left` → `left_front`, `front-right` → `right_front` | same tests | ✅ wiremock |
| `texture`, `pbr` | — (always textured) | `texture`, `pbr` (PBR keeps textures on) | `generateType` `Normal` / `Geometry`, `enablePbr` | same tests | ✅ wiremock |
| `target_polycount` | — (`extra.decimationTarget`: its unit is not documented) | `faceLimit`, 1000–2000000 | `faceCount`, 40000–1500000 | same tests; conformance `runway_mesh_rows_are_carried_with_runways_contract` | ✅ wiremock |
| `seed` | `seed` | `modelSeed` | — | same tests | ✅ wiremock |
| impossible requests | a request without an image | a prompt beside images; `imageSeed` with images, `textureAlignment` or `orientation` without; on H3.1 over 1,500,000 faces without `geometryQuality: detailed` (preflight, 422 `param_conflict`) | a prompt beside images; PBR with `texture: false` (preflight, 422 `param_conflict`) | `a_request_runway_cannot_take_is_refused_before_any_call` | ✅ wiremock |
| price | $0.30; `resolution` 512 $0.25, 1536 $0.35 | H3.1 $0.20 from text, $0.30 from images, less or more by textures and geometry; H3.5 $0.30–$0.75, the same from text or images | $0.38, +$0.15 each for PBR, added views and a face count other than 500,000 | conformance `runway_mesh_rows_are_carried_with_runways_contract` | ✅ |

Not verified live: no Runway key is used here.

### Bedrock Luma Ray 2 (2026-11-10)

`POST /async-invoke` (`video/bedrock.rs`), signed for us-west-2; the MP4 read back from the caller's S3 bucket.

| behaviour | rule | proof | status |
|---|---|---|---|
| body | `modelId`, `modelInput` {`prompt`, `duration` "5s" / "9s", `resolution` (asked, else 720p), `aspect_ratio` and `loop` when asked, `keyframes` frame0 / frame1}, `outputDataConfig.s3OutputDataConfig.s3Uri`; signed for `bedrock` in us-west-2 whatever the credential names | `ray_2_is_submitted_signed_for_us_west_2_with_its_own_fields` | ✅ wiremock |
| keyframes | `first_frame` → frame0, `last_frame` → frame1, each {type image, source {type base64, media_type, data}}, JPEG or PNG; anything else, or a loop with a last frame, refused before any call | `keyframes_go_as_base64_with_their_own_type` | ✅ wiremock |
| bucket | `s3_output_uri` (the credential's own; else, for the gateway's key, the options') must be `s3://<bucket>[/<prefix>]` in plain characters, or the request is refused before any call; an id with no arm is refused | `a_request_without_a_usable_bucket_is_refused_before_any_call`, `every_catalog_row_resolves_and_an_unknown_id_does_not` | ✅ wiremock |
| result | a Completed job's `<s3Uri>/output.mp4`, else the first `.mp4` ListObjectsV2 finds under it, read with SigV4 for `s3` (+ x-amz-content-sha256) and kept as bytes; an unreadable one fails naming s3:GetObject / s3:ListBucket; a 5xx is asked again | `a_finished_job_is_read_back_from_the_bucket`, `a_finished_job_elsewhere_under_its_prefix_is_found_and_an_unreadable_one_fails` | ✅ wiremock |
| polls | InProgress / Completed / Failed (with `failureMessage`); an undocumented state fails; a 404 is final, a 5xx retried | `a_poll_says_what_bedrock_said` | ✅ wiremock |
| price | $1.50/s at 720p, $0.75/s at 540p | `bedrock_luma_ray_2_is_carried_with_bedrocks_contract` | ✅ |

### Ideogram resold video (2026-11-10, one endpoint a model since 2026-12-23)

`POST /v2/video/generate/{model}` (`video/ideogram.rs`), polled at `GET /v2/generations/{generation_id}`.

| behaviour | rule | proof | status |
|---|---|---|---|
| images | a start frame (+ last) → `image`, `end_image`; references → `reference_images`; Kling 4.0's two frames → its `frames` list, first then last, beside references; frames with references anywhere else, a last frame alone, references on Kling 3.0 refused before any call | `frames_and_references_go_multipart_to_the_models_endpoint`, `kling_4_takes_its_frames_as_one_list_beside_references`, `a_request_no_endpoint_takes_is_refused_before_any_call` | ✅ wiremock |
| body | a prompt alone JSON, with images multipart: `prompt`, `duration` (always), `aspect_ratio` "16x9" (asked, else the row's default; never beside a frame on Kling 3.0, MiniMax H3 and Seedance 2.5), `resolution` as Ideogram spells it, `generate_audio` and `negative_prompt` when asked, allowlisted extras; never `webhook_url`; the Api-Key from the pool | `text_to_video_is_json_with_the_fields_its_endpoint_takes`, `frames_and_references_go_multipart_to_the_models_endpoint` | ✅ wiremock |
| polls | pending / completed (the `video.generation` url) / failed (`failure_reason`); a completed one without a url fails; an undocumented state fails; 401 / 404 final, 5xx retried | `a_poll_says_what_ideogram_said` | ✅ wiremock |
| submit errors | a 422 is final, a 5xx may be resent, an answer without `generation_id` is final | `a_refused_submit_says_why` | ✅ wiremock |
| credentials | Ideogram's one dashboard key configures its video adapter | `ideogram_video_takes_the_same_api_key_pool` | ✅ |
| price | per second by tier (Kling by audio); MiniMax H3 + $0.04 per reference image past five | `ideogram_video_resales_are_carried_with_ideograms_contract` | ✅ |

### BFL, Ideogram, Recraft and Stability adapters (audit 2026-10-30)

**Every `stability/*` row below and in the tables further down was retired on 2026-12-23:** Stability AI shut
its image, 3D and v1 APIs on 2026-12-10, and each endpoint answers 410. The adapter stays registered, tested
against the rows' last versions in `litegen-core/tests/fixtures/retired-models.yaml`; the conformance tests that
restated those rows are gone with them.

| behaviour | rule | proof | status |
|---|---|---|---|
| owned fields | `extra` never replaces or doubles what litegen sends: BFL's `prompt`, `width`, `seed`, `output_format`, `input_image`; Ideogram 3.0's `prompt`, `rendering_speed` (QUALITY on a TURBO row would bill another tier), `num_images`, and only the row's allowlist on both 3.0 bodies; Recraft's `model` (another model at this row's price), `n`, `response_format`, `image_format`; Stability's `model`, `output_format`, `prompt` (one part each) and the v1 fields | `extra_cannot_replace_what_litegen_sends` (BFL), `a_3_0_request_sends_only_allowlisted_extras_and_never_over_what_litegen_sends`, `a_raster_image_is_asked_for_as_png_and_extra_cannot_replace_what_litegen_sends`, `a_v2_request_carries_each_field_once` | ✅ wiremock |
| Ideogram multipart extras | with reference images, an allowlisted list (`style_codes`) goes as repeated parts and an object (`color_palette`) as JSON text, not dropped (the spec does not say how multipart carries them **(unverified)**) | `a_3_0_request_with_references_sends_every_allowlisted_extra` | 🟡 wiremock |
| model ids | every Ideogram row has its own endpoint; an unknown id is refused, not run as 3.0 | `every_catalog_row_has_its_own_endpoint_and_an_unknown_id_is_refused` | ✅ |
| BFL statuses | only `Pending`, `Reasoning` and `Generating` keep polling; every other status but `Ready` (`No Card Generated` among them) is an ending | `only_pending_reasoning_or_generating_is_still_running` | ✅ wiremock |
| BFL key | the `polling_url` is polled only on the configured base's origin or an https `*.bfl.ai` host | `the_key_goes_only_to_bfl` | ✅ wiremock |
| Recraft formats | a raster image is asked for as PNG (`image_format` defaults to webp); vector models take none | `a_raster_image_is_asked_for_as_png_and_extra_cannot_replace_what_litegen_sends` | ✅ wiremock |
| Stability moderation | a `CONTENT_FILTERED` (blurred) result fails with Stability's reason, on v2 (`finish-reason` header) and v1 (`finishReason`) | `a_content_filtered_image_fails_with_stabilitys_reason` | ✅ wiremock |
| Stability masks | a mask without an init image is refused before any call | `a_mask_without_an_init_image_is_refused_before_any_call` | ✅ |
| errors | Recraft's plain-text errors and Stability's `errors[]` keep the vendor's words and body; a 429 or 5xx may be sent again | `an_error_says_what_recraft_said_in_whatever_form`, `an_error_says_what_stability_said` | ✅ wiremock |
| no second billed call | a call that timed out is never sent again (BFL, Recraft, Stability); a 429 on BFL's submit may be | `a_timed_out_submit_is_never_sent_again_and_a_rate_limited_one_may_be` (BFL), `a_timed_out_call_is_never_sent_again` (Recraft, Stability) | ✅ wiremock |
| result downloads | BFL's `result.sample` and Recraft's URL results: without the key, public addresses only, at most 64 MiB | `a_result_is_fetched_only_from_a_public_address` (BFL), `a_url_result_is_fetched_only_from_a_public_address` (Recraft) | ✅ |
| catalog | Recraft vector rows take no pixel `size` (w:h only), no row allowlists `substyle`, the V3 rows offer no `icon` (V2 only); SDXL takes `strength`; every row names its docs page (Stability's moved to docs.stability.ai) | `recraft_vector_rows_take_no_pixel_size`, `recraft_rows_allowlist_no_substyle`, `recraft_v3_rows_offer_no_icon_style`, `every_bfl_ideogram_and_recraft_row_names_its_docs_url` | ✅ |
| drift | every provider's check exits 0 or 1: Stability's v1 spec is snapshotted as `openapi-v1` (the orphaned `docs-bundle` renamed, byte-identical), and the stale Ideogram v2 and Stability release-notes snapshots are refreshed | `node scripts/model-drift/check.mjs --provider <each>` | ✅ |

### Image

| param | kind | validator rule | # models | Proof | Status |
|---|---|---|---|---|---|
| `aspect_ratio` | AspectRatio | enum `allowed` | 29 | validator: `aspect_ratio_not_allowed`. provider: `ideogram::tests::generates_ideogram_v3_json` (`body["aspect_ratio"]`), `minimax::tests::generates_image_01`, `luma::tests::generates_photon_image_via_polling`, `replicate::tests::generates_flux_dev_via_polling` (`body["input"]["aspect_ratio"]`). conformance: `runway_image_does_not_advertise_unmappable_ratios`, `minimax_image_aspect_ratios_match_the_documented_enum`. | ✅ |
| `guidance_scale` | Float | range | 13 | validator: `float_out_of_range`. provider: `fal::tests::generates_flux_dev_image` (`body["guidance_scale"]==3.5`), `replicate::tests::generates_flux_dev_via_polling` (`body["input"]["guidance"]==3.5`) and `replicate::tests::guidance_and_steps_use_each_models_own_input_names` (each model's own input name: FLUX `guidance`, SD3 `cfg`, fallback `guidance_scale`; corrected 2026-09-11, the adapter used to send `guidance_scale` to every model). conformance: n/a (not enum). | ✅ |
| `seed` | Seed | range | 49 | validator: `seed_out_of_range`. provider: `fal::tests::generates_flux_dev_image` (`body["seed"]==42`), `bfl::tests::generates_flux_pro_via_polling_url` (`body["seed"]==7`), `replicate::tests::generates_flux_dev_via_polling` (`body["input"]["seed"]==123`). conformance: n/a. | ✅ |
| `size` | Size | enum of `[w,h]` pairs | 35 | validator: `size_enum_must_match`, `size_enum_passes_when_matches`. provider: `bytedance::tests::generates_seedream` (`body["size"]=="2048x2048"`), `openai::tests::generates_dalle3_image_b64_json` (`body["size"]=="1024x1024"`), `recraft::tests::generates_recraftv3_image` (`body["size"]=="1024x1024"`). conformance: **no test** asserts a model's `size` dimension list against the vendor's accepted sizes — real gap. | 🟡 |
| `quality` | String enum | enum + max_length | 6 | validator: **none** — no `validator_tests.rs` case sends `req.quality`. provider: `openai::tests::generates_dalle3_image_b64_json` (`body["quality"]=="high"`). conformance: `openai_image_quality_values_are_the_gpt_image_enum`. | 🟡 |
| `style` | String enum | enum + max_length | 10 | validator: **none** — no case sends `req.style`. provider: `recraft::tests::generates_recraftv3_image` (`body["style"]=="digital_illustration"`); `openai::tests::generates_dalle3_image_b64_json` proves the *absence* case (`style` omitted for dall-e-3). conformance: `ideogram_style_values_match_the_documented_enum`. | 🟡 |
| `negative_prompt` | String | max_length | 25 | validator: **none**. provider: `stability::tests::generates_sd3_large_via_v2_multipart` (asserts the multipart body contains the negative-prompt text, not a strict field-name+value pair). conformance: n/a. | 🟡 |
| `strength` | Float | range | 5 | validator: **none** — no `strength_out_of_range` case exists (only `guidance_scale` is exercised for the Float kind). provider: strong — `stability::tests::image_to_image_sends_mode_image_to_image`, `strength_is_not_sent_for_text_to_image`, `image_to_image_defaults_strength_when_omitted` all assert presence/absence of the outbound `strength` multipart field; SDXL sends it inverted as `image_strength`, to `/image-to-image` only (`sdxl_strength_is_sent_inverted_and_only_to_image_to_image`); Replicate as `prompt_strength`. conformance: n/a. | 🟡 |
| `steps` | Int | range | 12 | validator: `unsupported_param_strict_rejects` / `unsupported_param_lax_drops` prove the shared drop mechanism using `steps` as the literal example — this is genuine, param-named coverage, unlike the other rows above. No test exercises the *range* branch (`steps` out of `[min,max]`) specifically. provider: `fal::tests::generates_flux_dev_image` (`body["num_inference_steps"]==28` — **note the outbound rename `steps` → `num_inference_steps`**), `replicate::tests::generates_flux_dev_via_polling` (`body["input"]["num_inference_steps"]==28`) and `replicate::tests::guidance_and_steps_use_each_models_own_input_names` (each model's own input name: flux-dev `num_inference_steps`, flux-pro and SD3 `steps`, fallback `num_inference_steps`). Not universal: `stability.rs` sets `body["steps"]` (line 466) and the multipart `steps` field (line 375) with zero assertion. conformance: n/a. | 🟡 |

### Output format and transparency (L9)

`output_format` (`png` | `webp` | `jpeg`) and `background` (`transparent` |
`opaque`) are request fields, validated against each row's params (strict
refuses an undeclared one, lax drops and reports it); a transparent
background with a JPEG container is 400 `param_conflict`. The listing serves
`output_formats` (the row's `output_format` values), `supports_transparent_background`
and `lossy_only` (no PNG on offer). Every returned image's `content_type` is
read from its bytes (PNG, JPEG, WebP, GIF), whatever the adapter labelled it.

| rows | `output_format` | default litegen sends | `background` | wire | proof | status |
|---|---|---|---|---|---|---|
| `openai/gpt-image-2`, `-2.5-sunburst`, `-2.5-flare`, `-2.6-sunburst`, `-2.6-flare` (2.6 takes a background since 2026-12-23) | png, webp, jpeg | none (OpenAI's png) | transparent, opaque | `output_format`, `background` (JSON and multipart) | `generates_dalle3_image_b64_json`; conformance `openai_gpt_image_2_6_models_are_carried_with_their_documented_contract` | 🟡 wiremock |
| `google/gemini-nano-banana-3` (2026-12-23) | — (Google's: png when transparent, jpeg when opaque) | — | transparent, opaque | `imageConfig.background`: `TRANSPARENT`, `OPAQUE` | `a_background_goes_in_image_config_in_googles_words`; conformance `only_nano_banana_3_takes_a_background_or_a_mask_at_google` | 🟡 wiremock |
| `stability/{sd3-large, sd3.5-medium, sd3-turbo, core, ultra}` | png, webp, jpeg | png | — | multipart `output_format` | `generates_sd3_large_via_v2_multipart` | 🟡 wiremock |
| `bfl/*` (8) | png, webp, jpeg | png (BFL's own is jpeg) | — | `output_format` | `generates_flux_pro_via_polling_url` | 🟡 wiremock |
| `fal/flux-2` | png, webp, jpeg | none (fal's png) | — | `output_format` | — | 🟡 |
| `fal/flux-pro`, `flux-dev`, `flux-schnell` | png, jpeg | none (fal's jpeg) | — | `output_format` | `generates_flux_dev_image` | 🟡 wiremock |
| `replicate/{flux-pro, flux-1.1-pro, flux-dev, flux-schnell, sd3}` | png, webp, jpeg | none (Replicate's webp) | — | `output_format`, jpeg sent as `jpg` | `generates_flux_dev_via_polling` | 🟡 wiremock |
| `bytedance/dola-seedream-5-5-261028` (2026-12-23) | png, jpeg | none (BytePlus's png) | transparent, opaque | `output_format`, `background` | `a_transparent_background_goes_as_arks_own_field`; conformance `bytedance_seedream_5_5_is_carried_with_its_documented_contract` | 🟡 wiremock |
| `bytedance/seedream-5-0-lite-260128` (2026-11-03; not 4.0 or 4.5, which the vendor lists as unsupported) | png, jpeg | none (BytePlus's jpeg) | — | `output_format` | `the_output_format_goes_as_its_own_field_and_labels_the_image`; conformance `bytedance_only_seedream_5_0_lite_takes_an_output_format` | 🟡 wiremock |
| `luma/photon-1`, `photon-flash-1` (2026-11-03: Luma's ImageFormat is `jpg \| png`) | jpeg, png | none (Luma's jpg) | — | `format`, jpeg sent as `jpg` | `the_output_format_goes_as_lumas_format`; HTTP `the_listing_says_what_each_model_can_return` | 🟡 wiremock |
| `fal/sdxl` (2026-11-03) | png, jpeg | none (fal's jpeg) | — | `format` (fast-sdxl has no `output_format`) | `fast_sdxl_takes_its_container_as_format` | 🟡 wiremock |
| `mock/format-image` | png, webp, jpeg | png | transparent, opaque | encodes as asked, labels everything png | HTTP `the_asked_format_comes_back_labelled_by_its_bytes`, `a_transparent_background_has_real_alpha`, `formats_and_backgrounds_a_model_cannot_make_are_refused` | ✅ mock |

Other image rows declare no `output_format`: their `output_formats` is empty
(the vendor decides) and `content_type` still comes from the bytes.

### References for URL-only vendors (L4)

Every model takes a base64 or uploaded reference. For a vendor that takes
references as URLs, the materializer sends the bytes inline as a `data:` URI
when the vendor accepts one (`ref_inputs.data_uri`, default true) and otherwise
publishes them at `{server.public_base_url}/v1/refs/{expiry}-{random}.{ext}`:
32 random bytes, answering for an hour, kept past the submit (an async vendor
fetches later), swept from local storage within the next hour after expiry.
When litegen's public origin is loopback, private or single-label (a laptop),
such a request is refused 400 before anything is billed.

| vendor rows | `data_uri` | evidence | proof | status |
|---|---|---|---|---|
| `luma/*` (5) | false | "You should upload and use your own cdn image urls, currently this is the only way to pass an image" (docs.lumalabs.ai/docs/image-generation.md, 2026-10-30) | conformance `only_vendors_that_refuse_data_uris_get_published_references` | 🟡 unverified live |
| `fal/*`, `runway/*`, `vidu/*`, `replicate/*` | true | fal: file inputs take data URIs (fal-cdn docs); Runway: "Data URIs are accepted in any field where a URL is accepted" (≤ 5 MB, jpeg/png/webp); Vidu: base64 images; Replicate: "HTTP URLs or data URLs" (≤ 256 KB recommended) | HTTP `fal_trellis_still_receives_the_upload_inline_as_a_data_uri` | ✅ wiremock |
| `mock/url-only-image` | false | — | HTTP `a_url_only_vendor_fetches_the_upload_from_an_unguessable_litegen_url`, `with_no_public_address_a_url_only_vendor_is_refused_before_billing`; materializer `a_base64_ref_for_a_url_only_vendor_is_published_at_an_unguessable_url`; publisher `a_published_ref_expires_within_the_hour`, `an_expired_or_unknown_token_is_not_served`, `the_sweep_removes_expired_refs_and_keeps_live_ones` | ✅ mock |

### Partial image edits (3D doc §4)

A caller sends ONE mask convention — an opaque image the size of `init`,
white (128 or more) edits, black keeps — and an optional `region` box in init
pixels (top-left origin, ends exclusive). Before anything is reserved,
`proxy::image_edit::prepare` reads the init image and the mask, refuses what
cannot be done, intersects mask and region, grows the area by `mask_grow_px`
where the vendor cannot, and hands the vendor its own form; the handler
replaces (or, for a region drawn as a mask, adds) the `mask` reference. Each
mask role names its vendor's convention (`roles.mask.convention`, P-R9); the
listing serves `mask_convention: white_edits` for every model that takes one.

| behaviour | rule | `openai/gpt-image-*` | `stability/inpaint` | `stability/sdxl` | `ideogram/ideogram-4-5-precise-edit` | mocks | proof | status |
|---|---|---|---|---|---|---|---|---|
| mask convention | caller white-edits → vendor's own | `transparent_edits` (alpha 0 where white) | `white_edits` | `white_edits` (`mask_source=MASK_IMAGE_WHITE`) | `black_edits` | inpainting `white_edits`, region `black_edits` | core `a_white_edits_mask_becomes_each_vendors_convention`; HTTP `openai_receives_the_mask_transparent_where_the_caller_painted_white`, `stability_receives_the_white_mask_as_sent_and_an_explicit_grow_mask`; conformance `ideogram_precise_edit_takes_a_black_mask_and_a_256_px_box`, `stability_inpaint_takes_a_white_mask_and_grows_it_itself` | 🟡 wiremock / ✅ mock |
| `region` | a box-native vendor gets its own box; a mask-only one the box drawn as the mask; with a mask, where they overlap; every model that takes a mask takes a region (`every_model_that_takes_a_mask_takes_a_region`) | drawn as the mask (`region: {input: mask}` on each mask row since the Task 44 fix pass) | drawn as the mask | drawn as the mask (since Task 44) | `context_window` = `y,x,y+h,x+w`; a region under 256 px a side gets a 256 px window (1:6–6:1, kept on the image) and its exact area as the mask | inpainting: drawn; region: box, 256 px minimum | core `a_small_region_gets_the_vendors_minimum_window_and_its_exact_area_as_the_mask`, `a_window_is_kept_on_the_image_and_within_the_vendors_aspect_ratio`, `a_region_and_a_mask_edit_only_where_they_overlap`; HTTP `a_region_reaches_ideogram_as_its_exact_context_window`, `a_small_region_reaches_ideogram_as_a_256_window_and_its_exact_area_in_black`, `a_region_on_a_mask_model_arrives_drawn_as_its_mask_and_overlaps_a_mask`, `a_small_region_on_a_box_model_gets_its_minimum_window_and_its_exact_area` | 🟡 wiremock / ✅ mock |
| `mask_grow_px` | the vendor's own growth where it has one, sent explicitly (even 0); else litegen dilates (square, both axes); ≤ 100 | litegen dilates | `grow_mask` (default 5 overridden) | litegen dilates | litegen dilates | litegen dilates | core `litegen_grows_the_edit_area_where_the_vendor_cannot`, `a_vendor_that_grows_masks_gets_the_exact_mask_and_an_explicit_growth`; HTTP `stability_grows_its_own_mask_when_asked`, `mask_grow_px_grows_the_edit_area` | 🟡 wiremock / ✅ mock |
| refusals, before billing | `init_required` (400, validator), `mask_size_mismatch`, `mask_ambiguous` (any alpha < 255), `region_out_of_bounds` (400), `region_too_small` (422: no window fits, or a box vendor takes no mask), `image_unreadable` (400). A region with no area (`w` or `h` 0) or an end past any image, and one off an init image sent in the request (base64, read from its header), are refused at validation, so `POST /v1/images/cost` answers the same 400 `region_out_of_bounds` in the same words (it quoted them 200 before, round 3); off an init fetched by URL, read from a stored generation or sent as a multipart blob, and the mask codes, the generation still finds them, before billing | ✓ | ✓ | ✓ | ✓ | ✓ | HTTP `a_bad_edit_is_refused_before_anything_is_billed` (no row, no log), `the_quote_refuses_a_region_the_generation_refuses` (both routes; an `expand` that adds nothing too); validator `a_region_with_no_area_or_off_an_inline_init_is_refused_at_validation`; core tests for each code | ✅ |
| untouched pixels | `preserves_unmasked`: the vendor's own words | — (`unspecified`… not declared) | `unspecified` | — | `exact` ("copied exactly") | `exact`: every other pixel identical | HTTP `the_inpainting_mock_fills_exactly_the_masked_area` (every pixel compared) | ✅ mock |
| listing | `supports_inpainting` (takes a mask), `supports_region_edit`, `region_input`, `preserves_unmasked`, `mask_convention` | | | | | | HTTP `the_listing_says_how_each_model_edits_part_of_an_image`; conformance `the_inpainting_flag_means_the_model_takes_a_mask` | ✅ |

`google/gemini-nano-banana-3` (2026-12-23) takes a mask as `white_edits`, Google's own
convention, a `region` drawn as the mask, and litegen's growth; it says
`preserves_unmasked: similar`. The first `init` goes as `imageMetadata.referenceType:
BASE_IMAGE`, the mask as `MASK`, any other image unnamed: adapter
`a_mask_names_the_first_init_as_the_base_image`; HTTP
`google_receives_a_white_mask_as_sent_and_a_region_drawn_as_one`; conformance
`gemini_nano_banana_3_is_carried_with_its_documented_contract` (🟡 wiremock).

`fal/flux-pro-erase` is the row whose vendor grows the mask itself
(`native_grow`, 2026-12-23): `mask_grow_px` goes as fal's `dilate_pixels`
(0–100), and as an explicit 0 when none is asked, since fal would add its own
10: HTTP `fal_erase_receives_the_white_mask_as_sent_and_an_explicit_growth`,
`fal_erase_grows_its_own_mask_when_asked` (🟡 wiremock).

Not verified live: no OpenAI, Google, Stability or Ideogram key is available here.

### Native pixel art (L16)

A row that draws native pixel art says `capabilities.native_pixel_art`
(listed as `native_pixel_art`, with `pixel_size: {min, max}` from its size
range): one image pixel per art pixel, never upscaled. **`palette:
["#rrggbb", …]`** (the row's `palette` spec: `forced` and `max_colors`,
listed as `supports_palette` and `supports_forced_palette`) is every pixel's
colour on a forced row and a hint elsewhere. **`directions`** (4 or 8, the
row's `values`, listed as `directions`) returns one image per facing, each
labelled `direction` — `south` (towards the viewer), then clockwise:
`south-east`, `east`, `north-east`, `north`, `north-west`, `west`,
`south-west` (4: `south`, `east`, `north`, `west`) — from one call, billed
once. Refused before billing: a colour not `#rrggbb` or an empty palette
(`param_out_of_range`), more colours than the row keeps (`param_too_many`), a
directions count the row lacks (`param_enum_mismatch`), either field on a row
without it (`param_unsupported`).

| row | vendor call | price | proof | status |
|---|---|---|---|---|
| `mock/pixel-art-image` | native size (16–128), a checker in the palette's colours only; one labelled image per facing | $0.01 per call | HTTP `a_forced_palette_comes_back_at_native_size_in_only_its_colours` (16 colours), `eight_directions_come_back_as_eight_labelled_images` (billed once), `a_palette_or_direction_count_the_model_cannot_take_is_refused_before_billing`, `the_listing_says_which_models_draw_native_pixel_art` | ✅ mock |
| `pixellab/pixflux` | `POST https://api.pixellab.ai/v2/create-image-pixflux` (Bearer) `{description, image_size {width, height} 16–400, color_image: {type: base64, base64, format: png}` — the palette as a strip one pixel per colour — `, no_background` for `background: transparent`, `seed`, `text_guidance_scale}`; an init image as `init_image`; `extra` (outline, shading, detail, view, direction, isometric, init_image_strength) merged first; answers `{usage, image}` at once | PixelLab's own estimates by size: $0.00793 to 128 px, $0.0101 to 320, $0.0132 to 400, and $0.0005 more transparent | adapter `pixflux_takes_the_palette_as_a_colour_image_and_answers_native_pixels`, `a_refusal_is_pixellabs_own_answer`; conformance `pixflux_forces_its_palette_at_native_size_and_recraft_takes_one_as_a_hint` | 🟡 wiremock |
| `recraft/*` generation rows | a hint: `controls.colors: [{rgb: [r, g, b]}]` (at most 10), inside any `controls` sent in `extra` | — | adapter `a_palette_is_sent_as_recrafts_preferred_colours` | 🟡 wiremock |

Not wired: Retro Diffusion (every job queued; `input_palette`, `check_cost`
behind `/v1/images/cost`), PixelLab's directions, rotations, animation and
tiles (8-direction characters are stored on PixelLab and fetched by id),
`max_frames` (no carried model animates a still), Ideogram's
`color_palette`. Not verified live: no PixelLab key.

### Preservation and background swap (3D doc §4, P2)

**`preserve_unmasked: true`** has litegen paste the init image's pixels back
outside the edit area — the mask, the region, or where they overlap, grown as
`mask_grow_px` grows it — before anything is stored, so those pixels come back
byte-identical from any vendor, whatever its own `preserves_unmasked`
promise. **`feather_px`** (0, a hard edge, by default; at most 256) blends from
the init at the area's edge to the vendor's pixels that far inside it
(chessboard distance), never outside. A vendor image of another size is
resized to the init's first; the result is PNG, or lossless WebP when webp is
asked. Every model taking a mask or region lists `supports_preserve_unmasked`,
and `GET /v1/models/{id}` serves it `mask_grow_px` (0–100), `preserve_unmasked`
and `feather_px` (0–256) in `litegen_params` (E11a: HTTP
`a_model_that_edits_part_of_an_image_serves_mask_growth_and_kept_pixels_with_their_caps`).
Refused before billing (`param_conflict`): no mask or region, `output_format`
jpeg, a `size` other than the init's, `feather_px` without
`preserve_unmasked`; a feather over 256 is `param_out_of_range`.

A **`background_swap`** model (its own `task`) takes a required init image and
a prompt for the new background (loader
`a_background_swap_model_takes_an_init_image_and_a_prompt`).

| row | behaviour | proof | status |
|---|---|---|---|
| core | composite, feather, resize | unit `outside_the_area_is_the_init_exactly_and_inside_is_the_vendors`, `a_feather_ramps_from_the_init_at_the_edge_to_the_vendor_inside`, `a_vendor_image_of_another_size_is_scaled_to_the_init_first` | ✅ |
| `mock/sloppy-edit-image` | fills the edit area #ffcd75 and adds 1 to the red of every other pixel, as a "similar" vendor does | HTTP `preserved_pixels_come_back_byte_identical_from_a_sloppy_vendor`, `preservation_the_request_cannot_honour_is_refused_before_billing` (no log); OpenAPI `preservation_documents_its_two_fields_and_the_catalog_flag` | ✅ mock |
| `mock/background-swap-image` | every exactly-#ff00ff pixel becomes #87ceeb, every other pixel stays | HTTP `a_background_swap_model_puts_the_subject_on_a_new_background` | ✅ mock |
| `recraft/replace-background` | `POST /v1/images/replaceBackground` JSON: `image_url` (a data URL), `prompt` (≤ 1,000), `model: recraftv3`, `response_format: b64_json`, `image_format` png (webp when asked), `negative_prompt`; `style` an extra; answers `data[0]`; $0.04 | adapter `each_tool_sends_its_own_fields_to_its_own_endpoint`, `a_tools_one_image_is_read_and_labelled`; conformance `recraft_replace_background_is_a_background_swap_at_the_raster_price` | 🟡 wiremock |
| `fal/bria-replace-background` | `POST …/bria/replace-background` `{image_url, prompt, negative_prompt, seed}`; answers `image.url`; $0.04 | adapter `bria_operations_on_fal_send_their_own_fields`; conformance `fal_bria_operations_are_carried_with_fals_contract` | 🟡 wiremock |

### Per-box prompts and masks named in text (3D doc §4, P2)

**`layout: [{box: {x, y, w, h}, kind, prompt?, text?}]`** places objects
(`kind: object`, described by `prompt`) and words (`kind: text`, the `text`)
on a text-to-image canvas; boxes are fractions of the canvas, 0 to 1, since
the output size may not be known yet. Boxes guide the layout; no vendor clips
to them. The row's `layout` spec (listed as `supports_layout` and
`layout_kinds`) names the kinds, the most boxes, and whether a text box holds
one word. **`mask_prompt`** names the area an edit replaces instead of a
drawn mask (listed as `supports_mask_prompt`).

| row | vendor call | proof | status |
|---|---|---|---|
| `mock/layout-image` | a 256 px grey square, box i painted palette colour i where its fractions put it; object and text, at most 8 | HTTP `each_layout_box_is_painted_where_its_fractions_put_it`, `the_listing_says_which_models_take_a_layout_or_a_text_mask` | ✅ mock |
| `recraft/recraftv3`, `recraft/recraftv3_vector` | text boxes only, one word each, at most 32, as `text_layout: [{text, bbox: [[x,y],[x+w,y],[x+w,y+h],[x,y+h]]}]` (relative, clockwise from the top-left), written after `extra` (`text_layout` left the allowlist) | adapter `a_text_layout_is_sent_as_recrafts_four_point_boxes`; conformance `recraft_v3_lays_out_single_words` | 🟡 wiremock |
| `mock/mask-prompt-image` | "finds" the middle half of the init image and fills it #ffcd75, every other pixel kept | HTTP `a_mask_named_in_text_edits_what_it_names` | ✅ mock |
| `stability/search-and-replace` | `POST /v2beta/stable-image/edit/search-and-replace` multipart `image`, `prompt` (required), `search_prompt` = `mask_prompt` (≤ 10,000), `grow_mask` 0 (its default 3 blurs the edge; `mask_grow_px` is not offered); $0.05 (5 credits) | adapter `search_and_replace_sends_the_named_area_as_search_prompt` | 🟡 wiremock (retired) |

Refused before billing (HTTP `layouts_and_text_masks_a_model_cannot_take_are_refused_before_billing`,
no log; validator `a_mask_named_in_text_cannot_ride_with_a_drawn_one`): a box
outside the canvas or with no area, none or more than the row's boxes
(`param_out_of_range`); an object without a prompt or text without its text
(`param_required`); a kind the row lacks (`capability_unsupported`); several
words in a one-word text box (`param_out_of_range`); a layout beside an init
image, or a `mask_prompt` beside a mask or region (`param_conflict`); a
`mask_prompt` without an init image (`init_required`); either field on a row
without it (`param_unsupported`). The loader holds a layout to a
text-to-image row with kinds and a count (`a_layout_model_composes_text_to_image_boxes_of_kinds_it_names`).
BFL FLUX 3, Ideogram 4.x JSON prompts and Bria Fibo are §4's other layout
vendors, and Bria's by-text edits the other mask-prompt one. FLUX 3 is wired,
direct and on fal (their rows are below); the rest are not.

### Expanded canvases (3D doc §4, P2)

`expand: {left, top, right, bottom}` (pixels, each 0 or more, at least one
not) grows the init image's canvas; the result is the whole canvas with the
source at (`left`, `top`). Every image now reports its `width` and `height`,
read from its bytes — so the delivered canvas size is what the vendor sent,
never a promise. The row's `expand` spec (listed as `supports_expand`) says
the most pixels a side (`max_px`) and whether the vendor only centres
(`centered_only`: left = right and top = bottom, else 400
`expand_unsupported`). Refused before billing: no init image
(`init_required`), nothing added or a side over `max_px`
(`param_out_of_range`), a mask or region beside it (`param_conflict`), a
model without the spec (`param_unsupported`); the loader requires an `init`
role of a model that takes `expand`. A row that grows a canvas and nothing
else says its spec is `required` (`mock/expand-image`, `stability/outpaint`,
`fal/flux-2-pro-outpaint`, whose adapters refuse a request without one): a
request without `expand` is refused at validation, in either mode, with
`param_required` (param `expand`), so `POST /v1/images/cost` refuses it too
(it quoted it before, round 3); no other param kind takes `required`
(unknown field). Pinned by HTTP
`an_outpaint_without_expand_is_refused_by_the_quote_and_the_generation`,
validator `a_missing_expand_is_refused_where_the_row_requires_one`, loader
`only_an_expand_says_it_is_required` and conformance
`every_row_whose_adapter_needs_an_expand_requires_one` (each row with an
`expand` param, sent no `expand` through its adapter: refused before any call
exactly where it is `required`).

| row | vendor call | price | proof | status |
|---|---|---|---|---|
| `mock/expand-image` | the init exactly at (left, top), every new pixel #ffcd75; at most 512 px a side | $0 | HTTP `the_canvas_grows_by_each_side_with_the_source_at_left_top`, `an_expansion_the_model_cannot_make_is_refused_before_billing` (no log), `the_listing_says_which_models_expand`; validator `a_vendor_that_only_centres_takes_only_symmetric_expansions`; loader `an_expand_model_takes_the_init_image_it_grows` | ✅ mock |
| `stability/outpaint` | `POST /v2beta/stable-image/edit/outpaint` multipart `image`, `left`, `up` (top), `right`, `down` (bottom), each 0–2000; `prompt` only when given; `output_format`; `creativity` an extra | $0.04 (4 credits) | adapter `outpaint_sends_each_side_as_stabilitys_direction` | 🟡 wiremock (retired) |

Kling's ratio-per-side expansion and Ideogram's centred reframe are not
wired (no Kling or Ideogram image route for them yet); BFL Expand, Recraft
and Bria are §4's other candidates. Not verified live: no Stability key.

### Multiview images (3D doc §3E)

An image model with `task: multiview` turns its one `init` image into one
image per entry of `views` (the request's, in its order, or the row's
`default`), each a `data[]` entry carrying `view` and `yaw_deg`. Views come
from one vocabulary, `ImageView`, named for the side of the subject the camera
sees; `yaw_deg` is the camera's position around +Y from the subject's front
(+Z) towards +X: front 0, front-left 45, left 90, back-left 135, back 180,
back-right 225, right 270, front-right 315 (top and bottom have none). The
call is billed once, however many views come back.

| behaviour | rule | `tripo/multiview` | `mock/multiview-image` | proof | status |
|---|---|---|---|---|---|
| request | `init` (required) + `views` ⊆ the row's `enum_values`, unique, ≥ 1; no prompt where `max_length: 0` | `POST /v3/files` upload → `input: file_token` on `POST /v3/generation/image-to-multiview` (the only field); PNG, JPEG or WebP, anything else refused before any call | `init` + `views` from all eight yaw views | adapter `one_upload_one_task_and_one_image_per_asked_view_in_order`, `an_image_tripo_cannot_read_is_refused_before_any_call`; HTTP `views_the_model_does_not_make_or_repeat_are_refused`, `omitted_views_are_the_models_default_set` | 🟡 wiremock / ✅ mock |
| response | one image per view, in the asked order, `view` + `yaw_deg` | `output.generate_multiview_image.{front,left,back,right}_view_url`, polled every 2 s within 100 s, downloaded with no key | one tinted image per view | adapter test above; HTTP `one_image_comes_back_per_view_named_and_placed_by_yaw`; OpenAPI `multiview_documents_its_views_and_the_view_each_image_shows` | 🟡 wiremock / ✅ mock |
| failure | a failed or expired task is the vendor's reason, never resubmitted | `failed`/`cancelled`/`banned`/`expired` → non-retryable error | — | adapter `a_failed_task_reports_tripos_reason_and_is_never_resent` | 🟡 wiremock |
| billing | once per call | $0.10 (10 credits) | $0.01 | HTTP `a_multiview_call_is_billed_once_whatever_the_number_of_views` | ✅ mock |

Which side Tripo calls "left" is not documented **(unverified)**; litegen
names Tripo's `left_view_url` its `left` (yaw 90). Not verified live: no Tripo
key is available here.

### Background removal (L8)

A matting model is an edit on `POST /v1/images/generations`: one required
`init` image, no prompt, and the same image back as an RGBA PNG (or WebP,
where the row offers it) with its background transparent. Its row sets
`capabilities.background_removal`, listed as `supports_background_removal`;
the loader holds such a row to exactly that: an image `generate` model with
one required `init` role and nothing else, `prompt.max_length: 0`, none of
`text_to_image`, `image_to_image` or `inpainting`, and an `output_format`
(if any) of `png` and `webp` only. `content_type` is read from the bytes
(L9).

| row | vendor call | price | proof | status |
|---|---|---|---|---|
| `mock/remove-background` | every exactly-#ff00ff pixel made fully transparent, every other pixel as it came | $0 | HTTP `the_flat_background_comes_off_and_the_subject_stays_exactly`, `a_background_removal_model_takes_only_an_image_and_says_so_before_billing` (`ref_role_required`, `param_unsupported` for a prompt or `output_format`, no request log), `the_listing_says_which_models_remove_backgrounds` | ✅ |
| `fal/bria-rmbg-2` | `POST https://fal.run/fal-ai/bria/background/remove` `{image_url, sync_mode: true}` only — Bria's optional `prompt` is billed $0.03 instead of $0.018, so it is never sent; answers `image.url` (a data URI, or fetched with no key) | $0.018 per image | adapter `bria_rmbg_is_sent_only_the_image_and_its_cutout_comes_back` | 🟡 wiremock |
| `fal/birefnet-v2` | `POST …/fal-ai/birefnet/v2` `{image_url, sync_mode: true, output_format}` + allowlisted `model`, `operating_resolution`, `refine_foreground` (merged before `output_format`, which wins); `gif` is not offered (one-bit alpha) | **$0 (unverified)**: fal's price list says "$0 per compute seconds", its own page "GPU-based pricing on GPU-A100 machines" with no rate (2026-12-23) | adapter `birefnet_gets_the_asked_container_and_its_own_knobs` | 🟡 wiremock |
| `fal/bria-rmbg-3` | `POST …/bria/rmbg-3` `{image_url, sync_mode: true}` only; its optional `prompt` is left to `fal/bria-guided-remove-background` | $0.018 per image | adapter `rmbg_3_and_recraft_matting_are_sent_only_what_they_take` | 🟡 wiremock |
| `fal/recraft-remove-background` | `POST …/recraft/remove-background` `{image_url, sync_mode: true, output_format}` (webp by default, or png) | $0.01 per image | same test | 🟡 wiremock |
| `recraft/remove-background` | `POST /v1/images/removeBackground` JSON: `image_url` (a data URL, so the upload's field name, which Recraft's spec and page give differently, doesn't matter), `response_format: b64_json`, `image_format` png (Recraft's default is lossless WebP) or webp; answers one `image`, not `data[]`. | $0.01 | adapter `each_tool_sends_its_own_fields_to_its_own_endpoint`, `a_tools_one_image_is_read_and_labelled` | 🟡 wiremock |
| `stability/remove-background` | `POST /v2beta/stable-image/edit/remove-background` multipart `image` + `output_format` (png default) only — no prompt, strength or aspect ratio; the vendor refuses a side under 64 px or over 4,194,304 pixels (unbilled 400) | $0.05 (5 credits) | adapter `remove_background_sends_only_the_image_and_its_container` | 🟡 wiremock |

Conformance `background_removal_rows_restate_their_vendors_prices_and_containers`
restates each price and container list; loader
`a_background_removal_model_takes_one_init_image_and_nothing_else`; OpenAPI
`background_removal_is_a_catalog_flag_and_a_listed_capability`; TS
`background removal types`. Not verified live: no fal, Recraft or Stability
key is available here.

### Promptable segmentation (L7)

`POST /v1/images/segmentations` answers at once (no job, no stored row) with
masks for what `prompts` select in `image` (base64 or a `data:` URI; PNG,
JPEG, WebP or GIF). It serves image models whose `task` is `segment`, and
only those: either endpoint refuses the other's models with
`model_task_mismatch`. Point and box prompts together select **one** object
(a box around it, label-1 points on it, label-0 points left out); a text
prompt selects every instance of what it names, at most `max_masks`, and is
sent alone. Each mask comes back as litegen makes it from the vendor's file:
a grayscale PNG the image's size, white where selected (a vendor pixel is
selected when it is opaque and bright in any channel), with the box litegen
measured around the white and the vendor's score (null when it gives none).
Empty masks are left out; the rest are sorted best score first. Billed once
per request at the row's price.

| behaviour | rule | `fal/sam-3`, `fal/sam-3.1` | `mock/segment-image` | proof | status |
|---|---|---|---|---|---|
| request | `image` + `prompts` (`point {x, y, label 1\|0}`, `box {x, y, w, h}`, `text {text}`); prompt types ⊆ the row's `segmentation_prompts` | `image_url` data URI; points → `point_prompts [{x, y, label, object_id: 1}]`, boxes → `box_prompts [{x_min, y_min, x_max: x+w, y_max: y+h, object_id: 1}]`; text → `prompt` (else `""`: the schema's default is `"wheel"`), `return_multiple_masks` and `max_masks` 32; always `apply_mask: false`, `include_scores: true`, `sync_mode: true`, `output_format: png`; `POST https://fal.run/fal-ai/sam-3/image` (`…/sam-3-1/image`) | boxes exactly; the 32×32 square around each label-1 point, less those around label-0 points; text → two instances (the middles of the left and right halves) | adapter `sam_3_gets_points_and_boxes_as_one_object_and_returns_its_masks`, `a_text_prompt_asks_sam_3_for_every_instance`; HTTP `a_box_selects_exactly_the_box`, `points_together_select_one_object_a_square_around_each`, `a_text_prompt_finds_every_instance_best_first` | 🟡 wiremock / ✅ mock |
| response | `masks[{png_base64, score, box}]`, best first, empty masks left out, at most `max_masks`; boxes measured by litegen | masks as data URIs (or URLs, fetched with no key); `scores[i]`, else `metadata[{index, score}]`; fal's own `[cx, cy, w, h]` boxes are not used | scores 0.95 (points/boxes), 0.9 and 0.8 (text, sent worst first) | core `a_coloured_mask_on_transparency_becomes_white_on_black_with_its_box`, `a_mask_of_another_size_is_scaled_to_the_image`, `empty_masks_are_left_out_and_the_rest_come_best_first`; OpenAPI `segmentation_documents_its_prompts_its_masks_and_the_catalog_fields` | 🟡 wiremock / ✅ mock |
| refusals, before billing | 400: `param_required` (no prompts, empty text), `capability_unsupported` (a prompt type the row lacks), `param_out_of_range` (over `max_items`, two text prompts, label not 0/1, a box with no area), `param_conflict` (text mixed with points or boxes; only label-0 points), `prompt_out_of_bounds`, `image_unreadable`, `model_task_mismatch`, `model_media_type_mismatch`; 404 `model_not_found` | `max_items` 64 is litegen's (fal documents no cap) | `max_items` 16 | validator `segmentation_prompts_are_checked_against_the_model_before_billing`, `segmentation_prompts_must_fall_inside_the_image`, `a_segmentation_model_is_served_only_where_segmentations_are`; HTTP `a_request_the_model_cannot_serve_is_refused_before_anything_is_billed` (no request log) | ✅ |
| vendor errors | a vendor 4xx is `vendor_rejected` with fal's `detail[0].msg`; 5xx retried like an image | 422 → `RequestFailed {422, not retryable}` | — | adapter `sam_3_refusing_the_request_is_the_vendors_error` | 🟡 wiremock |
| billing | once per request | $0.005 (SAM 3), $0.01 (SAM 3.1) per request | $0.005 | HTTP `a_segmentation_is_charged_the_rows_price`; conformance `fal_sam_rows_take_all_three_prompt_types_and_at_most_32_masks` | ✅ |

Not verified live: no fal key is available here. Two choices rest on reading
fal's schema rather than a run **(unverified)**: that `prompt: ""` turns the
`"wheel"` default off for point/box requests, and that `apply_mask: false`
returns plain masks.

### Video

Every row here is capped at 🟡 by the family-wide validator gap noted above,
even where provider evidence is strong.

| param | kind | validator rule | # models | Proof | Status |
|---|---|---|---|---|---|
| `duration_seconds` | Float (39 models) / Int (4 models) | range | 43 | validator: none (`validate_video` untested). provider: `runway::tests::submits_runway_job_and_returns_handle` (`body["duration"]==5`) — **note the outbound key is `duration`, not `duration_seconds`; this row is exactly the kind of silent rename this doc exists to surface**. conformance: `vidu_q1_duration_and_resolution_match_the_model_map`, `bedrock_nova_reel_duration_matches_the_text_video_task`. | 🟡 |
| `resolution` | String enum | enum | 31 | validator: none. provider: `google::tests::submits_veo_job_and_sends_api_key_header` (`body["parameters"]["resolution"]=="720p"`), `leonardo::tests::submits_image_to_video_and_polls` (`body["resolution"]=="RESOLUTION_720"`). conformance: `vidu_q1_duration_and_resolution_match_the_model_map`. | 🟡 |
| `aspect_ratio` | AspectRatio | enum `allowed` | 26 | validator: none. provider: setters exist in `kling.rs`, `luma.rs`, `pixverse.rs`, `vidu.rs`, `fal.rs`; the only *assertion* found is a negative case, `fal::tests::*` (`body.get("aspect_ratio").is_none()` for ltx-video, which doesn't support it) — **no test proves the correct value reaches the body for a model that does support it**. conformance: `runway_video_aspect_ratios_are_in_the_gen4_enum`. | 🟡 |
| `seed` | Seed | range | 13 | validator: none. provider: setters exist in `bedrock.rs`, `vidu.rs`, `pixverse.rs`, `runway.rs`, `fal.rs`, `replicate.rs` — **zero assertions on any of them**; a regression that dropped or mis-mapped video seed would go unnoticed by the suite. conformance: n/a. | 🟡 |
| `negative_prompt` | String | max_length | 4 | validator: none. provider: the setter is in `kling.rs` (PixVerse's endpoints have no such field, and its dead write is gone) — **zero assertions** on the video value. conformance: n/a. | 🟡 |
| `fps` | Int | range | 4 | validator: none. provider: `bedrock.rs` sets `video_config["fps"]` — **zero assertions anywhere in the suite**. conformance: n/a. | 🟡 |

### Video operations (3D doc §5, P2)

`extend`, `retake` and `video_edit` models (their `task`) work on a
**`source_video`** — `{type: generation | url | base64, value, format?}`, as
`source_model` — which litegen reads and measures before anything is
reserved: a generation after the same access check `GET /v1/generations/{id}`
makes (finished, with a stored video), a URL fetched as a public one, or
base64 with its `format`. Its row's `params.source_video` lists the containers
it takes, its shortest and longest source, whether it chains only its own vendor's
generations (`own_generations_only`, refused otherwise with
`source_not_chainable`; Luma and Kling work so) and, for an extend model, its
`extend_output` (`full` | `added`). litegen splices nothing: the finished job
reports **`segments: [{start_s, end_s, origin: source | generated}]`**, the
plan recorded at submit from the request, the source's length and the row's
`extend_output`, on the live poll and the row answer alike.

| task | request | mock | proof | status |
|---|---|---|---|---|
| `extend` | `source_video`, `direction` (`forward` \| `backward`), `duration_seconds` (the length to add), `prompt` | `mock/extend-video`: GIF sources, the whole clip back, every source frame copied byte-for-byte (the `gif` crate, no re-quantising) | HTTP `extending_forward_keeps_the_source_frames_first_and_says_so`, `extending_backward_puts_the_new_frames_first` | ✅ mock |
| `extend` on `fal/flux-3-extend-video`, `-video-draft` | the same, `forward` only, plus `resolution` (not the draft), `aspect_ratio`, `audio` | `POST {queue}/blackforestlabs/flux-3/extend-video[/draft]`: the MP4 as a `data:` URI in `video_url` (one over 50 MB, or not MP4, refused before the call), `duration`, `generate_audio`; answers the new footage alone (`extend_output: added`) | adapter `flux_3_extend_video_on_fal_sends_the_source_clip_inline`, `flux_3_extend_video_on_fal_refuses_a_source_it_does_not_take`; conformance `fal_flux_3_extend_video_rows_are_carried_with_fals_contract` | 🟡 wiremock |
| `retake` | `source_video`, `time_range: {start_s, end_s}` (required), `replace` (`video` \| `audio` \| `both`), `prompt`; the row's `time_range` spec sets `min_window_s` (LTX's 2 s) and `whole_seconds` (Runway) | `mock/retake-video`: regenerates every frame starting in the window (at least 0.5 s), copies the rest | HTTP `a_retake_regenerates_only_its_window`; validator `a_window_off_a_whole_second_grid_is_refused_where_the_model_keeps_one` | ✅ mock |
| `video_edit` | `source_video`, `prompt`, `reference_images`, `time_range` where the model takes one; strength stays in `extra` | — (segments: the window, or the whole clip, generated) | loader `every_video_operation_names_its_source_and_only_those_do` | ✅ catalog |

Refused before billing (HTTP `an_operation_the_source_or_model_cannot_serve_is_refused_before_billing`,
no log): no `source_video` on an operation (`source_video_required`), a value
outside `direction`/`replace` or a container the row lacks
(`param_enum_mismatch`), a retake without a window (`param_required`), a window
too short, off-grid, not a window or past the source's end
(`param_out_of_range`), a source the caller cannot read (404
`source_not_found`), unfinished (409 `source_not_ready`), unreadable, too
short or too long (422), or, where the price follows it, of a length its own
parts disagree about (422, with the command that fixes it), `source_video` on a
plain generation (`param_unsupported`). The
loader requires `params.source_video` of every video task but `generate` (and
refuses it there), `extend_output` of an extend and `time_range` of a retake.
OpenAPI `video_operations_document_their_source_window_and_segments`; SDKs TS
`video operation types`, Python `TimeRange` and `VideoSegment` mirrored.
Vendors (LTX, Luma `ray-3.2`, Runway `aleph2`, Veo 3.1, PixVerse v6, Seedance
2.x, Wan 2.7) are §5's candidates; none is wired.

### Video controls for sprites (L10)

`camera` (`fixed` | `auto`), `audio` (bool) and `loop` (bool) are request
fields where a row declares them (strict refuses, lax drops and reports an
undeclared one); the listing serves `supports_fixed_camera`,
`supports_audio_toggle`, `supports_loop` and `duration_values` — a
`duration_seconds` param may list the only values its vendor takes, and any
other is 400 `param_enum_mismatch`. Every finished video reports `media
{duration_s, fps, width, height, has_audio}`, read from the kept bytes (MP4/MOV
boxes or GIF frames) and recorded on its asset.

| control | rows | wire | proof | status |
|---|---|---|---|---|
| `camera: fixed` | `bytedance/doubao-seedance-1-0-pro-250528`, `seedance-1-0-pro-fast-251015` | `camera_fixed: true` | `submits_seedance_task_and_polls` | 🟡 wiremock |
| `audio` | every `bytedance/dreamina-seedance-2-*` row (`generate_audio`, default on), `fal/ltx-2.3`, `fal/ltx-2.5-pro`, `-fast`, `fal/flux-3-video`, `-video-draft`, `-max-video`, `fal/flux-3-extend-video`, `-extend-video-draft` (`generate_audio`, on), fal's resold video rows that have a switch (each vendor's name for it, always sent where it sets the price), `kling/video-kling-v2-6`, `-v3`, `-v3-omni` (`settings.audio` native/off, off), `pixverse/v6`, `c1`, `v6-max`, `v5.6`, `v5.5` (`generate_audio_switch`, off), `pixverse/v7` (the same switch, no default stated), MiniMax's seven H3 video rows (`generate_audio`, on), `vidu/viduq3-turbo`, `-pro` (`audio`, on) | as listed | `submits_fal_video_job_and_returns_handle`, `submits_text2video_with_jwt_and_polls`, `submits_text_to_video_and_polls`, `submits_text2video_with_token_auth_and_polls` | 🟡 wiremock |
| `loop` | `luma/dream-machine`, `ray-2`, `ray-flash-2`, `fal/luma-ray-3.2` | `loop`; refused with a last frame ("Loop is not supported for keyframes"), and on fal at 10 s | `submits_luma_job_with_first_frame_keyframe`, `what_luma_cannot_make_is_refused_before_any_call`; conformance `every_luma_video_row_takes_loop` | 🟡 wiremock |
| `duration_values` | Kling 2.5 Turbo / 2.6 (5, 10), MiniMax Hailuo 02 / 2.3 / 2.3 Fast (6, 10), fal LTX-2.3 (6, 8, 10), Leonardo Kling 2.5 (5, 10), PixVerse v3.5 / v4.5 / v5 (5, 8) and v5.5 / v5.6 (5, 8, 10), Luma Dream Machine / Ray 2 / Ray Flash 2 (5, 9), Hunyuan Video / Video I2V (5 only, as a 5–5 range) | the validator refuses others | HTTP `controls_and_durations_a_model_lacks_are_refused` | ✅ |
| `media` | every finished video | — | unit `an_mp4_says_its_length_rate_size_and_audio`; HTTP `a_looping_still_silent_clip_reports_what_came_back` (`mock/sprite-video`: 64×64, 10 fps, 2 s, silent, last frame = first) | ✅ |

Kling's audio prices (Task 17) now read the canonical `audio`, as do
PixVerse's.

### Timed keyframes (3D doc §5)

A `keyframe` reference carries `time_s`, seconds from the start of the clip;
`first_frame` and `last_frame` stay, as names for 0 s and the clip's end. The
row's `keyframe` role says how times are placed (`timing: any | even`, and a
`time_step_s` grid where the vendor takes only multiples of it); the listing
serves `supports_keyframes`, `max_keyframes` and `keyframe_timing`. Before
anything is reserved the validator refuses `time_s` on another role
(`param_unsupported`), a keyframe without one (`keyframe_time_required`), one
outside the clip or two at one time (`keyframe_time_out_of_range`), one off the
grid (`keyframe_off_grid`) and uneven times on an `even` model
(`keyframe_timing_uneven`; left out, litegen spaces them), and hands the
keyframes on in time order.

| behaviour | `pixverse/v5-multi-transition` | `mock/keyframe-video` | proof | status |
|---|---|---|---|---|
| times → vendor form | `multi_transition` items in time order, each `duration` the whole seconds to the next keyframe, the last 0, every segment carrying the prompt; the first keyframe must sit at 0 s, and two keyframes at most 8 s apart, three or more at most 5 s (refused at the quote and before any call) | frame `round(time_s × fps)` is the keyframe's image, unchanged; blends between | adapter `timed_keyframes_reach_multi_transition_as_segment_durations`, `a_multi_transition_starts_at_its_first_keyframe`, `a_multi_transition_segment_past_pixverses_limit_is_refused`; HTTP `the_frame_at_each_keyframes_time_is_that_keyframes_image` | 🟡 wiremock / ✅ mock |
| catalog | 2–7 keyframes, `timing: any`, `time_step_s: 1` | 0–8, `timing: any` | HTTP `the_listing_says_which_models_take_timed_keyframes`; loader `a_keyframe_role_says_how_its_times_are_placed`; OpenAPI `timed_keyframes_document_their_time_and_each_models_timing` | ✅ |
| refusals, before billing | the codes above | the codes above | HTTP `keyframe_times_are_checked_before_anything_is_billed`; validator `keyframes_reach_the_vendor_in_time_order`, `even_keyframes_are_spaced_by_litegen_or_must_already_be_even`, `a_keyframe_off_the_vendors_grid_is_refused` | ✅ |

Not carried yet: Luma `ray-3.2` (frame indexes on a 24 fps grid, up to 64)
lives on Luma's separate Agents API, and Runway `aleph2` takes keyframes only
on video-to-video, which needs `source_video` (P2). Not verified live: no
PixVerse key is available here.

## 3D (`model3d`)

**fal, Meshy, Tripo and Runway make meshes.** This table holds fal's first
three rows, `fal/hyper3d-rodin`, `fal/trellis` and `fal/hunyuan3d-v2`, mapped
by `litegen-core/src/providers/model3d/fal.rs`. The rows of 2026-12-23, on fal
and on Meshy's and Tripo's own APIs, are under
[Mesh models](#mesh-models-2026-12-23); fal's multiview rows
`fal/tripo-h3.1-multiview` and `fal/hunyuan3d-v3.1-pro` (retires 2027-02-08) under
[Multiview-to-3D](#multiview-to-3d-3d-doc-3e).
Every cell below was read from that endpoint's own schema,
`https://fal.ai/api/openapi/queue/openapi.json?endpoint_id={endpoint}`
(re-read 2026-10-12), and is proven by name: a wiremock test asserting the
OUTBOUND field (`fal::tests::…`), a validator test against the shipped catalog
(`model3d_validation::…`), and the test that ties each `models/fal.yaml` row to
its arm of the adapter's endpoint table,
`fal::tests::each_catalog_row_declares_exactly_what_its_endpoint_takes` — so the
yaml and the adapter cannot drift apart silently. "—" means the endpoint's
schema has no such field: the row does not declare the param, and validation
refuses it (strict) or drops and reports it (lax) before the adapter runs.

| litegen param | ParamSpec | `fal-ai/hyper3d/rodin` | `fal-ai/trellis` | `fal-ai/hunyuan3d/v2` | Proof | Status |
|---|---|---|---|---|---|---|
| `prompt` | PromptSpec | `prompt`, ≤ 1024 chars; required when there is no image | — (`max_length: 0`) | — (`max_length: 0`) | `rodin_text_to_3d_sends_rodins_own_field_names` (`body["prompt"]`); `trellis_takes_image_url_and_never_a_prompt_or_a_format` and `hunyuan_takes_input_image_url_and_maps_texture_to_textured_mesh` (no `prompt` key); validator `rodins_prompt_limit_is_1024_characters_not_bytes`, `image_only_models_take_no_prompt`, `text_to_3d_needs_a_prompt_even_where_the_prompt_is_optional` | ✅ |
| `init` image(s) | RefInputSpec (`form: url`) | `input_image_urls[]` (≤ 5) | `image_url` (required) | `input_image_url` (required) | `rodin_image_to_3d_sends_every_image_as_an_array_and_no_empty_prompt`; trellis/hunyuan tests above; `an_uploaded_image_in_base64_form_is_sent_as_a_data_uri`; validator `image_only_models_require_their_image` | ✅ |
| `output_formats` | StringArray, `max_items: 1` | `geometry_file_format` — glb as the conversion source, or the vendor-native container asked for (fbx, usdz: `prefers_vendor_native`) | — (glb only) | — (glb only) | `rodin_text_to_3d_sends_rodins_own_field_names` (`glb` for `[glb, obj]`); `rodin_is_asked_for_its_own_fbx_rather_than_a_conversion` (`fbx`); trellis test (no format key); validator `rodin_serves_the_derivable_set_from_one_job_but_not_two_native_formats`, `glb_only_models_deliver_the_whole_derivable_set`; live, 2026-09-12 (below) | ✅ |
| `seed` | Seed | `seed`, 0..=65535 | `seed`, u32 | `seed`, u32 | rodin and trellis tests (`body["seed"]`); validator `rodins_seed_ceiling_is_its_u16_maximum`; adapter refuses rather than clamps: `requests_fal_would_only_reject_are_refused_before_submitting` | ✅ |
| `pbr` | Bool | `material`: `PBR` / `Shaded` | — | — | `rodin_text_to_3d_sends_rodins_own_field_names` (`PBR`); `rodin_is_asked_for_its_own_fbx_rather_than_a_conversion` (`Shaded`); validator `texture_and_pbr_go_only_where_the_vendor_has_a_field_for_them` | ✅ |
| `texture` | Bool | — | — | `textured_mesh` (fal charges 3×) | `hunyuan_takes_input_image_url_and_maps_texture_to_textured_mesh`; validator `texture_and_pbr_go_only_where_the_vendor_has_a_field_for_them` | ✅ |
| `target_polycount`, `topology`, `symmetry`, `rig`, `negative_prompt` | Int / String / Bool | — | — | — | refused in strict, dropped and cleared in lax: `every_3d_param_is_refused_in_strict_and_dropped_in_lax_where_undeclared` (on TRELLIS); honoured where declared: `every_declared_3d_param_passes_through_on_the_model_that_declares_it` (mock) | ✅ (refusal) |
| `extra` (allowlisted) | `extra_allowlist` | quality, tier, use_hyper, TAPose, condition_mode, bbox_condition, addons | mesh_simplify, texture_size, ss_*, slat_* | num_inference_steps, guidance_scale, octree_resolution | trellis and hunyuan tests (passed through verbatim); `an_extra_field_never_overrides_a_canonical_one`; validator `a_vendor_field_outside_the_allowlist_is_refused_in_strict_mode` | ✅ |

The vendor's answers are proven the same way: `queue_states_map_to_pending_and_processing`,
`completed_downloads_the_mesh_and_rodins_textures_with_their_dimensions`,
`completed_with_an_error_is_failed_with_fals_message_and_type`,
`a_stored_error_result_is_fals_verdict_but_a_gateway_blip_is_not` (the 422
`detail`-array and `error_type` paths the live runs could not reach),
`a_submit_error_carries_fals_message_and_its_retry_verdict`,
`a_transient_status_failure_stays_retryable`,
`a_definitive_status_failure_is_not_retried_forever`,
`a_mesh_that_will_not_download_fails_or_retries_by_cause`,
`asset_urls_must_resolve_to_a_public_address`,
`the_key_only_goes_to_the_configured_queue_origin` and
`cancel_maps_fals_three_answers`.

### Mesh models (2026-12-23)

18 rows on fal, six on Meshy's API v2 and four on Tripo's v3. A param the
request leaves out goes out as the row's default, which is what the quote
charges for. Two models always get a face count, because left alone they make
more than litegen reads (128 MiB, 4,000,000 triangles): Meshy 7.5 (remeshed to
300,000 unless asked otherwise, as is 7.1 on Meshy's own API) and Tripo H3.5
(`face_limit` 2,000,000).

| litegen param | fal: Hunyuan3D 3.6 | fal: Meshy 7.5, 7.1, T3 Preview, T2.5, T2 | fal: Tripo H3.5, P2, H3.1, P1 | fal: Rodin Gen-2.5 and Fast; Low-Poly | fal: Seed3D 3.0; TRELLIS.2; Hi3D 3.0; Idol Max and Turbo | `meshy/*` (v2) | `tripo/*` |
|---|---|---|---|---|---|---|---|
| `prompt` | text only | `prompt`; beside an image `texture_prompt` | text only (P1: none, as fal prices no text arm) | `prompt`, with images too | — | `prompt`; beside an image `texture_prompt` | text only |
| `init` | `image_url` | `image_url` | `image_url` | `image_urls[]` (≤ 5) | `image_url` | `image_url` | `input` (uploaded) |
| `view-*` | `view_images[] {view, image_url}` beside the front | 7.5, 7.1: `image_urls[]` (≤ 4, front first) | H3.5: `image_urls[]` by position | Rodin: `image_urls[]`; Low-Poly: with `image_labels[]` | Seed3D, Hi3D: a field per view | 7.5, 7.1, 6 Lite: `image_urls[]` (≤ 4, front first) | `inputs[] {<view>: file}` |
| `texture` | `generate_type` Normal \| Geometry | `mode` full \| preview for text, `should_texture` for images (T3: both) | `texture` (off only with `pbr` off too) | `material: None` | `texture` / `enable_texture` | `should_texture` | `texture` (off only with `pbr` off too) |
| `pbr` | `enable_pbr` | `enable_pbr` | `pbr` (not P1) | `material` PBR \| Shaded | Hi3D, Idol: `enable_pbr` | `enable_pbr` | `pbr` |
| `target_polycount` | `face_count` | `target_polycount` (7.5 with `should_remesh`) | `face_limit` | Low-Poly: `face_count` | Hi3D: `face_count` | `target_polycount` (standard models with `should_remesh`) | `face_limit` |
| `topology` | — | `topology` (not T2.5, T2) | — (quads can come back as an FBX) | Low-Poly: `mesh_mode` Quad \| Raw | — | `topology` (not T2.5, T2) | — |
| `texture_resolution` | `2k`, `4k`, `8k` | 7.5, T3: `2k`, `4k`, `8k` | — (`extra.texture_quality`) | Low-Poly: `resolution` Basic \| High | TRELLIS.2: `texture_size` | `2k`, `4k`, `8k` | — (`extra.texture_quality`) |
| `seed` | — | — (text only, so left out) | `model_seed` | Rodin: `seed` ≤ 65535 | TRELLIS.2, Idol: `seed` | — | `model_seed` |
| `symmetry` | — | 7.1: `symmetry_mode` | — | — | — | — | — |
| `output_formats` | glb | glb, with Meshy's own fbx or usdz when promised (7.5, T3: `target_formats`) | glb | `geometry_file_format` | Seed3D: `output_format` (its fbx is a zip); Hi3D: `export_format`; else glb | `target_formats` | glb |

Proof, each comparing the whole outbound body: fal
`hunyuan_3_6_sends_text_one_image_or_labelled_views`,
`meshy_7_5_always_remeshes_and_names_the_containers_it_wants`,
`the_other_meshy_models_take_their_own_fields`,
`tripo_sends_a_face_limit_litegen_can_read_and_both_texture_switches`,
`rodin_2_5_takes_one_material_and_its_images_beside_a_prompt`,
`hyper3d_low_poly_labels_each_view_and_names_its_polygons`,
`the_image_only_models_take_their_own_fields`; Meshy
`a_standard_model_is_textured_and_remeshed_in_one_call`,
`each_meshy_model_sends_its_own_face_count_and_topology`; Tripo
`each_mode_goes_to_its_own_endpoint_with_the_rows_model_version`. A prompt an
endpoint has no field for is refused, or dropped when `strict` is false
(`a_prompt_beside_an_image_the_endpoint_cannot_read_is_refused`,
`a_texture_prompt_for_an_untextured_mesh_is_refused`). Results:
`a_meshy_result_delivers_the_containers_the_job_wanted`,
`idol_delivers_its_game_ready_mesh`,
`a_finished_model_downloads_what_was_wanted_and_its_preview`. Bounds:
conformance `fal_mesh_rows_offer_what_their_endpoints_take`,
`meshy_generation_rows_offer_what_api_v2_takes`,
`tripo_generation_rows_offer_what_tripos_versions_take`; prices
`varying_rows_price_the_variant_asked_for`. Status: 🟡 wiremock; no fal, Meshy
or Tripo key is available here.

### 3D operations (3D doc §2 rule 1, §3A)

An operation is a model whose `task` is not `generate`; it works on the mesh
named by `source_model`. The catalog declares what its vendor takes
(`params.source_model`: `formats`, `max_bytes`, `max_faces`, `requires_skin`,
`requires_texture`), and litegen holds the source to it before the billed
submit.

| litegen param | ParamSpec | rule | `mock/rig-3d` | proof | status |
|---|---|---|---|---|---|
| `source_model` | `source_model` | `{type: generation \| url \| base64, value, format?}`; `format` required for url/base64 (`source_format_required`), from the `Model3dFormat` vocabulary (`source_format_unsupported`). Required by every operation (`source_model_required`); refused (strict) / dropped (lax) elsewhere. A generation is read back after the `GET /v1/generations/{id}` access check: another org's or a mesh-less one is 404 `source_not_found`, an unfinished one 409 `source_not_ready`. Read with litegen's own reader; 422 `source_too_many_faces`, `source_too_large`, `source_not_rigged`, `source_not_textured`, `source_format_unsupported` before anything is reserved. Converted to the first accepted container when the source is in another. | glb only, ≤ 50 MiB, ≤ 20,000 triangles; chains a mock generation by the mock's own task id (`delivery: vendor_task`), else inline (`data_uri`) | loader: `a_3d_operation_declares_what_source_it_takes`, `a_3d_operation_without_a_source_model_is_refused`, `source_model_formats_come_from_the_mesh_vocabulary`. validator: `source_model_is_refused_in_strict_and_dropped_in_lax_where_undeclared`, `an_operation_without_its_source_is_refused`, `a_url_or_base64_source_needs_its_format`, `a_source_format_outside_the_vocabulary_is_refused`, `an_operation_needs_neither_a_prompt_nor_a_reference_image`. reader: `proxy::model3d_source::tests::*` (byte-for-byte pass-through, fbx → glb conversion with the received bytes' hash, every refusal, skinned and textured fixtures). HTTP: `tests/source_model_api.rs` (lineage `metadata.source = {generation_id, sha256, format, received_format, facts, delivery}`; another org's source 404; unfinished 409; a 20,001-triangle OBJ refused with no log or row; fbx base64 converted for a glb-only model). conformance: `every_3d_operation_declares_the_source_its_vendor_takes`. | ✅ (mock) |
| `reference_images[].type: "generation"` | `RefImageKind` | A stored image generation's id; read back after the same access check and sent as inline bytes, so every vendor form takes it. Another org's, a non-image, or a vanished one is 404 `source_not_found` (`param: reference_images`); unfinished 409. | — | `a_stored_image_is_a_reference_by_its_generation_id` (an image edit and image-to-3D from a stored image), `an_image_reference_another_org_owns_is_not_found`, `a_mesh_is_not_an_image_reference` | ✅ |
| row `vendor_account` | — | Every 3D row records the vendor account it ran on (`org:<id>` for an org credential, else `platform`); a source chains by the vendor's task id only on the same provider and account. | — | `a_rig_chained_by_generation_id_records_its_lineage` | ✅ |

### Rigging (3D doc §3B)

A `rig` model turns a mesh into a skinned one. Before the billed call litegen
runs the vendor's free preflight (`Model3dProvider::preflight`), after the
caller's limits and quota are checked: a refusal answers 422 with its code
(`not_riggable`) and settles the reservation to nothing.

| litegen param | ParamSpec | `tripo/rig` | `fal/meshy-rig` | `mock/rig-3d` | proof | status |
|---|---|---|---|---|---|---|
| `source_model` | `source_model` | `input`: the source's own Tripo task id when it is a Tripo job on the same account (`delivery: vendor_task`), else `POST /v3/files` multipart `file` → `file_token` (`upload`); glb, fbx, obj, stl ≤ 150 MB and 100,000 faces | `model_url` = the glb as a `data:model/gltf-binary;base64,…` URI (`data_uri`); glb ≤ 100 MB, ≤ 320,000 faces, textured (re-checked in the adapter) | any glb ≤ 20,000 triangles | tripo: `the_preflight_uploads_the_source_and_asks_rig_check`, `a_chained_source_goes_to_tripo_by_its_own_task_id`; fal: `meshy_rigging_sends_the_source_as_a_glb_data_uri_and_the_height`, `an_operation_without_its_source_is_refused_before_any_call`; conformance: `tripo_rig_takes_what_tripos_rig_endpoint_accepts`, `fal_meshy_rig_takes_a_textured_glb_within_meshys_limits` | 🟡 wiremock |
| `skeleton` | `string` (`Model3dSkeleton`) | `rig_type` (`humanoid` → `biped`, `other` → `others`); rig `model` `v3.0-20260909` for biped/others, `v2.5-20260210` for creatures; omitted → what rig-check found | — (humanoid only) | `humanoid` only | `a_humanoid_rig_asks_for_v3_and_the_requested_naming`, `vendor_naming_sends_no_spec_and_a_creature_asks_for_v2_5`, `an_omitted_skeleton_rigs_what_rig_check_found`; validator `a_skeleton_or_naming_the_rig_does_not_offer_is_refused`; loader `rejects_skeleton_and_joint_naming_outside_their_vocabularies` | 🟡 wiremock |
| `joint_naming` | `string` (`Model3dJointNaming`) | `spec` (`vrm`, `mixamo`, `unity`, `unreal`; `vendor` sends none); refused on a non-humanoid rig before any call | not sent: `vrm`, `unity`, `mixamo` are litegen's renames of Meshy's names (also on `meshy/rig`) | `vrm` emits VRM 1.0 bone names itself; `unity`, `mixamo` are litegen's renames | `a_humanoid_rig_asks_for_v3_and_the_requested_naming`, `joint_naming_on_a_creature_is_refused_before_any_call`; HTTP `vrm_joint_naming_delivers_vrm_bone_names`, `unity_and_mixamo_naming_are_litegens_renames_of_the_vendors_joints`; unit `a_rig_litegen_can_read_is_renamed_bone_for_bone_into_another_scheme`; validator `a_humanoid_naming_scheme_on_another_skeleton_is_refused` | 🟡 wiremock / ✅ mock |
| `height_m` | `float` | — | `height_meters` (any positive value) | scales the humanoid (0.5–3 m) | `meshy_rigging_sends_the_source_as_a_glb_data_uri_and_the_height`, `meshy_rigging_without_a_height_leaves_merely_the_source`; HTTP `height_m_sets_the_rigged_characters_height`; validator `a_height_outside_the_rigs_range_is_refused` | 🟡 wiremock / ✅ mock |
| `output_formats` | `string_array` | `out_format`: `fbx` when fbx is promised, else `glb`; with `format_source: glb`, `glb` (litegen makes the fbx from it) | the endpoint returns both; glb is downloaded, Meshy's own fbx too when promised | glb | `an_fbx_promise_asks_tripo_for_its_own_fbx`, `an_fbx_made_from_the_glb_asks_tripo_for_its_glb`, `a_finished_rig_downloads_the_promised_containers` | 🟡 wiremock |
| preflight | — | `POST /v3/animations/rig-check` (free), polled at `GET /v3/tasks/{id}`: `riggable: false`, a failed check, or a `rig_type` other than the requested skeleton → 422 `not_riggable` | none | a flat source (thinnest side < 1 % of longest) → 422 `not_riggable` | `a_source_rig_check_refuses_is_not_riggable`, `a_skeleton_rig_check_did_not_find_is_not_riggable`; HTTP `a_source_the_vendor_cannot_rig_is_refused_before_anything_is_billed` (no row, no log) | 🟡 wiremock / ✅ mock |
| manifest `skin` | — | measured from the delivered file | measured | `the_mock_rig_reports_its_skeleton_exactly` (§3I's joints and humanoid map) | `a_rig_no_table_knows_reports_the_requested_skeleton_and_no_humanoid_map` | ✅ |

**litegen's renames (3D doc §3B, P2).** Where the vendor cannot name joints
in the asked scheme, delivery renames a humanoid rig it can read: it reads
the joints with its humanoid tables (VRM, Unity, Mixamo, Meshy, the mock),
then renames every bone that the asked scheme's table names — `vrm`, `unity`,
or `mixamo` (with its `mixamorig:` namespace); other joints keep their names,
nothing else changes, and the vendor's own file is kept as `original`. A rig
already named so (the vendor did it) is left alone; a rig no table reads
keeps the vendor's names, with a delivery note. `unreal` has no table (no
official UE5 Manny list), so it is offered only where the vendor names it
(Tripo's `spec`). Every scheme but `vendor` names humanoid bones: with a
non-humanoid `skeleton` (asked or the row's default) it is 400
`param_conflict`.

Tripo statuses map `queued` → pending, `running` (and any unknown status) →
processing, `success` → completed after downloading `output.model_url` with no
key, and `failed`, `cancelled`, `banned`, `expired` → failed with Tripo's
`error_message` (`every_task_status_is_mapped`). Its error envelope
`{code, message, suggestion}` reaches the caller; a 429 or 5xx on submit is
retryable, a lost reply is not (`tripos_error_envelope_reaches_the_caller`).
Not verified live: no Tripo or fal key is available here.

`fal/hyper3d-rig` (Deemos, 2026-12-23) sends the glb as `model_url`,
`skeleton` as `bone_template` (`humanoid` → `human`, `avian` → `bird`;
omitted, Hyper3D picks one) and the one container it wants as
`geometry_file_format` (`hyper3d_rigging_names_one_container_and_a_bone_template`,
`a_hyper3d_rig_is_its_model_mesh_in_the_container_asked_for`). It offers no
`joint_naming`: no humanoid rig of its has been read here.

A source chained by task id whose task the vendor no longer has (Tripo keeps
files 7 days, Meshy 3) is sent as a file instead, for a rig or a texture
(`a_chained_source_tripo_no_longer_has_is_uploaded`,
`a_chained_source_meshy_no_longer_has_is_sent_as_a_file`).

### Animation (3D doc §3C)

An `animate` model adds one clip per `animations[]` entry to a rigged source,
in request order. litegen names the clips exactly as asked (dropping a static
pose clip a vendor adds, and failing the generation when fewer clips come back
than were asked); a clip that leaves `name` out (or sends null) is named by the
validator before anything is quoted or stored (E11c): after its canonical
preset, else its preset id with every other character as `_`, a prompt clip
`clip-<n>` by its place, `-2`, `-3`, … on a taken name. It holds `in_place`
clips the vendor did not, keys every clip at
`fps` when the vendor did not, and measures each clip into the manifest from
its keys. An animate model returns its source's geometry, so its catalog row
says `native_orientation: {up: source, front: source}` and the delivered front
is the source manifest's.

| litegen param | ParamSpec | `tripo/animate` | `meshy/animate` | `mock/animate-3d` | proof | status |
|---|---|---|---|---|---|---|
| `animations[].preset` | `animation_list` | `animations` (≤ 5; the 16 v2.5/v3.0 preset ids, 10 tagged canonical) | `action_ids` (≤ 10, no repeats — refused before the call; 678 library ids with Meshy's names, 12 tagged canonical) | `mock:*` (3 canonical) | validator `a_clip_names_a_canonical_preset_or_one_of_the_models_own`; tripo `a_retarget_sends_the_rigs_task_id_its_presets_and_tripos_in_place_flag`; meshy `an_animation_goes_to_the_meshy_rig_with_its_action_ids_and_change_fps`, `a_repeated_action_is_refused_before_any_call`; conformance `tripo_animate_offers_the_retarget_presets_on_tripos_own_rig`, `meshy_rig_and_animate_take_what_meshys_endpoints_accept` | 🟡 wiremock / ✅ mock |
| `animations[].name` | — (optional: litegen names an unnamed clip) | renamed by litegen in order | renamed by litegen | renamed by litegen | validator `clip_names_are_unique_and_well_formed`, `an_unnamed_clip_is_named_after_its_preset_or_its_place`, `a_typed_name_is_kept_and_an_unnamed_clip_steps_around_it`, `an_unnamed_clip_whose_preset_gives_no_name_is_named_by_its_place`, `a_clips_refusal_names_its_place_in_the_list`; HTTP `an_unnamed_clip_is_delivered_under_the_name_litegen_gives_it`; delivery `a_pose_clip_beside_the_asked_ones_is_dropped_and_the_rest_named_in_order`, `a_vendor_returning_fewer_clips_than_asked_fails_the_delivery`; HTTP `one_clip_per_name_in_request_order_kept_in_place_by_the_vendor` | ✅ |
| `animations[].prompt`, `.duration_s` | `text_to_motion` | — | — (text-to-motion is a second billed task; not carried) | 1–10 s | validator `a_clip_is_exactly_one_of_a_preset_or_a_prompt`, `a_prompt_clip_lasts_within_the_models_text_to_motion_range`, `a_prompt_clip_needs_a_model_that_makes_motion_from_text`; HTTP `a_prompt_clip_lasts_the_duration_asked` | ✅ mock |
| `animations[].in_place` | `in_place: native \| litegen` | `animate_in_place: true` when every clip asks; otherwise litegen holds the in-place ones | litegen holds them (`in_place: litegen`) | natively when every clip asks | tripo `clips_that_differ_on_in_place_leave_it_to_litegen`; HTTP `a_travelling_clip_moves_one_metre_along_z_and_litegen_holds_the_in_place_one` (manifest `in_place_by`) | 🟡 wiremock / ✅ mock |
| `animations[].loop` | — | hint only | hint only | hint only | HTTP `one_clip_per_name_in_request_order_kept_in_place_by_the_vendor` (`loop_requested`) | ✅ |
| `fps` | `int` (3D: only beside `animations`) | — (litegen keys the clips) | `post_process: {operation_type: change_fps, fps}` at 24/25/30/60 (its fbx); litegen keys the glb | keys at `fps` | meshy `a_rate_meshy_cannot_make_is_left_to_litegen`, `a_finished_animation_downloads_the_glb_and_the_rate_changed_fbx_promised`; mesh `a_clip_is_rekeyed_at_the_asked_rate_and_left_alone_when_it_already_is`; HTTP `clips_are_keyed_at_the_requested_fps`; validator `fps_on_an_animation_stays_in_its_range` | 🟡 wiremock / ✅ mock |
| `source_model` | `source_model` | the rig's Tripo task id only; anything else → 422 `source_not_chainable` | `rig_task_id` only; anything else → 422 `source_not_chainable` | a rigged glb; unrigged → 422 `source_not_rigged` | tripo `a_source_tripo_did_not_rig_is_refused_before_any_call`; meshy `a_source_meshy_did_not_rig_is_not_chainable`; HTTP `an_unrigged_source_is_refused_before_anything_is_billed` | 🟡 wiremock / ✅ mock |

Meshy is called on API v2 since 2026-12-23 (v1 stops working on 2027-03-15).
`meshy/rig` maps `source_model` to `model_url` (a glb `data:` URI) or
`input_task_id`, `skeleton` to `animation_type` (biped | quadruped) and
`height_m` to `height_meters` (`a_rig_sends_the_source_as_a_glb_data_uri_with_its_height_and_skeleton`).
A humanoid also gets `skeleton_template: meshyrig` (v2's default is `mixamo`)
and the row's 1.7 m when no height is asked for
(`a_humanoid_rig_keeps_meshys_own_skeleton_at_the_rows_height`).
Meshy statuses map PENDING → pending, IN_PROGRESS → processing, SUCCEEDED →
completed, FAILED and CANCELED → failed with `task_error.message` and its code
(`every_task_status_is_mapped`, `a_failed_task_says_which_problem_meshy_names`); a create is never re-sent after a 5xx, as
Meshy asks (`meshys_message_reaches_the_caller_and_a_create_is_never_resent_after_a_5xx`).
Not verified live: no Tripo or Meshy key is available here.

### Texture, remesh, segment (3D doc §3F)

Operations on a mesh, submitted to `POST /v1/models3d/generations` like any
3D job: `source_model` names the mesh (a generation id, a URL or base64) and
is checked against the row's `params.source_model` before billing (§3A). Each
keeps its source's axes (`native_orientation: source`).

| task | request | delivered and measured | mock | proof | status |
|---|---|---|---|---|---|
| `texture` | `source_model`; `prompt` and/or a `style` reference image (neither: 400 `param_required`); `pbr`; `texture_resolution`, an int enum of the row's `values` (listed as `texture_resolutions`; anything else `param_enum_mismatch`; a row must list them, loader); `keep_uvs` (listed as `supports_keep_uvs`) | `materials[].maps` names the maps; `uv_sets` | `mock/texture-3d`: one material — `base_color`, plus `metallic_roughness` and `normal` with `pbr` — each `texture_resolution` px square; planar UVs unless `keep_uvs` | HTTP `texturing_paints_the_source_and_the_manifest_names_its_maps` (reads the delivered map's size), `a_texture_request_says_what_to_paint_and_asks_a_size_the_model_makes` (no log); loader `a_texture_resolution_lists_the_sizes_the_model_paints_at` | ✅ mock |
| `remesh` | `source_model`, `target_polycount`, `topology` (`triangle` \| `quad`) | `triangle_count` | `mock/remesh-3d`: a ring of exactly `target_polycount` triangles, or `target_polycount / 2` quads (two triangles each in glTF) | HTTP `remeshing_delivers_the_asked_triangle_count` | ✅ mock |
| `segment` | `source_model` | one glTF node per part, named with the vendor's label or `part_<n>` (n: its place among the mesh-bearing nodes); the manifest's `parts: [{name, node, triangle_count, bounds}]`, absent on every other model's mesh | `mock/segment-3d`: triangles split by their centre along X, the −X half labelled `negative_x`, the +X half unlabelled (delivered `part_1`) | HTTP `segmenting_splits_the_source_into_named_parts`; unit `unnamed_parts_are_named_by_their_place_and_labels_are_kept`, `each_mesh_node_is_a_part_with_its_own_triangles_and_world_bounds` | ✅ mock |

Conformance `texture_remesh_and_segment_models_take_what_they_work_from_and_keep_its_axes`;
OpenAPI `texture_remesh_and_segment_document_their_params_and_the_parts`;
SDKs: TS `3D operation types`, Python `ScenePart` mirrored and
`Model3dGenerateParams` covering the new fields. Remesh and segment have no
vendor yet; §3H's candidates are Meshy `/v2/remesh`, Tripo `/v3/mesh/decimate`
and `/v3/mesh/segment`, and Tencent's smart topology and HY 3D Part. ⬜ vendor.

Texture has ten vendor rows since 2026-12-23:

| litegen param | `fal/meshy-v7-`, `-n1-`, `-v6-lite-retexture` | `fal/seed3d-v3-texture` | `fal/trellis-2-retexture` | `meshy/meshy-7-`, `-n1-`, `-6-lite-retexture` | `tripo/texture`, `tripo/texture-s1` |
|---|---|---|---|---|---|
| `source_model` | `model_url` (`data:` URI) | `mesh_url` | `mesh_url` | `input_task_id` or `model_url` | `input` (task id or upload) |
| `prompt` | `text_style_prompt` (not n1) | — | — | `texture_prompt` (not n1) | `texture_prompt.text` |
| `style` | `image_style_url`; n1 with several: `multiview_image_urls[]` | `image_url` (required) | `image_url` (required) | `texture_image_url`, or `multiview_image_urls[]` | `texture_prompt.image`, or `.style_image` beside a prompt |
| `pbr` | `enable_pbr` (not n1) | always | always | `enable_pbr` (not n1) | `pbr` |
| `texture_resolution` | `2k`, `4k`, `8k` (6 Lite: `2k`; n1: none) | `4k` | `texture_size` | as on fal | — (`extra.texture_quality`) |
| `keep_uvs` | `enable_original_uv` | `preserve_uv` | — | `uv_mode` preserve \| regenerate, else auto | — |
| `seed` | — | — | `seed` | — | `texture_seed` |

Meshy takes a prompt or an image, never both: both are refused, or the prompt
dropped when `strict` is false. Every row keeps its source's axes: Meshy's and
Seed3D's compared vertex by vertex on fal's own sample pairs, TRELLIS.2's read
from Microsoft's pipeline, Tripo's from its page alone (unverified). Proof:
`meshy_retexture_paints_from_a_prompt_or_style_images`,
`meshy_retexture_refuses_a_prompt_beside_a_style_image`,
`seed3d_and_trellis_2_paint_from_one_style_image`; Meshy
`a_retexture_paints_the_source_from_a_prompt_or_style_images`,
`a_retexture_takes_a_prompt_or_images_not_both`; Tripo
`a_texture_request_paints_from_a_prompt_a_style_image_or_both`; conformance
`rig_and_texture_rows_take_what_their_endpoints_take`. 🟡 wiremock.

### Opt-in placement (3D doc §3D)

`ground: true` (lowest point at y = 0), `center: true` (bounds centred on x
and z) and `height_m` (that tall at rest) are request fields on every 3D
model, listed as `supports_placement`: litegen applies them on delivery,
after orientation, as one new root node (`litegen_placement`) over the whole
scene — a uniform scale about the origin, then the move — so skins, clips and
the vendor's own file (kept as `original`) are untouched. A rig model that
declares `height_m` still sends it to its vendor too; elsewhere `height_m`
must be above 0 and at most 10,000 m (`param_out_of_range`).
`GET /v1/models/{id}` serves the three in `litegen_params` (E11a): `ground`
and `center` as `bool`, `height_m` as `float` with `max: 10000` and no `min`
(above 0 is exclusive). A rig that declares its own `height_m` keeps it in
`params` alone, served with litegen's 10,000 m ceiling when it states none,
since the validator holds it to that.

| field | rule | proof | status |
|---|---|---|---|
| `ground`, `center`, `height_m` | one root transform; bounds measured at rest (a skinned mesh's bind pose); a mesh already placed is left alone | unit `placement_scales_grounds_and_centres_through_one_new_root_and_leaves_skins_and_clips_alone`; HTTP `ground_center_and_height_place_the_mesh_and_keep_the_vendors_file`, `height_m_scales_a_rigged_animated_mesh_without_touching_its_skin_or_clips`, `placement_is_offered_on_every_3d_model_and_a_height_must_be_one`, `every_3d_model_serves_its_placement_fields_with_the_bounds_the_validator_keeps`, `a_declared_height_without_a_ceiling_is_served_with_the_ceiling_the_validator_keeps`; validator `every_3d_param_is_refused_in_strict_and_dropped_in_lax_where_undeclared` (height_m passes as placement); loader `litegen_params_cannot_be_set_from_yaml`; OpenAPI `placement_is_three_request_fields_and_a_listed_capability`, `the_served_schema_documents_the_fields_litegen_applies` | ✅ |

### Normalised delivery (3D doc §2 rule 3, §3D)

One step, `proxy::model3d_deliver::deliver`, runs on a finished job's files at
whichever observer sees completion first (the client's poll or the poller),
from one plan fixed at submit (`metadata.delivery`). It maps no vendor field;
it is what every vendor's mesh goes through before litegen stores it.

| behaviour | rule | proof | status |
|---|---|---|---|
| read | The vendor's mesh is read with litegen's own reader. One it cannot read (a required extension the reader doesn't implement, a corrupt file, a Draco stream past the reader's limits; Draco and meshopt themselves are read since mesh-gaps item 2, 2026-11-06, and `KHR_mesh_quantization` since 2026-10-12) fails the generation, naming it and any promised container that cannot be derived (P-R7). | `a_mesh_litegen_cannot_read_fails_the_delivery_and_names_what_is_missing`; HTTP `a_mesh_litegen_cannot_read_is_never_delivered`; `a_provider_that_under_delivers_an_underivable_format_fails_the_generation` | ✅ |
| orientation | A model whose `native_orientation` differs from +Y up / +Z front gets one root rotation; the manifest says `oriented_by: "litegen"`. Unproven: never turned, `front: "unverified"`. | `a_turned_mesh_is_rotated_to_face_z_and_the_vendors_file_kept`, `an_unproven_orientation_is_reported_never_guessed`; mesh `a_mesh_facing_x_is_turned_to_face_z`, `a_z_up_mesh_is_stood_up`; HTTP `a_turned_vendor_mesh_is_delivered_facing_z_with_the_vendors_file_kept`, `a_model_whose_orientation_is_unproven_says_so` | ✅ (mock) |
| extensions | No delivered glTF requires an extension: WebP textures become PNG; a KTX2 texture is dropped from the normalised copy and logged (P-R8); a vendor glb that declares `extensionsRequired` is rewritten. | `a_webp_textured_mesh_needs_no_extension_once_delivered`, `webp_textures_become_png_and_nothing_needs_an_extension`; HTTP `every_asset_hash_matches_the_bytes_litegen_serves` (empty `extensionsRequired`) | ✅ |
| names | Node names are made unique (`arm`, `arm_1`), so a bone map is unambiguous. | `duplicate_node_names_get_numeric_suffixes`, `duplicate_joint_names_are_delivered_with_numeric_suffixes` | ✅ |
| `original` | When litegen changed the mesh, every vendor mesh is kept as an asset of kind `original`; when nothing changed, the vendor's bytes are delivered as they arrived. | `a_conforming_mesh_passes_through_with_a_measured_manifest` (bytes unchanged), `a_turned_mesh_is_rotated_to_face_z_and_the_vendors_file_kept` | ✅ |
| `scene` manifest | Every delivered mesh carries `scene`, measured from its own bytes: `units`, `up`, `front`, `oriented_by`, `bounds`, vertex / triangle / UV-set counts, `vertex_colors`, `materials[].maps`, `skin` (`joints`, `root`, `bind_pose` t/a/unknown, VRM 1.0 `humanoid` map from the VRM, Unity, Mixamo, Meshy or litegen-mock naming tables), `animations` (`duration_s`, measured `in_place` with `root_travel_m`, `in_place_by`), `extensions_used`. | `a_conforming_mesh_passes_through_with_a_measured_manifest` (the mock cube exactly: 8 vertices, 12 triangles, no UVs, one material, bounds ±its scale), `a_rig_reports_its_skin_and_humanoid_map`; `mesh::inspect::tests::*` (validated against fal's published Meshy rig and animation samples); `mesh::humanoid::tests::*` | ✅ |
| both observers | The client's poll and the poller deliver the same files byte for byte, with the same manifests. | `the_client_and_the_poller_deliver_identical_assets` (mutation-checked: removing the poller's delivery fails it) | ✅ |
| `sha256` | Every stored asset's `sha256` is the hash of the bytes litegen serves for it. | `every_asset_hash_matches_the_bytes_litegen_serves` | ✅ |

### Proof: real billed runs against fal, 2026-09-12

Four generations across all three fal 3D models, plus six rejections that had to
cost nothing. ~$0.98 quoted. Everything below was validated by downloading the
bytes, not by trusting the sizes in the response.

| run | model | mode | asked for | delivered |
|---|---|---|---|---|
| A | `fal/hyper3d-rodin` | image-to-3d | glb, obj, stl, ply | glb (vendor) + obj, stl, ply (derived) |
| B | `fal/hyper3d-rodin` | **text**-to-3d | **fbx** | fbx (vendor) + **5 texture PNGs** |
| C | `fal/hunyuan3d-v2` | image-to-3d | glb, stl | glb (vendor) + stl (derived) |
| D | `fal/trellis` | image-to-3d | glb, obj | glb (vendor) + obj (derived) — **terminalised by the background poller, never client-polled** |

**Run A** — 35,394 triangles and 23,125 vertices identical across obj, ply and
stl; glb magic and declared length exact; obj free of `mtllib`/`usemtl`; stl
`84+50n` and not `solid`-prefixed; ply `binary_little_endian` with matching
header counts.

**Run B is the one that matters most.** It proves three things nothing else did:

- The **text-to-3D arm** works with no reference image at all.
- A container litegen **cannot derive** is asked of the vendor. This caught a
  real bug first: `vendor_format` preferred glb whenever the endpoint offered
  it, so `[fbx]` would have returned a glb and the completion guard would have
  failed a generation Rodin was perfectly capable of fulfilling — *after* it was
  billed. The FBX that came back carries the genuine
  `Kaydara FBX Binary \x00` header, passed through untouched.
- **`Model3dAssetKind::Texture` is produced for the first time.** The kind has
  been declared and consumed since 3D shipped with nothing ever filling it;
  Rodin's `textures` array fills it, and the `(stem, format)` rehost keying
  names them `texture.png`, `texture_1.png`, … rather than colliding.

**Run C** also confirmed fal's documented **2-concurrent limit**: it sat in
`IN_QUEUE` for ~90 s while A and B ran, surfaced correctly as `pending`.
Note its quote is the $0.16 base — fal charges 3× for a textured mesh, which is
recorded in the catalog's `variable_pricing` and deliberately not applied to the
estimate, since this endpoint cannot prove the multiplier.

Rejections, all at $0 and before any vendor call: `usdz` on a model that neither
emits nor derives it (`param_enum_mismatch`, listing the deliverable set);
`[glb, fbx]` on Rodin (`param_too_many` — 2 vendor jobs against `max_items: 1`);
a seed above Rodin's u16 ceiling; `symmetry` in strict mode; a text-only request
to an image-only model; an explicitly empty format list.

Still unproven: the 422 and `error_type` paths, which need a request fal itself
rejects rather than one we reject first.

### Superseded: the first single-run proof, `fal/trellis`

The first end-to-end evidence that any of this works against a vendor rather
than a mock. `fal/trellis` is **image-to-3D and emits GLB only** — the exact case
the design was built for.

Request: `output_formats: [glb, obj, stl, ply]` against fal's own example image.
Quoted $0.02, charged $0.02, terminal in ~20s (`IN_QUEUE` → `IN_PROGRESS` →
`COMPLETED`). Result — four containers from a one-container vendor:

| format | bytes | source | content-type served |
|---|---|---|---|
| glb | 1,819,360 | fal, verbatim | `model/gltf-binary` |
| obj | 1,325,575 | derived locally | `model/obj` |
| stl | 829,584 | derived locally | `model/stl` |
| ply | 421,179 | derived locally | `application/octet-stream` |

Structurally validated after download, not merely non-empty:

- **16,590 triangles and 12,824 vertices, identical across obj, stl and ply.**
- glb: `glTF` magic, version 2, declared length == actual length.
- obj: no `mtllib`/`usemtl` — the self-contained rule holds, so rehost renaming
  cannot break a sidecar reference.
- stl: binary, `84 + 50n` exact, and its header does **not** begin with `solid`
  — the guard against naive ASCII-detection elsewhere.
- ply: `binary_little_endian`, vertex and face counts matching the header.

`ply` is served as `application/octet-stream` deliberately: PLY has no IANA
registration, and inventing one would be worse — the same call made for `fbx`.

Still unproven by this run: Rodin and Hunyuan3D (not exercised), the `textures`
array (Rodin-only), and the 422/`error_type` paths, which need a deliberately
invalid request to trigger.

### `output_formats` is not like the other rows

Every other param is a hint the vendor may ignore; this one is a PROMISE —
whatever survives validation must be present on a `completed` generation or
the generation fails, enforced at all three observers of completion. Two
consequences for this matrix:

- `max_items` counts **vendor jobs, not deliverables**. litegen derives every
  container it can read locally (`litegen-core/src/mesh/`; since the
  2026-10-12 rewrite that is all ten — glb, gltf, obj, stl, ply, fbx, usdz, usda,
  3mf, dae — see `3d-format-conversion.md`), so any set of them costs one vendor
  job. Rodin's scalar field therefore serves `[glb, fbx]` from one job: its own
  fbx (`prefers_vendor_native`) with the glb derived from it. Before the
  rewrite fbx was underivable and that request was refused as two jobs. The
  API serves this to clients as `params.output_formats.derivable_values` beside
  the widened `enum_values`
  (`model3d_api::fal_3d_models_are_served_with_their_deliverable_formats_and_vendor_reference`).
- A promised container can still go missing when the vendor's own file is one
  the converter cannot read — a glb requiring an extension the reader doesn't
  implement, say; Draco and meshopt are read since mesh-gaps item 2 — because
  nothing is then derivable from it. `mock/partial-3d` is exactly that case, and the
  completion guard fails it at every observer. A vendor's own fbx or usdz still
  matters, as the higher-fidelity export `prefers_vendor_native` asks for: a cell
  claiming one must be proven by a live call before it is ticked.

### Multiview-to-3D (3D doc §3E)

A 3D generate model's mode comes from its references: `view-<name>` roles
(any `ImageView`) mean multiview. Before anything is reserved the validator
refuses an `init` image beside views (`ref_role_conflict`), views without
`view-front` (`ref_role_required`), and — for a vendor that reads its views by
position, whose row declares `ref_inputs.view_order` — a view sent without
every view before it (`ref_role_required`, naming the missing view). The fal
adapter then places each view where its endpoint takes it.

| litegen | `tripo3d/h3.1/multiview-to-3d` (`fal/tripo-h3.1-multiview`) | `fal-ai/hunyuan-3d/v3.1/pro/image-to-3d` (`fal/hunyuan3d-v3.1-pro`) | proof | status |
|---|---|---|---|---|
| views | `image_urls`, 2–4 in the order `[front, left, back, right]` (`view_order`); front and left required | `input_image_url` (front), `back_`, `left_`, `right_`, `top_`, `bottom_`, `left_front_` (front-left), `right_front_image_url` (front-right) | adapter `tripo_multiview_receives_its_views_as_one_list_in_its_own_order`, `hunyuan_3_1_takes_each_view_in_its_own_field`; HTTP `views_reach_tripo_on_fal_in_tripos_order_whatever_order_they_were_sent_in`; validator `multiview_to_3d_needs_a_front_view`, `an_init_image_and_views_together_are_refused`, `views_a_vendor_takes_as_one_ordered_list_cannot_skip_one`; HTTP `views_a_multiview_model_cannot_take_are_refused_before_billing`; loader `a_view_order_names_only_views_the_model_takes_once_each`; tie `each_catalog_row_declares_exactly_what_its_endpoint_takes` | 🟡 wiremock |
| "left" | **(unverified)**: Tripo does not say whose left | the subject's left: Tencent's own multiview example (Hunyuan3D-2, `assets/example_mv_images/1`) shows in `left.png` the arm its front view puts on the subject's left | — | 🟡 docs / ⬜ live |
| `init` | — (multiview only; a lone image is refused) | `input_image_url` | `tripo_multiview_refuses_a_lone_image_before_submitting`, `hunyuan_3_1_takes_an_init_image_as_its_front_and_sends_no_add_on_unasked` | 🟡 wiremock |
| `texture` | `texture` (default true) | `generate_type`: `Normal` / `Geometry` | adapter tests above | 🟡 wiremock |
| `pbr` | `pbr` (default true) | `enable_pbr` (+$0.15) | adapter tests above | 🟡 wiremock |
| `target_polycount` | `face_limit`, 1000–2000000 | `face_count`, 40000–1500000 (+$0.15; sent only when asked) | adapter tests above; tie test (range) | 🟡 wiremock |
| `seed` | `model_seed` | — (no seed field) | `tripo_multiview_receives_its_views_as_one_list_in_its_own_order` | 🟡 wiremock |
| price | $0.30 textured (default); $0.20 untextured, applied by `variable_pricing` | $0.375; +$0.15 each for views, PBR and a face count, applied by `variable_pricing` | [Prices that match the bill](#prices-that-match-the-bill-3d-doc-3g-l14): quote = reservation = charge; conformance `every_base_price_is_what_the_rules_charge_for_the_default_request` | 🟡 fal quotes |

**`fal/hyper3d-rodin`** takes views too. Its `condition_mode` `concat` (the
default, left an `extra`) takes "multiple multi-view images of the same object
… in any order, regardless of the order of view", so every `ImageView` is a
role, at most five references in all (its `max_total`), sent as one
`input_image_urls` list front first and the rest by yaw. No view order is
declared, since the vendor reads none. Price as for an image request ($0.40;
HighPack ×3). Proof: adapter
`rodin_takes_views_as_one_unlabelled_list_front_first`; tie
`each_catalog_row_declares_exactly_what_its_endpoint_takes`. Status 🟡 wiremock.

Not verified live: no fal key is available here, so no vendor's "left" has
been proven with an asymmetric fixture yet (Rodin's views are unlabelled, so
its "left" cannot be wrong).

### Not yet implemented: first-party vendors

Design notes for the vendors the design spec names, transcribed from its §9
vendor tables. **None of these is implemented**, and no cell here has been
exercised against the vendor. Cells tagged `(unconfirmed)` do not appear in §9
at all — guesses to verify against vendor docs, not spec-sourced field names.

| litegen param | Meshy | Tripo3D | Stability | Rodin (direct) | Status |
|---|---|---|---|---|---|
| `prompt` | `prompt` | `prompt` | — (image only) | — | ⬜ |
| `output_formats` | `target_formats` (glb\|obj\|fbx\|stl\|usdz\|3mf; omitted ⇒ all but 3mf) | separate billed convert task; `quad` forces FBX | fixed GLB, no param | `geometry_file_format` (scalar) | ⬜ |
| `symmetry` ⚠️ | `symmetry_mode` — **deprecated by Meshy** | — | — | — | ⚠️ we are the only consumer of a param its one vendor deprecated |
| `texture` | `should_texture` | `texture` (unconfirmed) | — | `material` | ⬜ |
| `pbr` | (texture_* maps) | `pbr` | — | `material=PBR` | ⬜ |
| `target_polycount` | `target_polycount` | `face_limit` | `vertex_count` | `quality` | ⬜ |
| `topology` | `topology` | `quad` (bool) | `remesh` | `mesh_mode` | ⬜ |
| `rig` | (separate endpoint — unconfirmed) | `rig` (unconfirmed) | — | — | ⬜ |
| `seed` | — | `model_seed` | `seed` | — | ⬜ |
| ref role `init` | `image_url` (b64 ok) | `file_token`\|url | multipart `image` | multipart `images` | ⬜ |
| ref roles `view-*` | multi-image-to-3d | multiview-to-model (on fal: `fal/tripo-h3.1-multiview`, above) | — | `condition_mode` (on fal: `fal/hyper3d-rodin`, above) | ⬜ |

### Contract coverage that is not vendor mapping

None of this belongs in the vendor tables, because none of it proves a vendor
field name — but it is what makes the family behave the same on every model:

- `litegen-core/tests/model3d_validation.rs` — the validator against synthetic
  schemas (the mechanics of every rule) AND against the shipped catalog: each
  canonical 3D param refused in strict and dropped-and-cleared in lax on a
  model that does not declare it, and honoured on one that does. This closes
  the Task 8/9 follow-up the previous revision of this list left open.
- `litegen-core/tests/model3d_conformance.rs` — the catalog-wide contract on the
  CURRENT spelling (`output_formats`): glb in every declared set, every
  container in the `Model3dFormat` vocabulary, defaults satisfiable within
  `max_items`, the served set a superset of the native one, a `docs_url` on
  every vendor row, no-prompt models never requiring one, image-only models
  requiring their image.
- `litegen-core/tests/model3d_chain.rs` — the 3D doc §3J chain end to end:
  a base64 still → mock/mesh-3d → mock/rig-3d by generation id →
  mock/animate-3d with an in-place `walk` and `idle`, litegen restarted over
  the same database file and asset directory between every step, and every
  step re-sent with its `Idempotency-Key` answering the same id and billing
  nothing. The final GLB is read by litegen and by `@gltf-transform/core`
  (`scripts/mesh-verify/read-gltf.mjs`; skipped, loudly, until `npm ci` runs
  there): exactly `walk` and `idle`, 1 s each, 7 joints, nothing required.
- `litegen-core/tests/animate_api.rs` — animation over HTTP against
  `mock/animate-3d`: clip order and names, in place by the vendor or litegen,
  `fps`, prompt length, the loop hint, the inherited front, and an unrigged
  source costing nothing.
- `litegen-core/tests/rig_api.rs` — rigging over HTTP against `mock/rig-3d`:
  the exact §3I skeleton and humanoid map, `joint_naming: vrm`, `height_m`,
  and a source the preflight refuses costing nothing.
- `litegen-core/tests/delivery_api.rs` — normalised delivery over HTTP: a
  turned vendor mesh delivered facing +Z with its `original`, every asset's
  hash matching the served bytes, an unproven model reporting
  `front: "unverified"`, the catalog's `native_orientation`, and an unreadable
  mesh failing even when glb alone was asked for.
- `litegen-core/tests/model3d_api.rs` — the HTTP lifecycle end to end against
  the mock provider, including what `GET /v1/models/{id}` serves, and that a
  stored mesh still downloads from a restarted process
  (`a_mesh_still_downloads_after_a_restart`).
- `litegen-core/tests/job_rows.rs` (L2) — a video or 3D submit answers only
  after its generation row is written, so its id answers on the very next
  request; a row that cannot be written fails the submit with 500
  `generation_record_failed` (naming the vendor's job, and cancelling a 3D
  one at the vendor); and the row's `metadata.request` records the request —
  prompt, params, `extra` and each reference as SHA-256 + size or URL, never
  its bytes.
- `litegen-core/tests/assets_api.rs` (L3) — litegen keeps every result: a
  finished video is re-hosted by whichever observer sees it finish (from the
  vendor's inline bytes, or an SSRF-checked download of its URL) and reads the
  same however often it is read; an image result gets a `completed` row and
  its inline images are stored; `GET /v1/generations/{id}/assets` lists every
  kept file with its size and SHA-256, and `…/assets/{index}` streams it with
  a litegen key alone, 404 to another org. The poller's half:
  `poll_once_keeps_a_finished_video_on_litegen_storage`.
- `proxy::storage::model3d_storage_tests` — the local backend keeps assets on
  disk (`a_store_over_the_same_dir_serves_what_an_earlier_one_stored`), refuses
  keys that would leave its directory, sweeps only what is past retention, and
  never retains for less than 7 days.
- `litegen-core/tests/multitenant_api.rs` — a job the client's poll completes
  lands in the app's own bucket, and a DB error on a poll never answers with
  another org's job.
- `providers/model3d/mock.rs` and `providers/model3d/glb.rs` — the mock's
  progress ramp, real GLB bytes, failure model and outward winding.
- `tests/live_model3d.rs` — one `#[ignore]`d, self-skipping billed run against
  `fal/trellis` (`FAL_KEY`), asserting fal still answers in the shapes the
  wiremock suite mocks.

## Final review fix pass (Task 44, 2026-10-31)

The whole-branch review's Critical and Important findings, each fixed with a
test that failed first. Rows above that these change say so; the rest are
contract fixes that touch no vendor field.

| finding | what changed | test (RED → GREEN) |
|---|---|---|
| uncapped downloads (source_model URL, source_video URL, edit init/mask URL, re-hosted video) | one streamed, capped reader (`util::ssrf::download_capped`) behind the public-address check and the no-redirect client; a URL `source_video` is capped at 256 MiB | `a_body_past_the_cap_is_refused_while_it_streams`, `a_download_reports_its_status_or_returns_the_body_and_its_type` |
| `Idempotency-Key` stranded by a hang-up | the keyed request runs and is recorded in a task of its own | `a_client_that_hangs_up_mid_call_gets_the_recorded_outcome_on_retry` |
| a free preflight, or a request no deployment was asked, spent the key | `PreflightFailed`, and `AllDeploymentsFailed`, never count as a vendor call | `a_failed_preflight_or_an_unattempted_request_never_reached_a_billed_call` |
| `retryable` wrong without an HTTP status | the adapter's verdict when there is no status; never once the vendor accepted the job (504 included) | `a_moderated_job_says_not_to_retry` |
| timed-out billed calls re-sent (10 adapters) | `vendor_call::send` with `Call::Billed`: only a call that never connected, or that the vendor turned away, is re-sent; a `Call::Free` always may be | `a_lost_answer_ends_a_billed_call_and_never_a_free_one`, `no_adapter_sends_a_call_by_itself` |
| Ideogram re-generated on a failed download | `fetch_result` (public, capped, never re-sent), status before body | `a_result_that_will_not_download_is_never_generated_again`, `a_gateway_page_or_a_rate_limit_may_be_sent_again` |
| Vidu / BytePlus / MiniMax parsed before the status (W14), MiniMax 1002, V2 failed progress (W15) | `vendor_call::Answer`; "`1002`, Rate limit triggered" may be sent again; a terminal poll reports 100 | `a_gateway_page_or_a_rate_limit_may_be_sent_again` (×5), `a_turned_away_v1_submit_may_be_sent_again`, `h3_poll_maps_the_v2_task_statuses` |
| fractional durations billed then truncated (C5) | an `int` duration is rounded once, in the request, for price and vendor alike; Vidu rows are `int` | `a_whole_second_duration_is_rounded_for_the_price_and_the_vendor_alike`, `every_vidu_row_takes_whole_seconds` |
| Kling face reference replaced | the caller's `extra.image_reference` is sent; `subject` only as a subject reference's default | `a_face_reference_the_caller_names_is_sent_as_one` |
| reservation and limits without the markup | the handlers reserve the marked-up price the router charges | `a_reservation_holds_the_marked_up_price_it_will_charge` |
| OpenAI quoted and charged at 1024² medium | `variable_pricing` by quality and `multiply_per_megapixel_above: 1.048576` | `a_megapixel_multiplier_scales_an_image_larger_than_its_anchor`, `an_openai_image_is_quoted_by_its_quality_and_its_size` |
| PixVerse Multi-Transition open-ended | unlisted lengths bill the next listed tier up; `max_time_s: 30` on the keyframe role | `a_multi_transition_clip_of_an_unlisted_length_bills_the_next_tier_up` |
| limits refund below zero | `spend_usd = MAX/GREATEST(spend_usd + ?, 0)` | `sqlite_management_store` (and the Postgres twin) |
| unrecorded jobs billed and left running | settled to 0, logged failed; a video job is forgotten and cancelled at the vendor | `an_unrecorded_video_job_is_logged_failed_and_let_go`, `an_unrecorded_3d_job_is_logged_failed` |
| cross-tenant video read on a DB error | the row is read once; an error is a 500 | `a_video_is_not_readable_across_tenants_when_its_row_cannot_be_read` |
| image cache key | every serialised image option, plus a mask litegen drew or grew | `every_field_that_changes_the_image_changes_its_cache_key` |
| `catalog_version` differed per process | fingerprint over a key-sorted form | `the_catalog_version_is_a_function_of_the_catalog_alone` |
| `code: 500` | `"internal_error"` | `an_internal_error_names_its_code_as_a_string` |
| `supports_animation` missing; rule-5 flags | `supports_animation`, `supports_skeleton`, `supports_joint_naming`, `supports_mask_grow` | `the_listing_says_which_models_animate_and_what_a_rig_takes`, `the_listing_says_how_each_model_edits_part_of_an_image` |
| `fal/meshy-rig` refused `skeleton: humanoid` | `skeleton: [humanoid]` | `fal_meshy_rig_takes_a_textured_glb_within_meshys_limits` |
| a stage started inside a GET could be stranded; poll contexts untested | claim, billed start and record run as one task | `a_stage_a_hung_up_poll_was_starting_is_recorded_all_the_same`, `a_context_a_poll_hands_back_reaches_the_row` |
| Tripo retarget asked for Tripo's fbx | always glb; the fbx is derived | `a_retarget_is_asked_for_tripos_glb_even_when_an_fbx_is_promised` |
| delivery notes only in the log; WebP named KTX2; fps resample untested | `SceneManifest.notes`: a texture left out (named by its format), a naming the rig could not take, what a derived container lost | `what_delivery_could_not_do_is_named_on_the_asset`, `clips_a_vendor_keyed_at_another_rate_are_delivered_at_the_requested_fps` |
| published references | only sniffed images, typed by their bytes, at a public `https` origin (CGNAT refused); `nosniff` and `sandbox` on the refs and asset routes | `only_an_image_is_published_and_it_is_typed_by_its_bytes`, `a_reference_is_published_only_at_a_public_https_origin`, `a_url_only_vendor_fetches_the_upload_from_an_unguessable_litegen_url` |
| asset route served any key; sweeper swept the whole directory | litegen's own result prefixes only (never `litegen/refs`); the sweep walks only `litegen/` | `only_litegens_own_result_files_are_served_from_the_asset_route`, `the_sweeper_leaves_whatever_is_not_litegens_alone` |
| the image could not write its asset directory | `/app/data` created and owned by 1000:1000, a volume, `LITEGEN__IMAGE_STORAGE__LOCAL_DIR`; startup refuses an unwritable directory | `an_asset_directory_litegen_cannot_write_is_named_at_startup`; a trixie-slim probe image as 1000:1000 (before: `Permission denied`; after: written) |
| `source_not_chainable` half built; `video_edit` had no mock | own-generations-only rows refuse a URL or upload before fetching, and compare the vendor account recorded on video rows; `mock/edit-video` | `a_model_that_edits_only_its_own_generations_refuses_any_other_source`, `a_whole_clip_edit_regenerates_every_frame_of_its_source` |
| slow mock timed out only under 30 s | answers after a day | `the_slow_mock_outlasts_any_vendor_timeout` |
| Playground: URL source format, segmentation by URL, history quota, placement | the shown format is sent; segmentation is upload-only; history drops inline images and masks and never fails a run; `ground` / `center` / `height_m` on every 3D model, as `litegen_params` serves them | vitest `sends a URL source with the format its select shows…`, `builds a segmentation request…`, `what a history entry keeps`, `a history write that cannot be stored`, `takes each field and its bounds from litegen_params` |

## Vendor feature audit (2026-11-03)

Every carried row's declared features against its vendor's current schema, in
both directions, and each adapter's mapping of every unified feature. Ledger:
`.superpowers/sdd/2026-11-03-vendor-audit/progress.md` (git-ignored). Each cell
below has a test that failed before the fix unless marked *guard*.

| param × provider | what changed | proof | status |
|---|---|---|---|
| `aspect_ratio` × Recraft (8 generation rows) | declared (the Appendix's 14 ratios), sent as `size: "w:h"`; an exact size wins | `an_aspect_ratio_goes_as_size_and_an_exact_size_wins`, `every_recraft_generation_model_takes_the_appendix_aspect_ratios` | 🟡 wiremock |
| `size` × Seedream 4.0 / 4.5 / 5.0 lite | min/max pixels and `max_aspect: 16` (the vendor's pixel rule) | `bytedance_seedream_sizes_carry_the_vendors_pixel_range_and_ratio` | ✅ |
| `output_format` × Seedream 5.0 lite | png, jpeg; label from the bytes | `the_output_format_goes_as_its_own_field_and_labels_the_image` | 🟡 wiremock |
| `seed` × Seedream | never sent (no model we carry has one) | `a_seed_never_reaches_seedream` | 🟡 wiremock |
| `duration_seconds` × Seedance (3), PixVerse v6/c1 | `kind: int` (C5) | the five duration facts in `catalog_conformance` | ✅ |
| `duration_seconds` × Leonardo Veo 3.1 / Fast | `values: [4, 6, 8]` | `leonardo_veo3_1_*_contract` | ✅ |
| `duration_seconds` × vidu2.0 | `values: [4, 8]`; unpriced pairs refused, never snapped | `vidu2_makes_only_the_lengths_and_sizes_vidu_prices` | 🟡 wiremock |
| `duration_seconds` × PixVerse v3.5, v4.5, v5.5, v5.6 | 8 s (v3.5, v4.5) and 10 s (v5.5, v5.6) at 1080p refused | `v3_5_makes_no_8_s_clip_at_1080p`, `a_length_a_model_does_not_make_at_1080p_is_refused` | 🟡 wiremock |
| `resolution` × every Kling video row | declared; on Kling's current API sent as `settings.resolution` | `resolution_and_multi_shot_go_in_settings` | 🟡 wiremock |
| Kling video × the current API (3 rows) | `POST /text-to-video/<model>` / `/image-to-video/<model>` (`prompt` or `contents`, `settings`), `GET /tasks`, API key; no `negative_prompt` | `text_to_video_goes_to_the_models_path_with_the_api_key_and_polls_tasks`, `image_to_video_sends_contents_with_the_first_frame_first`, `every_documented_status_maps`, `a_legacy_handle_still_polls_on_the_legacy_path` | 🟡 wiremock |
| refs × Gemini 2.5 Flash Image | 3 input images | `gemini_2_5_flash_image_takes_three_input_images` | ✅ |
| `seed` × Gemini image rows | not declared (Ruling) | `gemini_image_rows_declare_no_seed` (*guard*) | ✅ |
| `google/gemini-nano-banana-3-upscale` (2026-12-23) × the image, `resolution` | the image alone in `contents`, no text and no `aspectRatio` (Google refuses both); `imageConfig.task: UPSCALE`, `imageSize` 2K, sent when none is asked | `an_upscale_sends_the_image_alone_with_its_task_and_tier`, `gemini_nano_banana_3_upscale_takes_one_image_and_no_prompt` | 🟡 wiremock |
| refs × FLUX.2 pro / max / flex / klein 9B and 4B | 8 / 8 / 8 / 4, each to its own `input_image_N`; each billed as 1 MP (2026-12-23) | `every_reference_goes_to_its_own_input_image`, `bfl_flux_2_rows_bill_each_reference_at_one_megapixel` | 🟡 wiremock |
| `steps`, `guidance_scale` × BFL flux-dev | declared; `steps`, `guidance` | `flux_dev_sends_steps_and_guidance_as_its_own_fields` | 🟡 wiremock |
| `redux` role × BFL flux-dev, Ultra | `image_prompt` (+ Ultra's `image_prompt_strength` extra) | `an_ultra_image_prompt_goes_as_image_prompt` | 🟡 wiremock |
| `style` × Stability (8 more rows) | `style_preset` on every route that takes it, v1 SDXL included | `sdxl_sends_style_as_style_preset_on_every_v1_route` | 🟡 wiremock |
| `guidance_scale` × Stability sd3 rows | `cfg_scale`, sd3 route only | `guidance_goes_as_cfg_scale_and_only_to_the_sd3_route` | 🟡 wiremock |
| `size` × Ideogram 3.0 | the 69 ResolutionV3 sizes; an exact size drops the ratio | `a_3_0_size_goes_as_resolution_without_an_aspect_ratio` | 🟡 wiremock |
| `reference` role × Ideogram 4.5 Precise Edit | ≤ 4, 3 beside a mask | `a_masked_precise_edit_takes_at_most_three_references` | 🟡 wiremock |
| `size`, `seed` × MiniMax image-01 | width/height 512–2048 ×8 (no ratio beside); seed | `a_size_goes_as_width_and_height_and_a_seed_goes_too` | 🟡 wiremock |
| `seed` × Vidu (6 rows) | 1–2147483647 (0 is Vidu's random) | `a_seed_goes_as_vidus_seed` | 🟡 wiremock |
| `audio` × Vidu viduq1, viduq2-pro | only where the endpoint has the switch; viduq1's reference2video `images` form has none (2026-11-09), so `audio: true` there is refused | `audio_goes_only_where_the_endpoint_has_a_switch`, `viduq1_reference_images_send_no_audio_switch` | 🟡 wiremock |
| `seed` × Hunyuan image | sent with `Revise: 0`; refused beside a reference or Revise 1 | `a_seed_turns_prompt_expansion_off_so_it_takes_effect` | 🟡 wiremock |
| `size` × Hunyuan image with a reference | the four sizes Tencent allows | `a_reference_image_takes_only_the_four_sizes_tencent_lists` | 🟡 wiremock |
| `reference` role × OpenAI GPT image (3 rows) | ≤ 15 beside `init`, sent as `image[]`, edited image first | `several_images_go_as_an_image_array_with_the_edited_one_first` | 🟡 wiremock |
| `guidance_scale`, `steps` × Leonardo Diffusion XL | `guidance_scale`, `num_inference_steps` | `guidance_and_steps_go_as_leonardos_own_fields` | 🟡 wiremock |
| `seed`, `negative_prompt` × Leonardo Motion 2.0 | `seed`, `negativePrompt` | `motion2_sends_its_seed_and_negative_prompt` | 🟡 wiremock |
| `strength` × Replicate flux-dev, SDXL | declared (the adapter already sent `prompt_strength`) | `replicate_img2img_rows_take_a_strength` | ✅ |
| `docs_url` × every row | whitespace refused by the loader (4 rows had swallowed a description line) | `rejects_a_docs_url_that_swallowed_the_next_line` | ✅ |


## New models (2026-11-03)

Models added on 2026-11-03 from the vendors' current API pages, each with its
facts in `catalog_conformance` (test first) and its wire shape in the adapter's
wiremock tests. Ledger: `.superpowers/sdd/2026-11-03-kling-new-api-and-new-models/progress.md`
(git-ignored). None was run live.

| model × param | wire | proof | status |
|---|---|---|---|
| `kling/video-kling-v3-turbo`, `-v4` × route | `POST /text-to-video/kling-3.0-turbo` / `kling-4.0` (and `/image-to-video/…`), `settings`, `contents` | `the_new_models_go_to_their_own_paths`, `every_kling_video_row_has_a_path_model` | 🟡 wiremock |
| Kling 3.0 Turbo / 4.0 / 4.0 Flash / 4.5 Preview × `duration_seconds`, `resolution`, `aspect_ratio`, frames | int 3–15 s / 3–30 s / 3–20 s / 3–45 s; 720p, 1080p / + 4k / 720p / 480p, 1080p; 4.x adds 21:9, 4:3 and 3:4, and 4.0 and 4.5 a last frame | `kling_3_0_turbo_and_4_x_are_carried_with_their_documented_contract` | ✅ |
| `bytedance/dola-seedream-5-0-pro-260628`, `-flash-260915` × `size`, `output_format`, refs | 921,600–4,624,220 px up to 16:1; png, jpeg; ≤ 10 references; BytePlus / Volcengine ids | `bytedance_seedream_5_0_pro_and_flash_are_carried_with_their_documented_contract`, `ark_model_id_sends_each_hosts_documented_id` | ✅ |
| `minimax/MiniMax-H3-Highspeed`, `-Lite` × route, `resolution`, `duration_seconds`, refs | the V2 API; 480P, 768P; int 4–15 s; first, last and ≤ 9 references | `the_new_h3_variants_go_to_the_v2_api`, `minimax_h3_highspeed_and_lite_are_carried_with_their_documented_contract` | 🟡 wiremock |
| `pixverse/v6-max` × model, `duration_seconds`, `resolution`, audio | `model: "v6-max"` on text/ and img/; int 1–15 s; 360p–1080p; `generate_audio_switch` | `v6_max_goes_to_text_and_img_by_its_own_id`, `pixverse_v6_max_is_carried_with_its_documented_contract` | 🟡 wiremock |
| `recraft/recraftv4_1_flash_v2` (V4.1 Flash's successor) × `size`, `seed`, `palette` | the V4.1 1K table; `random_seed`; `controls.colors` | `recraft_v4_1_flash_is_carried_with_its_documented_contract` | ✅ |
| `bfl/flux-3-image`, `-klein` × refs | one `images` list, in order, never `input_image_N`; `extra` cannot replace it | `flux_3_rows_send_every_reference_in_one_images_list` | 🟡 wiremock |
| `bfl/flux-3-image` × `output_format`, `seed`, `steps` | not declared, never sent (`additionalProperties: false`); `size` is declared (see below) | `output_format_goes_only_to_endpoints_that_take_it`, `bfl_flux_3_image_and_klein_are_carried_with_their_documented_contract` | 🟡 wiremock |
| `bfl/flux-3-image-klein` × `output_format`, `seed`, `steps`, `size` | png, jpeg; 0–4294967295; 1–16; width/height 64–6256 up to 16,822,272 px and 8:1 | the two tests above | 🟡 wiremock |
| FLUX 3 × `resolution` price | 0.75K / 1K / 1.5K / 2K / 4K (768sq … 4k) each at its tier | `varying_rows_price_the_variant_asked_for` | ✅ |
| BFL polls × a 503 | a 503 whose body names a status is the job's answer (FLUX 3: "A failed task can come back as HTTP `503` with a normal JSON body") | `a_failure_answered_with_a_503_ends_the_job` | 🟡 wiremock |
| image `resolution` (new canonical param) × Google, Kling image, BFL FLUX 3, Replicate FLUX 3 | one scale (`0.5K` … `4K`, `match_input`), default `1K`; Google `imageConfig.imageSize` (`0.5K` → `512`), Kling `resolution` (`1k`, `2k`), BFL / Replicate `resolution` (`0.75K` → `768sq`); the old extras (`imageSize`, `resolution`) are refused with "send it as `resolution`" | `an_image_resolution_is_one_of_the_models_tiers`, `every_declared_resolution_is_one_of_{googles_image_sizes,klings,bfls}`, `the_tier_goes_as_{klings,bfls}_resolution_and_extra_cannot_replace_it`, `flux_3_image_sends_its_references_as_images_and_its_tier_as_resolution`, `image_tiers_are_one_resolution_param_on_one_scale` | 🟡 wiremock |
| `layout` × `fal/flux-3-image`, `-klein`, `-klein-base`, `fal/flux-3.1-image`, `-fast` | object and text boxes → fal's `bounding_boxes` `[{label, description, box: {x_min, y_min, x_max, y_max}}]` (fractions, at most 32, a description over 500 characters refused before the call), each `<label>` named in the prompt | `a_layout_on_fal_goes_as_flux_3_bounding_boxes`, `fal_flux_3_rows_are_carried_with_fals_contract` | 🟡 wiremock |
| `layout` × BFL FLUX 3 Image, Klein | object and text boxes → `{id, bbox [top, left, bottom, right] 0–1000, desc}` rows appended to the prompt, each `<id>` named in the caption | `a_layout_goes_as_flux_3_boxes_in_the_prompt` | 🟡 wiremock |
| `size` × BFL FLUX 3 Image | width/height 256–6256 up to 16.8 MP and 8:1; over 4 MP with references refused before any call | `a_flux_3_image_edit_larger_than_4_mp_is_refused_before_any_call` | 🟡 wiremock |
| price ranges (`when: { megapixels: { gt, lte } }`) × FLUX 3 (pixel tiers), FLUX.2 pro / max / klein / flex (output MP bands), Seedream 5.0 Pro (≤ 2.61 MP) | the rule matches a number inside its bounds | `a_rule_can_name_a_range_of_a_numeric_fact`, `varying_rows_price_the_variant_asked_for` | ✅ |
| reference counts × Seedream 5.0 Pro, MiniMax H3 / Highspeed / Lite / Max | images past the vendor's free ones add their price | `varying_rows_price_the_variant_asked_for` | ✅ |
| `bfl/flux-2-flex` × `steps`, `guidance_scale`, refs | `steps`, `guidance`; up to 8 `input_image_N` | `bfl_flux_2_flex_is_carried_with_its_documented_contract` | ✅ |
| `vidu/viduq4-preview` × route, `audio`, `aspect_ratio` | text2video, img2video (first frame), start-end2video or reference2video (1–15); `audio` on all four; aspect ratio on text2video and reference2video; a text or first/last-frame clip outside 4–15 s, or at 540p, refused before the call (2026-12-23) | `q4_preview_sends_its_audio_switch_on_both_endpoints`, `q4_preview_makes_text_and_first_last_clips_only_where_vidu_prices_them`, `vidu_q4_preview_is_carried_with_its_documented_contract` | 🟡 wiremock |
| `replicate/flux-3-image` × refs, `resolution` | official versionless route; `images` list; tier as `resolution` | `flux_3_image_sends_its_references_as_images_and_its_tier_as_resolution`, `replicate_flux_3_image_is_carried_with_its_documented_contract` | 🟡 wiremock |
| a setting beside the key (`needs_setting`) × `bedrock/luma.ray-v2:0` (`s3_output_uri`), `alibaba/happywan*` (`workspace_id`) | on a key without it: `is_available` false, 400 `provider_not_configured` at the quote and the generation, a route's deployment passed over; the adapter refuses it too, before any call | `a_model_that_needs_a_setting_is_served_only_on_a_key_that_has_it`, `a_route_counts_a_deployment_only_with_the_setting_its_own_row_needs`, `a_row_says_which_setting_its_adapter_asks_for` | ✅ |
| Kling credentials | an access/secret key pair without an API key is refused naming the fix | `a_stored_key_pair_is_refused_naming_the_api_key_kling_needs` (image, video) | 🟡 wiremock |
| `ideogram/ideogram-4-5` × `size`, `quality`, `background`, `seed`, refs, mask, `region` | v2 multipart: `size` (32 presets), `quality`, `background`, `seed`; `images` with the edited one first, then references, then `mask`; a region drawn as the mask; `very_low` without an image, a size beside a mask and four others beside a mask refused | `ideogram_4_5_generates_with_its_own_fields`, `ideogram_4_5_sends_the_edited_image_first`, `what_ideogram_4_5_cannot_make_is_refused_before_any_call`, `ideogram_4_5_is_carried_with_its_documented_contract` | 🟡 wiremock |
| Vidu Q3, Q3 Mix, Q3 Pro Fast, Q2, Q2 Turbo, Q1 Classic × modes, `duration_seconds`, `resolution`, `audio` | each model's own operation: reference2video (Q3, Q3 Mix), img2video (Q3 Pro Fast), text2video (Q2), img2video + start-end (Q2 Turbo, Q1 Classic); `audio` only where the operation has it | `vidu_models_skipped_as_optional_are_carried_with_their_documented_contracts`, `the_newly_carried_models_send_audio_only_where_their_endpoint_has_it` | 🟡 wiremock |
| `vidu/viduq2-pro`, `viduq2-turbo` × `audio` price | "consumes an additional 15 credits" | `varying_rows_price_the_variant_asked_for` | ✅ |

## TokenHub (2026-11-04)

Tencent TokenHub, Hunyuan's new home, is the `tokenhub` provider (one Bearer
key); the old Tencent Cloud API stays as `hunyuan` for its existing buyers, for
video only since Tencent closed the rest of it on 2026-09-30.
Facts in `catalog_conformance` (test first), wire shapes in
`providers/{image,video,model3d}/tokenhub.rs` wiremock tests. Ledgers:
`.superpowers/sdd/2026-11-04-tokenhub-bedrock-fal/progress.md` and
`.superpowers/sdd/2026-12-23-models-mcp/report-tokenhub-hunyuan.md`
(git-ignored). None was run live.

| model × param | wire | proof | status |
|---|---|---|---|
| `tokenhub/hy-image-v3.5-preview` × prompt, refs | one `role: user` message: a `text` part, then each image as an `image_url` part (data URI) | `hy_image_3_5_sends_its_prompt_as_one_user_message_with_the_pooled_key`, `references_go_as_image_url_parts_after_the_text` | 🟡 wiremock |
| Hy-Image 3.5 Preview × `resolution`, `aspect_ratio`, `size`, `seed` | `generate_max_pixels` 1048576 / 2359296 / 4194304; a ratio-shaped `size` beside it; an exact `size` alone (4K this way); `seed` | `the_tier_goes_as_generate_max_pixels_and_a_ratio_as_a_size_beside_it`, `every_declared_tier_and_ratio_maps_inside_the_vendors_bounds`, `a_size_with_a_tier_or_a_ratio_is_refused_before_any_call` | 🟡 wiremock |
| Hy-Image 3.5 and Preview × answer | `choices[0].delta.image.url` downloaded; a failure frame's `error` or a 422 is final | `a_failure_frame_or_a_refusal_names_the_vendors_reason` | 🟡 wiremock |
| `tokenhub/hy-image-v3.5` (2026-12-23) × prompt, refs, `resolution`, `aspect_ratio`, `size`, `background`, `seed`, `extra.generation_mode`, `extra.footnote` | `/wand/hunyuan-image/generation`: `task_type` text2image or image2image; text alone as a plain string, with images the message's parts; `generate_max_pixels` 2359296 (1K) / 4194304 (2K, the default), a ratio as the exact `size` of its tier, in 16s; `background: transparent` as `generation_mode: transparent_normal`; a mode its `task_type` doesn't take, or one beside a background, refused at the quote | `hy_image_3_5_names_its_task_and_its_tier`, `hy_image_3_5_makes_a_ratio_an_exact_size_at_its_tier`, `hy_image_3_5_asks_for_a_mode_its_task_takes`; HTTP `an_image_rule_the_catalog_cant_say_is_refused_at_the_quote_in_its_words`; conformance `tokenhubs_december_image_rows_are_carried_with_their_documented_contracts` | 🟡 wiremock |
| `tokenhub/kling-image-v4` (2026-12-23) × prompt, refs, `aspect_ratio`, `resolution` | `/wand/kling-image/image-generation`: `contents` (the prompt, then each `refer_image` with the id a prompt names it by, raw base64), `settings` (`result_type: single`, `n: 1`, 2k / 4k); polled at `/wand/kling-image/tasks/{id}`: `data[0].status`, `outputs[0].url`; a prompt over 4200 characters beside eight images or more refused | `kling_image_4_sends_contents_and_reads_its_outputs`, `kling_image_4_takes_a_shorter_prompt_with_eight_images_or_more`, the same conformance test | 🟡 wiremock |
| `tokenhub/kling-image-v4-long` (2026-12-23) × prompt, `init`, `style`, `subject`, `extra.length` | `/wand/kling-image/long-image-generation`: product photos (`init`, 1 to 3) make `skill: ecommerce` with `length`; anything else `skill: webpage` with `style_refer_image` and `subject_refer_image`; 1k | `kling_image_4_long_picks_its_page_from_the_images`, the same conformance test | 🟡 wiremock |
| `tokenhub/minimax-image-h3`, `-highspeed` (2026-12-23) × prompt, refs (≤ 3, what TokenHub prices), `resolution`, `aspect_ratio`, `size`, `output_format` | `/wand/minimax-image/generation`, or `/edits` with images: `area` (4K when none is asked) with an optional ratio, or a `size` alone; `images[].image_url` data URIs; `response_format: url` | `minimax_h3_image_sends_an_area_or_a_size`, the same conformance test | 🟡 wiremock |
| `tokenhub/hidream-image-o1-1.5`, `-edit` (2026-12-23) × prompt, `size`, `aspect_ratio`, 1 to 6 images (edit) | `/wand/hidream-image/images/generations` and `/images/edits`: one of seven sizes, or the ratio's; `images` data URIs; the edit model without an image refused | `hidream_sends_one_of_its_seven_sizes`, the same conformance test | 🟡 wiremock |
| `tokenhub/hy-video-v1.5` × prompt, `negative_prompt`, frame, `aspect_ratio`, `duration_seconds`, `resolution` | flat fields; `image` data URI; `aspect_ratio` only without an image; `duration` 5; `resolution` 720p | `text_to_video_sends_its_fields_with_the_pooled_key`, `image_to_video_sends_the_frame_as_a_data_uri_and_no_ratio` | 🟡 wiremock |
| Hy-Video × poll | `GET /wand/hunyuan-video/tasks/{task_id}`: queued, running, succeeded (`videos[0].url`), failed (`error`) | `every_documented_status_maps`, `every_video_and_3d_poll_fails_an_undocumented_state` | 🟡 wiremock |
| `tokenhub/wand-vega-video-1.0-lite` × prompt, frames, references | `content`: a `text` part, then `image_url` parts with `role` first_frame, last_frame or reference_image; frames and references not mixed | `wand_frames_and_references_go_as_roled_image_parts`, `wand_refuses_frames_with_references_and_a_last_frame_alone` | 🟡 wiremock |
| WAND-Vega × `resolution`, `aspect_ratio`, `duration_seconds` | `resolution` 768P (sent when none is asked) … 4K; `ratio`; int `duration` 4–15 | `wand_text_to_video_sends_a_content_list_and_its_settings`, `tokenhub_wand_vega_video_lite_is_carried_with_its_documented_contract` | 🟡 wiremock |
| WAND-Vega × poll | `GET /wand/vega-videos/tasks/{id}`: `content.video_url`, `error` | `wand_statuses_map` | 🟡 wiremock |
| every `tokenhub/*` video row × its roles, params and allowlisted extras (round 3) | every request the row lets through `validate_video` reaches TokenHub: each combination of its roles (one image each; a role that takes more, also at its most) at the defaults, with no prompt, with the longest prompt, with each value of each param and extra, and with each pair of param values, with every image and every string value on the wire, and two values of one field never sent as the same request. TokenHub's rules across two fields, which the catalog can't say, are refused by tokenhub.rs's `preflight`, which the quote and the generation run before anything is quoted or reserved (400 `request_unsupported` in its words; they used to be quoted, reserved, then refused at submit): Kling v2.5-turbo first + last frame below 1080p; v2.6 first + last above 720p, and native audio below 1080p or with a last frame; O1 a first frame alone at other than 5 or 10 s, or references beside a first and a last frame; MiniMax v2.3 and v2.3-fast 1080P at other than 6 s; PixVerse v5.6 10 s at 1080p, and v6.0 multi-shot with a last frame or references; Vidu q2-pro and q2-turbo first + last over 8 s or with sound; sound with references on q2-pro, q3-turbo, q4-preview; a reference prompt over 2000 characters on q2, q2-pro, q3-turbo, q4-preview. | conformance `every_request_a_tokenhub_video_row_takes_reaches_tokenhub` (the quote's `preflight` refuses exactly what the submit refuses, in the same words; `TOKENHUB_CROSS_FIELD_RULES`: a new refusal fails until listed, a listed one that stops happening fails too); HTTP `a_request_the_vendor_refuses_across_two_fields_is_refused_at_the_quote_in_its_words` | 🟡 wiremock |

TokenHub 3D (2026-12-23), `providers/model3d/tokenhub.rs`: `POST /api/3d/submit`
and `/api/3d/query`, a GLB from every job, the other containers litegen's own.

| model × param | wire | proof | status |
|---|---|---|---|
| `tokenhub/hy-3d-3.6`, `-flash` × prompt or one image | `prompt`, or `image_url` (a link) / `image_base64` (an upload, no `data:` prefix), never both; `generate_type`, `face_count` (500,000 when none is asked: TokenHub's own 2,000,000 is more than litegen reads back) and `tex_res` always sent | `text_to_3d_sends_the_settings_it_is_priced_at`, `one_image_goes_as_a_link_or_as_raw_base64`; conformance `tokenhub_3d_rows_are_carried_with_their_documented_contracts` | 🟡 wiremock |
| Hy3D 3.6 × views | `multi_view_images` [{`view_type`, `view_image_url`}], the front as `image_url` (3.6) or in the list (flash); links only, so an uploaded view is refused; no front refused | `views_go_by_link_named_for_the_side_they_show` | 🟡 wiremock |
| Hy3D 3.6 × `texture`, `pbr`, `texture_resolution`, `target_polycount` | `texture: false` → `generate_type: Geometry`, with any texture setting beside it refused before the billed call; `enable_pbr`; `tex_res` 2k / 4k / 8k (flash to 4k), 8k as png (`extra.tex_fmt`) refused | `a_white_model_takes_no_texture_settings`, `text_to_3d_sends_the_settings_it_is_priced_at`, `an_8k_texture_goes_as_jpeg_or_webp` | 🟡 wiremock |
| Hy3D 3.6 × `output_formats` | Tencent's own fbx or usdz beside the glb, one of them (`result_format`), under `format_source` auto; its obj comes as a zip, so litegen makes the obj | `one_container_of_tencents_own_is_asked_for_beside_the_glb` | 🟡 wiremock |
| Hy3D 3.6 × `extra` (`style`, `seam_less`, `tex_fmt`, `bake_lighting`, `ao_strength`; flash `face_strict_mode`) | as sent; `style` beside an image and `ao_strength` without a second view refused | `tencents_own_fields_pass_through_where_they_apply` | 🟡 wiremock |
| `tokenhub/hy-3d-polygen-image-3.0`, `-flash-image-3.0` × one image, `target_polycount`, `topology` | `image_url` (an upload is published at litegen's own URL first), `num_of_faces`, `polygon_type` triangle / quadrilateral; every job returns glb, fbx and obj, and quads are in the fbx and obj alone, so a quad obj is Tencent's | `polygen_sends_one_image_its_faces_and_its_topology`, `polygen_files_are_read_by_container_and_only_the_glb_is_vital` | 🟡 wiremock |
| TokenHub 3D × poll | `queued` / `in_progress` / `completed` / `failed`; `data[]` by `type`, or PolyGen's `glb_url` / `fbx_url` / `obj_url`; a job that keeps nothing hands out checked links; `result_credit_consumed` in the job's metadata | `every_task_status_is_mapped`, `a_finished_mesh_is_downloaded_with_the_fbx_asked_for_and_its_preview`, `a_job_that_keeps_nothing_checks_a_fresh_link_and_downloads_nothing`, `every_video_and_3d_poll_fails_an_undocumented_state` | 🟡 wiremock |
| TokenHub 3D × price | credits × ¥0.12: text, image or views, white and 8K each at its own | `varying_rows_price_the_variant_asked_for` | ✅ |

## Bedrock: Stability AI (2026-11-04)

| model × param | wire | proof | status |
|---|---|---|---|
| `bedrock/stability.*` × prompt, `negative_prompt`, `seed`, `output_format`, `aspect_ratio` | Stability's InvokeModel body, SigV4 for us-west-2; `aspect_ratio` on text-to-image only; no count | `sd3_5_large_sends_stabilitys_body_signed_for_us_west_2`, `bedrock_stability_rows_are_carried_with_their_documented_contract` | 🟡 wiremock |
| SD3.5 Large / Ultra × init image, `strength` | SD3.5 `mode: image-to-image` + `image` + `strength` (0.5 when none); Ultra `image` + `strength` when asked; Core refuses | `image_to_image_sends_the_image_and_strength_and_no_ratio` | 🟡 wiremock |
| Bedrock × answer | `images[0]`; a non-null `finish_reasons[0]` is a refusal | `a_filtered_answer_is_a_refusal_with_its_reason` | 🟡 wiremock |
| `tokenhub/kling-video-*` (v2.5-turbo, v2.6, v3, v3-turbo, v4, v4-flash) × prompt, frames, `duration_seconds`, `resolution`, `aspect_ratio`, `audio`, `multi_shot` | Kling's own `settings` / `contents` (shared with `video/kling.rs`), `model` in the body, frames as data URIs; TokenHub's rules (v2.5 frames 1080p; v2.6 frames 720p, audio 1080p) | `kling_text_to_video_sends_klings_shape_to_tokenhub`, `kling_image_to_video_sends_contents_with_data_uri_frames`, `tokenhubs_kling_rules_are_refused_before_any_call`, `tokenhub_kling_video_rows_are_carried_with_tokenhubs_contract` | 🟡 wiremock |
| `tokenhub/kling-video-v4`, `-v4-flash` × references; v4 × 4k, `extra.dynamic_range` (2026-12-23) | references (≤ 10, frames included) go to `/wand/kling/omni-video` as `refer_image` contents with the ids a prompt names them by, between the first frame and the last; `dynamic_range` in `settings`, hdr at 720p refused | `kling_4_sends_its_references_to_the_omni_endpoint_in_order`, `kling_4_makes_hdr_at_1080p_and_4k_only` | 🟡 wiremock |
| TokenHub Kling × poll | `GET /wand/kling/tasks/{id}`: Kling's `data[]` (`kling_task_result`), a non-zero `code` an error | `kling_polls_map_tokenhubs_answers`, `every_video_and_3d_poll_fails_an_undocumented_state` | 🟡 wiremock |
| `tokenhub/seedream-image-v5.0-*` (pro, flash), `-v5.5` × prompt, refs, `resolution`, `size`, `output_format`, `background` | Ark's body at `/wand/si-image/generation`: `size` a tier (1K / 1.5K / 2K) or WxH, never both; `images` data URIs; `response_format: b64_json` | `seedream_sends_arks_shape_with_a_tier_or_a_size`, `seedream_refuses_a_tier_with_a_size_and_keeps_its_owned_fields`, `seedream_5_5_speaks_the_same_shape`, `tokenhub_seedream_rows_are_carried_with_tokenhubs_contract` | 🟡 wiremock |
| `tokenhub/minimax-video-v2.3`, `-v2.3-fast` × prompt, frames, `duration_seconds`, `resolution` | flat fields at `/wand/minimax-video/generation`: `first_frame_image` / `last_frame_image` data URIs, int duration (1080P only at 6 s, refused otherwise); `base_resp.status_code` ≠ 0 is a refusal | `minimax_flat_sends_its_fields`, `tokenhub_minimax_rows_are_carried_with_tokenhubs_contract` | 🟡 wiremock |
| `tokenhub/minimax-video-h3`, `-h3-highspeed`, `-h3-lite`, `-h3-max` × prompt, frames, references (≤ 9), `resolution`, `duration_seconds`, `aspect_ratio` | `content` at `/wand/minimax-video-v2/generation`: text, then image_url parts with role first_frame / last_frame / reference_image (not mixed); `ratio` on text-to-video (16:9 default), and beside references on H3 Lite, which has no adaptive; H3-Max `extra.prompt_expansion_mode` | `minimax_content_sends_roled_parts`, `h3_lite_names_a_ratio_beside_its_references` | 🟡 wiremock |
| TokenHub MiniMax × poll | v2.3 flat: "Preparing / Queueing / Processing / Success / Fail", `content.url`; H3 one `task` object: status "queued … cancelled", `task.content.url`, `task.error` (both fixed 2026-12-23: a finished H3 job read as failed) | `minimax_flat_polls_map`, `minimax_h3_polls_read_one_task`, `every_video_and_3d_poll_fails_an_undocumented_state` | 🟡 wiremock |
| `tokenhub/pixverse-video-*` (v6.0, v6.0-max, c1, v5.6) × prompt, frames, references, `duration_seconds`, `resolution`, `aspect_ratio`, `seed`, `audio` | the endpoint from the images (text / `img_id` / `first_frame_img` + `last_frame_img` / `image_references[]`), `quality`, `generate_audio_switch`; `aspect_ratio` on text and references, the row's 16:9 when none is asked (TokenHub's own is 9:16 for text); v5.6 10 s at 1080p refused, and v6.0 multi-shot from anything but text or one image; `ErrCode` ≠ 0 a refusal | `pixverse_picks_its_endpoint_from_the_images`, `pixverse_refuses_what_it_cannot_make`, `pixverse_names_the_rows_ratio_when_none_is_asked`, `pixverse_cuts_shots_from_text_or_one_image_only`, `tokenhub_pixverse_rows_are_carried_with_tokenhubs_contract` | 🟡 wiremock |
| TokenHub PixVerse × poll | `Resp.status` 1 / 5 / 6 / 7 / 8, `Resp.url` | `pixverse_polls_map`, `every_video_and_3d_poll_fails_an_undocumented_state` | 🟡 wiremock |
| `tokenhub/kling-image-*` (v3, o1, v3-omni) × prompt, refs, `negative_prompt` (v3), `aspect_ratio`, `resolution` | submit at `/wand/kling-image/generation` (`n: 1`; v3 one raw-base64 `image`, omni `image_list` + `result_type: single`; tiers 1k / 2k / 4k), the task recorded, polled at `/wand/kling-image/tasks/{id}`, `task_result.images[0].url` downloaded; still running at the deadline → `Timeout` (late delivery) | `kling_image_submits_polls_and_downloads`, `kling_omni_images_go_as_a_list_and_a_failure_names_its_reason`, `every_async_tier_is_one_of_the_vendors`, `every_resumable_image_job_is_read_by_poll_job` | 🟡 wiremock |
| `tokenhub/vidu-image-q2` × prompt, refs, `aspect_ratio`, `resolution`, `seed` | `/wand/vidu-image/generation` (`images` data URIs, 1K → "1080p"), polled at `/wand/vidu-image/tasks/{id}` (`state`, `creations[0].url`) | `vidu_image_submits_polls_and_downloads`, `every_image_poll_fails_an_undocumented_state` | 🟡 wiremock |
| `tokenhub/vidu-video-*` (q4-preview, q3-pro, q3-turbo, q3, q2, q2-pro, q2-turbo) × prompt, frames, references, `duration_seconds`, `resolution`, `aspect_ratio`, `audio`, `seed` | the endpoint from the images (as `video/vidu.rs`): `images` data URIs (start frame first), the row's 720p when none, `aspect_ratio` on text and references; refused: no-image Q4, sound on references but q3, a reference prompt over 2000, Q2 first/last over 8 s or with sound | `vidu_picks_its_endpoint_from_the_images`, `vidu_refuses_what_its_endpoint_cannot_take`, `vidu_q2_start_end_limits_are_refused_before_any_call`, `tokenhub_vidu_q3_and_q4_rows_are_carried_with_tokenhubs_contract`, `tokenhub_vidu_q2_rows_are_carried_with_tokenhubs_contract` | 🟡 wiremock |
| TokenHub Vidu × price | per second (Q3/Q4), first second + rate (Q2) as `per_second_usd` + `add_usd`, the reference endpoint's own figures by `references.reference` | `varying_rows_price_the_variant_asked_for` (7 cases) | ✅ |
| TokenHub Vidu × poll | `state` created / queueing / processing / success / failed, `creations[0].url` | `vidu_polls_map`, `every_video_and_3d_poll_fails_an_undocumented_state` | 🟡 wiremock |
| `tokenhub/magi-video-v2` (2026-12-23) × prompt, references (≤ 10), `duration_seconds`, `aspect_ratio`, `resolution`, `audio`, `seed`, `extra.enhancePrompt` | `/wand/magi-video/generation`: `parts` (one text, then `reference_image` links; an upload is published at litegen's own URL first), `aspectRatio`, `generateAudio`; polled at `/wand/magi-video/tasks/{id}`: "queued / processing / succeeded / failed / canceled", `output.videoUrl` | `magi_sends_parts_with_its_own_field_names`, `magi_polls_map`, `tokenhub_magi_v2_is_carried_with_its_documented_contract` | 🟡 wiremock |
| `tokenhub/kling-video-v3-omni`, `-o1` × prompt, frames, references (≤ 7), `audio` (v3-omni), `duration_seconds` | `/wand/kling/omni-video` for text, frames and references (`contents` + `settings`); without a first frame the row's 16:9 when no ratio is asked; O1 with a first frame alone only 5 / 10 s, and no references beside a first and a last frame | `kling_omni_sends_contents_to_its_own_endpoint`, `kling_omni_without_a_first_frame_always_names_a_ratio`, `tokenhub_kling_omni_rows_are_carried_with_frames_and_references` | 🟡 wiremock |
| `ideogram/nano-banana-2`, `-pro` × prompt, images, `aspect_ratio`, `resolution`, `seed` | Ideogram v2 `/v2/image/generate/{model}` multipart: `resolution_tier` (1K when none), the edited image first, `num_images` 1, no `async` / `webhook_url` | `nano_banana_through_ideogram_sends_its_own_fields` (pending a cargo slot), `ideogram_resold_nano_banana_rows_are_carried` | 🟡 wiremock |
| `bfl/flux-3.1-image`, `replicate/flux-3.1-image` (2026-12-23) × prompt, images, mask, `region`, `layout`, `size`, `resolution`, `aspect_ratio`, `quality`, `output_format`, `grounding`, `safety_tolerance` | `images` (≤ 10, 9 beside a mask) and `mask` as data URIs (BFL) or URLs (Replicate); a mask alone adds `aspect_ratio: match_first_image`; `layout` as `bounding_boxes` `{id, bbox [y_min, x_min, y_max, x_max] 0–1, desc}` with each id named in the prompt (Replicate: a JSON string); the tier as `1k` / `2MP` / `2k` / `4k`, the row's 1K when no size or tier is asked; `quality` as `mode`, always sent | `flux_3_1_image_gets_exactly_its_own_fields`, `flux_3_1_image_sends_a_mask_beside_the_images_it_edits`, `a_layout_goes_as_flux_3_1s_bounding_boxes`, `flux_3_1_image_takes_nine_images_beside_a_mask` (BFL); `flux_3_1_image_gets_its_own_fields_in_replicates_spelling`, `flux_3_1_image_sends_its_mask_and_its_boxes` (Replicate); HTTP `bfl_receives_a_white_mask_as_sent_and_a_region_drawn_as_one`; conformance `flux_3_1_image_rows_are_carried_with_their_documented_contract` | 🟡 wiremock |
| `bfl/flux-3.1-video` (2026-12-23) × prompt, `first_frame`, references, `duration_seconds`, `resolution`, `aspect_ratio`, `extra.mode` | `POST /v1/flux-3.1-video`: `start_frame` or `references[]` `{type: image, base64}`, never both; integer `duration`; `resolution` and `mode` always sent (hd, quality); no audio switch | `flux_3_1_video_gets_exactly_its_own_fields`, `flux_3_1_video_starts_from_a_frame_or_draws_on_references`; conformance `bfl_flux_3_1_video_is_carried_with_its_documented_contract` | 🟡 wiremock |
| `bfl/flux-3-video` (2026-12-23) × prompt, `first_frame`, `last_frame`, keyframes, `duration_seconds`, `resolution`, `aspect_ratio`, `audio`, `extra.draft` | `POST /v1/flux-3-video`: `mode` t2v, or i2v with `keyframes`: one image, `[first, last]`, or `[seconds, image]` pairs in time order (a first frame at 0, a last one at the clip's length); two images on one 24 fps frame, or a draft above hd, refused at the quote; `audio` as `generate_audio` | `flux_3_video_picks_its_mode_and_keyframes_from_the_images`, `flux_3_video_refuses_two_images_on_one_frame`, `a_flux_3_draft_renders_at_hd_only`, `audio_is_generate_audio_and_extra_replaces_nothing`; conformance `bfl_flux_3_video_is_carried_with_its_documented_contract` | 🟡 wiremock |
| `bfl/flux-3-extend-video` (2026-12-23, `task: extend`) × prompt, `source_video`, `duration_seconds`, `resolution`, `aspect_ratio`, `audio`, `extra.draft` | the same endpoint with `mode: v2v` and `start_video`, the MP4 as a data URI (≤ 50 MB; another kind, a larger one or none is refused before the call); `duration` is the new footage, which comes back alone | `flux_3_continues_a_clip_sent_inline`, `a_clip_flux_3_cannot_continue_is_refused_before_it_is_sent`; conformance `bfl_flux_3_extend_video_is_carried_with_its_documented_contract` | 🟡 wiremock |
| `bfl/flux-3-edit-video` (2026-12-23, `task: video_edit`) × prompt, `source_video`, `extra.safety_tolerance` | `POST /v1/flux-tools/video-edit-v1`: `video` (the MP4 as a data URI, ≤ 50 MB) and `prompt`; BFL refuses any other field, and the clip comes back as long as it went | `flux_video_edit_is_sent_the_clip_and_the_prompt_alone` | 🟡 wiremock |
| BFL video × poll | the `polling_url` of the submit, on BFL's hosts only, else `/v1/get_result?id=`; `Pending` / `Reasoning` / `Generating`, `Ready` with `result.sample`, the endings with their moderation reasons; a 503 naming a documented status is the job's answer | `a_job_is_polled_where_bfl_says_until_it_is_ready`, `a_job_that_ended_without_a_clip_says_why`, `an_outage_is_asked_again_and_a_refusal_is_not`, `the_key_is_polled_only_at_bfl` | 🟡 wiremock |
| `bfl/flux-pro-1.0-fill`, `replicate/flux-fill-pro` (2026-12-23) × prompt, image, mask, `region`, `steps`, `guidance_scale`, `seed`, `output_format` | `image` and `mask` in fields of their own, `guidance`; neither a mask nor a region is refused at the quote | `flux_1_fill_sends_the_image_and_its_mask_in_their_own_fields`, `flex_and_fill_take_steps_and_guidance`, `fill_without_a_mask_and_a_lenient_kontext_edit_are_refused_at_the_quote`; conformance `bfl_flux_1_fill_is_carried_with_its_documented_contract` | 🟡 wiremock |
| `replicate/flux-2-pro`, `-max`, `-flex`, `-dev`, `-klein-9b`, `-klein-4b`, `flux-kontext-pro`, `-max`, `flux-1.1-pro-ultra` (2026-12-23) × prompt, images, `resolution`, `aspect_ratio`, `seed`, `output_format`, `steps` and `guidance_scale` (flex) | official versionless `/v1/models/black-forest-labs/{name}/predictions`; images as `input_images` (FLUX.2), `images` ([klein]), `input_image` (Kontext) or `image_prompt` (ultra); the tier as `resolution` "1 MP" / "2 MP" / "4 MP" or `output_megapixels` "1" / "2" / "4"; a FLUX.2 edit with no ratio adds `match_input_image` | `each_bfl_route_is_sent_its_own_input_names`, `a_mapped_row_keeps_its_own_fields`; conformance `replicate_carries_bfls_other_models_with_their_own_contracts` | 🟡 wiremock |
| `replicate/flux-3-video` (2026-12-23) × prompt, `first_frame`, `last_frame`, even keyframes, `duration_seconds`, `resolution`, `aspect_ratio`, `audio`, `extra.draft` | `/v1/models/black-forest-labs/flux-3/predictions`: `images` in the clip's order, `duration` a string, `generate_audio`; a draft above 720p, `safety_tolerance` above 2 with an image, or a lone keyframe past 0 s refused at the quote | `flux_3_takes_its_images_by_position`, `what_flux_3_cannot_make_is_refused_at_the_quote`, `a_mapped_flux_3_keeps_its_own_fields`; conformance `replicate_flux_3_video_is_carried_with_its_documented_contract` | 🟡 wiremock |
| `fal/flux-3-image`, `-klein` × prompt, images, `resolution` (Image), `aspect_ratio` (Image), `size` (Klein), `seed` (Klein), `output_format` | text-to-image at `blackforestlabs/flux-3[/klein]/text-to-image`; with images the `/edit-image` twin and an `image_urls` list; Image's tier as "768sq", "1k", "1.5k", "2k" or "4k" (which "can take several minutes": Image runs on fal's queue, Klein in one call), Klein's size as `image_size` | `flux_3_on_fal_routes_by_images`, `flux_3_and_3_1_image_run_on_the_queue`, `fal_flux_3_rows_are_carried_with_fals_contract` | 🟡 wiremock |
| `fal/flux-3.1-image`, `-image-fast` × prompt, images, `resolution` (1K, 2K, 4K), `aspect_ratio`, `output_format`, `layout` | text-to-image at `blackforestlabs/flux-3.1[/fast]/text-to-image`; with images the `/edit-image` twin and an `image_urls` list (at most 10); the tier as "1k", "2k", "4k" | `flux_3_1_on_fal_routes_by_images`, `fal_flux_3_1_image_rows_are_carried_with_fals_contract` | 🟡 wiremock |
| `fal/flux-3-image-klein-base` × prompt, images, `size`, `seed`, `output_format` | Klein's body at `blackforestlabs/flux-3/klein/base/text-to-image/lora`, with images `…/klein/base/edit-image/lora` and `image_urls`; no `loras` sent; sizes up to 16,777,216 px, priced by tier | `flux_3_klein_base_on_fal_takes_its_lora_endpoints_with_no_lora`, `fal_flux_3_klein_base_is_carried_with_fals_contract` | 🟡 wiremock |
| `fal/flux-3-video`, `-video-draft`, `-max-video` × prompt, `first_frame`, `last_frame`, keyframes, `duration_seconds`, `resolution` (not drafts), `aspect_ratio`, `audio`, `seed` (Max) | no frame → `…/text-to-video`; a first frame → `…/image-to-video` (`image_url`); first + last → `…/first-last-frame-to-video` (`start_image_url`, `end_image_url`; Max: image-to-video's `end_image_url`); keyframes → `…/keyframes-to-video` (`frame_index` = round(time_s × 24)); duration an integer 5–20; on the standard row 1440p/2160p with frames or keyframes refused before the call; Max's tiers are fal's 720p, 1080p, 2K, 4K; drafts at the `/draft` twins with no `resolution`; `audio` as `generate_audio` | `flux_3_video_on_fal_picks_its_endpoint_from_the_frames`, `flux_3_video_on_fal_refuses_what_its_endpoints_do_not_take`, `flux_3_max_video_on_fal_sends_its_last_frame_to_image_to_video`, `flux_3_video_drafts_on_fal_take_the_draft_endpoints`, `fal_flux_3_video_rows_are_carried_with_fals_contract` | 🟡 wiremock |
| `fal/flux-3.1-video`, `-video-fast` × prompt, `first_frame`, references, `duration_seconds`, `resolution`, `aspect_ratio` | no image → `blackforestlabs/flux-3.1[/fast]/text-to-video`; a first frame → `…/image-to-video` (`image_url`); references → `…/reference-to-video` (`image_urls`, at most 8), never beside a frame (`not_with`); no seed or audio switch | `flux_3_1_video_on_fal_picks_its_endpoint_from_the_images`, `fal_flux_3_1_video_rows_are_carried_with_fals_contract` | 🟡 wiremock |
| `fal/ltx-2.5-pro`, `-fast` × prompt, frames, `duration_seconds`, `resolution`, `aspect_ratio`, `fps`, `audio` | `lightricks/ltx-2.5/text-to-video/{pro,fast}`, with a first frame `…/image-to-video/{pro,fast}` (`image_url`, and a last frame as `end_image_url`); integer `duration` and `fps`; Fast's clips over 10 s only at 720p or 1080p and 24 or 25 fps, else refused before the call | `ltx_2_5_on_fal_sends_its_frames_and_keeps_long_clips_small`, `fal_ltx_2_5_rows_are_carried_with_fals_contract` | 🟡 wiremock |
| fal's resold video models (2026-12-23; the nine rows below) × every request a row takes | the row's entry in `video/fal/models.rs` `MODELS`: an endpoint for each choice of images, its names for them, and what it takes less of than the row, refused at the quote in the adapter's words | conformance `fal_resold_video_rows_offer_what_fals_endpoints_take`, `fal_resold_video_rows_bill_what_fal_charges`, `every_request_a_fal_video_row_takes_fits_its_endpoints_schema` (each body against the endpoint's own input schema, as the drift snapshot holds it), `resold_models_on_fal_refuse_what_the_chosen_endpoint_does_not_take` | ✅ wiremock, not live |
| `fal/seedance-2.6`, `-2.6-flash`, `-2.5`, `-2.5-flash`, `-2.0`, `-2.0-fast`, `-2.0-mini` × prompt, frames, references, `duration_seconds`, `resolution`, `aspect_ratio`, `audio` | `bytedance/seedance-*/{text,image,reference}-to-video`: `duration` as text, `image_url` and `end_image_url`, `image_urls`, `generate_audio`; no ratio with a frame on 2.5 and 2.6 | `seedance_on_fal_picks_its_endpoint_from_the_images`, `fal_seedance_never_bills_under_fals_token_price` | 🟡 wiremock |
| `fal/kling-video-v4.5-preview`, `-v4`, `-v4-flash`, `-v3-standard`, `-v3-pro`, `-v3-4k`, `-v3-turbo-standard`, `-v3-turbo-pro`, `-o3-standard`, `-o3-pro`, `-o3-4k` × prompt, frames, references (4.0, O3), `duration_seconds`, `resolution` (4.x), `aspect_ratio`, `audio` (3.0, O3), `negative_prompt` (3.0), `extra.hdr` (4.0) | `kling/v4*/…`, `fal-ai/kling-video/{v3,o3}/…`: `duration` a number on 4.x and text on 3.0 and O3; `start_image_url` (O3 image-to-video and Turbo: `image_url`), `end_image_url`, `image_urls` beside frames; `generate_audio` always sent where it sets the price | `kling_4_on_fal_picks_its_endpoint_from_the_images`, `kling_3_and_o3_on_fal_always_send_the_audio_they_are_priced_at` | 🟡 wiremock |
| `fal/veo-3.1`, `-fast`, `-lite`, `fal/gemini-omni-flash-1.2`, `-1.1` × prompt, frames, references (not Lite, not 1.2), `duration_seconds`, `resolution`, `aspect_ratio`, `audio`, `seed` and `negative_prompt` (Veo) | `fal-ai/veo3.1[/fast\|/lite]/…`: `duration` as `8s`, a pair as `first_frame_url` and `last_frame_url`, `image_urls`, `generate_audio` always; `google/gemini-omni-flash/{v1.2,v1.1}/…`: a number, `image_url`, `end_image_url` | `google_on_fal_picks_its_endpoint_from_the_images` | 🟡 wiremock |
| `fal/happy-wan`, `-prime`, `fal/wan-3.0`, `-prime`, `fal/happy-horse-1.1`, `fal/wan-2.7-video` × prompt, frames, references, `duration_seconds`, `resolution`, `aspect_ratio`, `audio`, `seed`, `negative_prompt` (2.7), `extra.hdr` (Prime) | `alibaba/…`: `start_image_url`, `end_image_url`, `reference_image_urls`, `audio`; Happy Horse `image_url` and `image_urls`, Wan 2.7 `image_url`; HappyWan takes a last frame alone | `alibaba_on_fal_picks_its_endpoint_from_the_images` | 🟡 wiremock |
| `fal/minimax-h3`, `-h3-max`, `-h3-max-turbo`, `fal/hailuo-2.3-standard`, `-pro`, `-fast-standard`, `-fast-pro` × prompt, frames, references (H3), `duration_seconds`, `resolution` (H3), `aspect_ratio` (H3), `audio` (Max), `seed` (H3) | `minimax/h3*/…`: `image_url`, `end_image_url` (alone too), `reference_image_urls`, a fraction of a second on Max; Hailuo's `duration` as `6` or `10` in text on Standard, none on Pro | `minimax_on_fal_picks_its_endpoint_from_the_images` | 🟡 wiremock |
| `fal/pixverse-v7`, `-v6`, `-v6-max`, `-c1` × prompt, frames, references (V7, C1), `duration_seconds`, `resolution`, `aspect_ratio`, `audio`, `seed`, `negative_prompt` (V6) | `generate_audio_switch` (always on V6 and C1, whose price it sets), a pair to `…/transition` as `first_image_url` and `end_image_url`, `image_references` named `image1`, `image2`; prompts over 2,048 UTF-8 bytes refused on V6 and C1 | `pixverse_on_fal_picks_its_endpoint_from_the_images` | 🟡 wiremock |
| `fal/vidu-q4`, `-q3`, `-q3-turbo`, `-q3-mix`, `fal/grok-imagine-video-1.5`, `-1.5-lite`, `fal/grok-imagine-video`, `fal/muse-video-2`, `fal/luma-ray-3.2`, `fal/magi-2`, `fal/kandinsky-6-pro`, `fal/heygen-video`, `fal/mischief-2` × prompt, frames, references, `duration_seconds`, `resolution`, `aspect_ratio`, `audio`, `loop` (Luma) | `image_url`, `end_image_url`, `reference_image_urls`; Vidu's and Mischief's switch `audio`; Luma's `5s`; Kandinsky's 1080p as `upscale_factor: 2.25` | `the_other_resold_models_on_fal_pick_their_endpoint_from_the_images` | 🟡 wiremock |
| `fal/ltx-2.3-quality` × prompt, `first_frame`, `duration_seconds`, `resolution`, `aspect_ratio`, `audio`, `seed`, `negative_prompt` | `num_frames` (24 a second and one more), `frames_per_second: 24`, `resolution` as `{width, height}` in multiples of 32 | `ltx_2_3_quality_on_fal_is_asked_in_frames_and_pixels`, `fal_ltx_2_3_quality_never_bills_under_fals_megapixel_price` | 🟡 wiremock |
| `fal/veo-3.1-extend-video`, `-fast-extend-video`, `fal/gemini-omni-flash-1.2-extend-video`, `fal/minimax-h3-max-turbo-extend-video`, `fal/pixverse-v6-extend-video`, `fal/vidu-q2-extend-video` (`task: extend`), `fal/luma-ray-3.2-edit-video`, `fal/wan-2.7-edit-video` (`video_edit`) × prompt, `source_video`, `duration_seconds`, `resolution`, `aspect_ratio`, `audio` | the MP4 inline as `video_url` (≤ 50 MB; H3's at least 1.625 s, Wan's at least 2 s), the length added, or on an edit the length made, in each vendor's spelling; more seconds than Wan's source has are refused at submit | `resold_operations_on_fal_send_the_source_clip_inline`, `fal_resold_video_operations_say_what_they_take_and_answer` | 🟡 wiremock |
| fal's 19 rows billed by the clip (2026-12-23: FLUX 3, Kling 4.0, Flash and O3, Omni Flash, HappyWan, HappyHorse, Grok Imagine, Muse, Luma's reframe, Bria's eraser) × prompt, `source_video`, `duration_seconds`, `resolution`, `aspect_ratio`, `audio`, `seed`, `reference` images | the MP4 (or MOV, where the vendor says it takes one) inline as `video_url`, or `video_urls: [clip]` on Muse's edit; an edit sends no length; `resolution` always; references as `image_urls` or `reference_image_urls`, in order; Luma's reframe is refused at the quote without an `aspect_ratio` | `clips_fal_bills_by_their_length_go_inline_with_no_length_of_their_own`; conformance `every_request_a_fal_video_row_takes_fits_its_endpoints_schema` | 🟡 wiremock |
| `fal/flux-2`, `-turbo`, `-flash`, `-pro`, `-max`, `-flex`, `-klein-4b`, `-klein-9b`, `-klein-4b-base`, `-klein-9b-base` × prompt, images, `size`, `seed`, `output_format`, `guidance_scale` (dev, turbo, flash, flex, klein base), `steps` (dev, flex, klein), `negative_prompt` (klein base) | text-to-image at each endpoint; with images its `/edit` twin and an `image_urls` list (4 images on dev, turbo, flash, klein; 8 on pro, max, flex); size as `image_size` {width, height}; `steps` as `num_inference_steps`; no `num_images` | `flux_2_on_fal_routes_by_images`, `fal_flux_2_rows_are_carried_with_fals_contract`, `fal_flux_2_matches_the_endpoint_input_schema` | 🟡 wiremock |
| `fal/bria-fibo-2`, `-fibo-gen-1.5` × prompt, `aspect_ratio`, `resolution`, `seed`, `style` and one `redux` image (FIBO 2) | `bria/fibo-2/generate` (tiers "1K", "2K"), `bria/fibo-gen-1.5/text-to-image` ("1MP", "4MP"); the reference as `image_url`, refused beside a style; the answer's `image`, whose `images` can be empty | `bria_fibo_on_fal_sends_brias_own_fields`, `bria_on_fal_refuses_what_its_endpoints_do_not_take`, `fal_bria_fibo_rows_are_carried_with_fals_contract` | 🟡 wiremock |
| `fal/bria-fibo-2-edit`, `-fibo-edit-1.5` × prompt, 1 to 4 images, mask or `region`, `aspect_ratio`, `seed` | `bria/fibo-2/edit`, `bria/fibo-edit-1.5/edit`: the prompt as `instruction`, `image_urls`, `mask_url`; refused before the call: a mask with several images, an `aspect_ratio` with one | the same two adapter tests, `fal_bria_fibo_rows_are_carried_with_fals_contract` | 🟡 wiremock |
| `fal/flux-pro-vto` × the person (`init`), one garment (`reference`), prompt, `seed`, `output_format` | `fal-ai/flux-pro/v1/vto`: `human_image_url`, `garment_image_url` | `flux_try_on_on_fal_takes_a_person_and_one_garment`, `fal_flux_1_pro_rows_are_carried_with_fals_contract` | 🟡 wiremock |
| `fal/bria-virtual-try-on`, `-product-holding` × the person (`init`), 1 to 3 garments or product images (`reference`), prompt, `aspect_ratio`, `seed` | `bria/fibo-edit-1.5/virtual-try-on` (`garment_image_urls`), `…/product-holding` (`product_image_urls`): the person as `person_image_url`, the prompt as `instruction` and left out when blank | `bria_people_endpoints_on_fal_take_the_person_apart_from_the_references`, `fal_bria_people_rows_are_carried_with_fals_contract` | 🟡 wiremock |
| `fal/bria-genfill-v2`, `-eraser`, `-expand`, `-increase-resolution`, `-upscale-exact`, `-guided-remove-background`, `-extract-object` × the init image, mask or `region` (GenFill, eraser), `expand`, prompt (GenFill, expand, guided, extract), `steps` (GenFill), `output_format` (upscalers) | each at its own `bria/…` endpoint: GenFill's prompt as `instruction` and steps as `steps_num`; the 2x/4x upscaler's container as `output_type`; `expand` as `canvas_size` with `original_image_size` and `original_image_location`, read from the image's bytes, 25 MP or more refused before the call; no mask refused; a missing init refused (fal would run a sample of its own) | `bria_operations_on_fal_send_their_own_fields`, `bria_expand_on_fal_sends_the_canvas_and_the_images_place_on_it`, `fal_bria_operations_are_carried_with_fals_contract` | 🟡 wiremock |
| `fal/flux-2-pro-outpaint` × `expand`, the init image, `output_format` | `fal-ai/flux-2-pro/outpaint`: `image_url`, `expand_left` / `_top` / `_right` / `_bottom` (≤ 2048), no prompt; `extra` adds `mode`, `auto_crop` and can't change a side; nothing to grow is refused before the call | `flux_2_pro_outpaint_on_fal_sends_the_sides_and_no_prompt`, `fal_flux_2_pro_outpaint_is_carried_with_fals_contract` | 🟡 wiremock |
| `fal/flux-kontext-pro`, `-max`, `fal/flux-pro-1.1-ultra`, `-1.1-redux`, `-1.1-ultra-redux`, `fal/flux-pro-fill`, `-erase` × prompt, images, `aspect_ratio` (Kontext, ultra), `guidance_scale`, `steps`, `size` (Redux), mask and `region` (fill, erase) | Kontext: no image → `…/kontext[/max]/text-to-image`, one → `…/kontext[/max]` (`image_url`), two to four → `…/multi` (`image_urls`); ultra's `redux` image prompt as `image_url`; fill and erase send the mask as `mask_url` and refuse a request without one; erase sends no `prompt` | `flux_1_pro_on_fal_routes_by_images_and_masks`, `fal_flux_1_pro_rows_are_carried_with_fals_contract` | 🟡 wiremock |
| `fal/recraft-v4`, `-v4-pro`, `-v4-vector`, `-v4-pro-vector`, `-v4.1`, `-v4.1-pro`, `-v4.1-vector`, `-v4.1-pro-vector`, `-v4.1-utility`, `-v4.1-utility-pro`, `-v4.1-flash`, `-v4.1-flash-v2` × prompt, `size`, `palette` | each row's own endpoint; `size` from Recraft's 1K or 2K table as `image_size`; `palette` as `colors` [{r, g, b}]; SVG rows answer fal's `image/svg+xml` | `recraft_v4_on_fal_sends_its_size_and_palette`, `fal_recraft_v4_rows_are_carried_with_fals_contract` | 🟡 wiremock |
| `fal/recraft-v3` (images), `-v4-style`, `-v4-style-pro`, `-v4-style-vector`, `-v4-style-pro-vector`, `-vectorize`, `-vectorize-pro`, `-upscale-crisp`, `-upscale-creative` × the init image, `strength` and `negative_prompt` (V3 images), `style` references, `palette` | V3 with an image → `/image-to-image` (`image_url`, `strength`, `negative_prompt`; text-to-image gets neither); style rows send `style` references as `image_urls` (+$0.005 when the style is made from them); vectorize and upscale send `image_url` alone and read fal's one `image` | `recraft_operations_on_fal_send_their_own_fields`, `fal_recraft_operations_are_carried_with_fals_contract` | 🟡 wiremock |
| `ideogram/p-image-ideogram` × prompt, `quality`, `resolution`, `aspect_ratio`, `seed` | `POST /v2/image/generate/p-image-ideogram` as JSON: `quality` (medium when none is asked), `resolution` "1k" \| "2k", `aspect_ratio` "16x9", `seed`, `num_images` 1 | `p_image_through_ideogram_sends_its_json_fields`, `ideogram_p_image_is_carried_with_ideograms_contract` | 🟡 wiremock |

### 2026-11-09 audit fixes

From `docs/superpowers/2026-11-09-provider-audit.md`, each vendor fact re-read
that day.

| param × provider | what reaches the vendor (or what is billed) | proof | status |
|---|---|---|---|
| ref role `reference` × `vidu/viduq3-turbo` | not offered; the adapter refuses one before any call (Vidu documents only the subjects form for viduq3-turbo on reference2video) | `vidu_q3_turbo_serves_every_endpoint_the_adapter_routes_to`, `viduq3_turbo_refuses_reference_images_before_any_call` | 🟡 wiremock |
| `extra.movement_amplitude`, `extra.bgm` × `vidu/viduq1` | sent on start-end2video and reference2video, left out on text2video (its body has neither) | `viduq1_text2video_sends_no_movement_amplitude_or_bgm` | 🟡 wiremock |
| `aspect_ratio` × `minimax/MiniMax-H3-Lite`, `-NC` reference-to-video | the row's default (16:9) when none is asked: they "do not support `adaptive` yet" | `h3_lite_references_never_ride_on_the_adaptive_default` | 🟡 wiremock |
| `aspect_ratio` × `tokenhub/kling-image-o1`, `-v3-omni` text-to-image | 16:9 when none is asked (TokenHub's own `auto` is refused for text-to-image); with images, none, so `auto` follows them | `kling_omni_text_to_image_never_rides_on_the_auto_default` | 🟡 wiremock |
| result `content_type` × Replicate, BFL | the bytes' type (the router already relabelled by bytes) | `a_result_is_labelled_with_the_type_its_bytes_are` (both adapters) | 🟡 wiremock |
| price × `openai/gpt-image-2` `quality` | low $0.006, medium $0.053, high $0.211 at 1024² | `varying_rows_price_the_variant_asked_for`, `an_openai_image_is_quoted_by_its_quality_and_its_size`, `gpt_image_2_estimate_is_openais_table_by_quality` | 🟡 |
| price × every OpenAI row's `size` (2026-12-23) | OpenAI's published table at 1024², 1536×1024 and 1024×1536, by quality; past it, 2.5 and 2.6 bill the calculator's square ($0.00864 + $0.00432 a megapixel at medium on 2.5), never under OpenAI's figure; `gpt-image-2` still scales by pixels alone | `gpt_image_prices_are_openais_published_table`, `a_larger_gpt_image_2_5_or_2_6_is_priced_as_openais_calculator_prices_a_square` | 🟡 |
| price × Ideogram 3.0 `character` reference | $0.15 / $0.10 / $0.20 (Default / Turbo / Quality) | `varying_rows_price_the_variant_asked_for` | 🟡 |
| price × `luma/ray-2`, `luma/dream-machine` `resolution` | 1080p $0.95, 4k $1.05 (Luma's 5 s figures) | `varying_rows_price_the_variant_asked_for` | 🟡 |

### ByteDance and Kling models added 2026-12-23

Each row's facts are read from the vendor's page of that day (dates in
`models/{bytedance,kling}.yaml`). None was run live.

| param × model | what reaches the vendor | proof | status |
|---|---|---|---|
| `reference` images × every `bytedance/dreamina-seedance-2-*` row | an `image_url` block with `role: reference_image`, in the caller's order (≤ 9 on 2.0, 30 on 2.5 and 2.6, 10 on their flash models); never beside a frame (`ref_role_conflict`, and the adapter refuses too) | `reference_images_go_as_reference_image_blocks_in_order`, `frames_and_references_together_are_refused_before_any_call`; conformance `bytedance_seedance_2_x_rows_are_carried_with_their_documented_contract` | 🟡 wiremock |
| no prompt × every Seedance row with a first frame | no text block ("Text (optional) + image"); text-to-video, reference images or not, is `prompt_required` | `an_empty_prompt_sends_no_text_block`; conformance `bytedance_rows_take_prompts_as_byteplus_does` | 🟡 wiremock |
| `aspect_ratio` × Seedance 2.5, 2.6 and their flash models | `ratio`, but none beside a first frame (it "only supports `adaptive`"), where strict refuses it | `a_first_frame_sets_the_shape_on_seedance_2_5_and_2_6`; conformance `every_row_whose_frames_set_the_shape_declares_it` | 🟡 wiremock |
| `reference` images × `kling/video-kling-v4`, `-v4-flash`, `-v3-omni`, `-o1` | `POST /omni-video/<model>`, `contents`: the prompt, `first_frame`, each `refer_image` named `image_1`, `image_2`, …, `last_frame` | `reference_images_go_to_omni_video_between_the_frames`; conformance `kling_omni_and_o1_video_are_carried_with_their_documented_contract` | 🟡 wiremock |
| `aspect_ratio` × `kling/video-kling-v3-omni`, `-o1` | `settings.aspect_ratio`, 16:9 when none is asked (Kling requires one without a first frame); none beside a first frame | `omni_and_o1_always_go_to_omni_video_with_a_ratio_unless_a_frame_sets_it` | 🟡 wiremock |
| `extra.dynamic_range` × `kling/video-kling-v4` | `settings.dynamic_range` (`sdr`, `hdr`), + $0.047/s at 1080p and $0.078/s at 4k; refused at 720p before the quote | `o1_lengths_and_hdr_below_1080p_are_refused_before_any_call`; conformance `kling_4_0_alone_offers_hdr`; `varying_rows_price_the_variant_asked_for` | 🟡 wiremock |
| `duration_seconds` × `kling/video-kling-o1` from a first frame alone | only 5 or 10 s, else refused before the quote | the same test; conformance `DIRECT_VIDEO_RULES` | 🟡 wiremock |
| prompt, images, `resolution`, `aspect_ratio` × `kling/kling-v4`, `-v3-omni`, `kling-image-o1` | `POST /image-generation/<model>`: `contents` (the prompt, each `refer_image` named `image_n`), `settings` (`result_type: single`, `n: 1`, the tier as `1k`/`2k`/`4k`); polled at `GET /tasks`, the `type: image` output downloaded | `the_current_design_sends_contents_and_reads_the_image_from_tasks`, `a_job_on_the_current_design_is_read_from_tasks`, `every_kling_image_row_has_an_endpoint`; conformance `kling_current_image_rows_are_carried_with_their_documented_contract` | 🟡 wiremock |
| a prompt past 4,200 characters beside 8 to 10 references × `kling/kling-v4` | refused before the quote | `a_long_prompt_beside_eight_references_is_refused` | 🟡 wiremock |

### 2026-12-23 model drift: Ideogram, Recraft and PixelLab

Each vendor fact read that day; the rows' comments quote it.

| param × provider | what reaches the vendor (or what is billed) | proof | status |
|---|---|---|---|
| `resolution`, `size`, `quality`, `background`, `seed`, mask × `ideogram/ideogram-4-6` | `POST /v2/image/generate/ideogram-4-6`: `size` "auto_2k" or "auto_4k" by the tier, or the exact size; none beside a mask; both at once, or `very_low` past 2K, refused before the quote | `ideogram_4_6_names_its_output_tier`, `what_ideogram_4_6_cannot_make_is_refused_before_any_call`; conformance `ideogram_4_6_is_carried_with_its_documented_contract` | 🟡 wiremock |
| `strength`, `resolution`, `size`, refs × `ideogram/ideogram-4-6-remix`, `-4-5-remix` | `POST /v2/image/remix/{model}`: `image`, `reference_images` (≤ 4), `image_weight` 100 (strength 0) to 1, "source_4k" or an exact size | `a_remix_follows_the_image_as_far_as_strength_lets_it` | 🟡 wiremock |
| `region`, mask, refs × `ideogram/ideogram-4-6-precise-edit` | 4.5 Precise Edit's body at its own path | `precise_edit_4_6_has_its_own_path`, `a_masked_precise_edit_takes_at_most_three_references` | 🟡 wiremock |
| `quality`, `resolution`, `aspect_ratio`, `negative_prompt` × `ideogram/ideogram-4-transparent`, `-3-transparent` | JSON: `rendering_speed`, `output_resolution` "1k" … "4k" (4.0), ratios as "4x1", `upscale_factor` an extra (3.0) | `transparent_images_send_their_json_fields` | 🟡 wiremock |
| images, `quality`, `aspect_ratio` × `ideogram/ideogram-vector-1`; an image × `-vectorize` | `POST /v2/svg/generate/…`, `/v2/svg/vectorize/…`: a `generation_id`, polled at `/v2/generations/{id}`, its SVG kept as `image/svg+xml`; resumable | `a_vector_is_a_job_polled_for_its_svg`, `a_late_look_at_a_job_says_what_ideogram_said`, `only_the_job_endpoints_are_resumable` | 🟡 wiremock |
| an image × `ideogram/remove-background`; an image, a prompt, `quality` × `ideogram/ideogram-3-replace-background` | `private: true` on both; the swap a job, polled as above | `a_removed_background_is_answered_at_once_or_fails_with_ideograms_reason`, `a_replaced_background_is_a_private_job` | 🟡 wiremock |
| `aspect_ratio`, `resolution`, `size`, refs × `ideogram/seedream-5-5`; Nano Banana 2.1 | `aspect_ratio` ("auto" for an edit that names none) and `resolution_tier`, or an exact `resolution`; no seed on any resold image model | `seedream_5_5_takes_a_tier_and_ratio_or_an_exact_size`, `nano_banana_through_ideogram_sends_its_own_fields` | 🟡 wiremock |
| refs, `extra.style_id`, `zdr` × `recraft/recraftv4_styles*` | `style_reference_urls` (≤ 10 data URLs) or `style_id`; neither, both, or `zdr` beside images refused before the quote | `a_v4_style_comes_from_its_reference_images_or_a_style_id` | 🟡 wiremock |
| an init image, `strength` × `recraft/recraftv3`, `recraftv3_vector` | `POST /v1/images/imageToImage`: `image_url` a data URL, `strength` (0.5 when none is asked), no `size` | `an_init_image_on_v3_goes_to_image_to_image` | 🟡 wiremock |
| an image, a mask or region, `expand`, `aspect_ratio` × Recraft's ten tools | each its own endpoint, JSON with `image_url` and `mask_url`; `model: recraftv3` on inpaint, outpaint and generate-background only; `version: v1_pro` on vectorize-pro; a remix's `size` 1:1 unless asked | `each_tool_sends_its_own_fields_to_its_own_endpoint`, `a_tool_without_what_it_works_on_is_refused_before_any_call`, `a_tools_one_image_is_read_and_labelled` | 🟡 wiremock |
| `size`, `background`, images, a mask × `pixellab/pixen`, `bitforge`, `inpaint`, `remove-background`, `image-to-pixelart` | each its own endpoint, images as `Base64Image`; an operation on an image sends that image's own size; pixel art a quarter of the picture's size unless one is asked | `each_operation_sends_its_own_fields_to_its_own_endpoint`, `what_pixellab_cannot_make_is_refused_before_any_call`; conformance `pixellab_rows_are_carried_with_their_listed_prices_and_sizes` | 🟡 wiremock |

Not verified live: no Ideogram, Recraft or PixelLab key.

### 2026-12-23 model drift: PixVerse, MiniMax and Vidu

Each vendor fact read that day; the rows' comments quote it.

| param × provider | what reaches the vendor (or what is billed) | proof | status |
|---|---|---|---|
| `pixverse/v7` × route, prompt, `duration_seconds`, `resolution`, `aspect_ratio`, `audio`, refs | text/ or img/ (first frame) by its own id, or fusion/ (≤ 30 `reference` images as `image_references: [{img_id}]`, in order); int 3–60 s; 480p–2k, 720p when none is asked; the ratio on text/ and fusion/ (16:9 when none is asked); `generate_audio_switch` only when asked for; no `prompt` when a frame comes without one | `v7_goes_out_at_its_own_default_quality_and_needs_no_prompt_with_an_image`, `reference_images_go_to_fusion_in_the_order_they_were_sent`, `pixverse_v7_is_carried_with_its_documented_contract` | 🟡 wiremock |
| `pixverse/v5.6`, `v5.5` × route, `duration_seconds`, `resolution`, `audio`, `extra.generate_multi_clip_switch` (v5.5) | text/, img/, fusion/ (≤ 7 references) and, on v5.6, transition/; 5, 8 or 10 s, no 10 s at 1080p; v5.5's sound and multi-clip refused with references | `a_length_a_model_does_not_make_at_1080p_is_refused`, `references_pixverse_does_not_take_are_refused_before_any_upload`, `pixverse_v5_6_and_v5_5_are_carried_with_their_documented_contract` | 🟡 wiremock |
| ref role `reference` × `pixverse/v6`, `c1` | fusion/, ≤ 7, never beside a frame | `reference_images_go_to_fusion_in_the_order_they_were_sent`, `pixverse_v6_and_c1_take_up_to_seven_reference_images` | 🟡 wiremock |
| price × PixVerse V7, V5.6, V5.5 | V7 per second by quality, sound and references free; V5.6 and V5.5 per clip, + sound, + V5.5's multi-shot | `varying_rows_price_the_variant_asked_for` | ✅ |
| `minimax/MiniMax-H3-Max-Turbo`, `-MG`, `-NC` × route, `resolution`, `duration_seconds`, refs | the V2 API; each its own tiers (480P to 1080P; 768P and 2K; 480P and 768P) and int seconds (5–15, 4–15, 4–15) | `every_video_row_goes_to_the_api_that_serves_it`, `minimax_h3_extended_models_are_carried_with_their_documented_contract` | 🟡 wiremock |
| `audio` × every `minimax/MiniMax-H3*` video row | `generate_audio`, only when asked for (MiniMax's default is on) | `audio_goes_as_minimaxs_generate_audio`, `every_minimax_h3_video_row_takes_the_audio_switch` | 🟡 wiremock |
| `extra.prompt_expansion_mode` × `minimax/MiniMax-H3-Max`, `-Max-Turbo` | inside MiniMax's own `extra` object | `prompt_expansion_mode_goes_inside_minimaxs_extra` | 🟡 wiremock |
| `resolution` × MiniMax Hailuo and 01-series rows | the row's own default (768P; 720P) when none is asked | `a_v1_clip_with_no_resolution_named_goes_at_the_rows_default`, `minimax_v1_rows_name_minimaxs_default_resolution` | 🟡 wiremock |
| `minimax/T2V-01`, `T2V-01-Director`, `I2V-01`, `I2V-01-live`, `I2V-01-Director`, `S2V-01` × prompt, refs, `duration_seconds` | the v1 API, 6 s at 720P; no `prompt` when an image comes without one; S2V-01 sends neither length nor resolution | `the_01_series_goes_to_the_v1_api_with_only_what_each_takes`, `subject_to_video_sends_no_duration`, `minimaxs_01_series_is_carried_at_its_published_prices` | 🟡 wiremock |
| `minimax/MiniMax-H3-Image`, `-Highspeed` × prompt, `resolution`, `aspect_ratio`, `size`, `output_format`, init images | `POST /v1/images/generations`, or `/v1/images/edits` with `images: [{image_url}]` (≤ 16, in order); the tier as `area` (4K when none is asked), or an exact `size` alone (beside a tier or ratio it is refused); `b64_json` back | `h3_image_makes_an_image_from_text_at_the_tier_asked`, `h3_image_edits_send_every_image_in_order`, `h3_image_takes_an_exact_size_alone`, `minimax_h3_image_is_carried_with_its_documented_contract` | 🟡 wiremock |
| `extra.disable_prompt_enhanced` × `minimax/MiniMax-H3-Image`, `-Highspeed` | text-to-image only, and only beside a size or a ratio (refused before the call otherwise) | `turning_prompt_enhancement_off_needs_a_shape_and_no_image` | 🟡 wiremock |
| `minimax/image-01-live` × prompt, `aspect_ratio`, `seed`, subject image | image-01's endpoint and body by its own id; no `size` and no 21:9 | `image_01_live_goes_to_image_01s_endpoint_by_its_own_id`, `minimax_image_01_live_is_image_01_without_its_size_and_widest_ratio` | 🟡 wiremock |
| `vidu/image-viduq2`, `image-viduq1` × prompt, images, `resolution` (Q2), `aspect_ratio`, `seed` | `POST /ent/v2/reference2image` (`model` "viduq2" / "viduq1", `images`, 1K → "1080p"), polled at `/ent/v2/tasks/{id}/creations`; Q1 without an image refused | `an_image_is_submitted_polled_and_downloaded`, `references_go_as_images_in_order_with_the_ratio_and_the_tier`, `vidu_q1_images_need_a_reference`, `every_resumable_image_job_is_read_by_poll_job` | 🟡 wiremock |
| price × MiniMax H3 480P, H3 variants, H3-Image, Vidu Q4 Preview, Vidu images | each vendor's own table; H3-Image its per-image examples at list price, two or more references at the figure for three | `varying_rows_price_the_variant_asked_for` | ✅ |

### Image models other vendors make and fal resells, added 2026-12-23

`providers/image/fal/resold.rs` holds one entry a model (its text and edit
endpoints, how images and the tier go, what can't go together); every one runs
on fal's queue. Each schema and price was read that day at the endpoint the
row's comments cite. Not verified live: no fal key here.

| param × row | what reaches fal (or what is billed) | proof | status |
|---|---|---|---|
| every row | `POST {queue}/{endpoint}`, the endpoint by whether images are sent (and a third for Z-Image's masks); polled at the `status_url` and read at the `response_url` fal names, while those are on the configured base, else at the endpoint's own; never sent twice, and delivered late when litegen's deadline passes first | `a_resold_model_is_submitted_once_polled_and_downloaded`, `a_queue_url_elsewhere_is_rebuilt_on_the_configured_base`, `a_job_fal_took_is_never_sent_again`, `a_job_that_outlasts_the_call_is_delivered_later`, `every_resold_model_is_a_catalog_row`, `no_resold_row_lets_through_a_field_the_adapter_writes`; lib `every_resumable_image_job_is_read_by_poll_job` | 🟡 wiremock |
| every request a fal image row takes (its own models' too) | a body that fits the input schema of the endpoint it goes to, as the drift snapshots hold it: names, types, enums, bounds, list lengths, required fields | conformance `every_request_a_fal_image_row_takes_fits_its_endpoints_schema` (5,174 requests) | ✅ against fal's schemas |
| `resolution` | as it is (`2K`); in lower case (`2k`) on Grok Imagine; as `image_size` "auto_2K" on Seedream, never beside a `size`; as the `upscale_factor` that makes the source that large on Topaz | `nano_banana_on_fal_is_sent_googles_fields`, `grok_imagine_on_fal_takes_a_lower_case_tier`, `seedream_on_fal_takes_its_tier_as_an_image_size`, `topaz_on_fal_is_told_the_factor_that_makes_the_tier` | 🟡 wiremock |
| `size` | `image_size: {width, height}`. An edit that names none is asked for its source's shape in about a megapixel where the size sets the price (GPT Image, Qwen-Image 3, MAI, HunyuanImage 3, Qwen Image Edit, Z-Image), and Ideogram 4.6 for its shape at 2K when the source is larger; those rows' images go as base64, to be measured | `gpt_image_on_fal_is_sent_a_size_it_was_priced_at`, `mai_image_on_fal_keeps_an_edit_to_sizes_it_makes`, `a_model_billed_by_the_megapixel_is_always_told_its_size`, `ideogram_on_fal_names_the_image_it_edits`; unit `an_edits_shape_is_the_sources_within_what_the_endpoint_takes`, `an_image_is_measured_as_it_is_shown` | 🟡 wiremock |
| `init`, `reference`, `style`, `subject`, mask | the endpoint's own list (`image_urls`, `reference_image_urls`, Krea 2's `image_style_references`), or the image to edit as `image_url` with the rest in a list (Ideogram, Uni-1); a mask as `mask_url` (`mask_image_url` on Z-Image) | the wire tests above and below | 🟡 wiremock |
| `quality`, `background`, `style`, `aspect_ratio`, `negative_prompt`, `steps`, `guidance_scale`, `strength`, `seed`, `output_format` | under fal's own names; Ideogram's Replace Background takes its quality as `rendering_speed` | `qwen_image_and_wan_on_fal_are_sent_dashscopes_fields`, `kling_images_on_fal_go_to_each_versions_own_endpoint`, `h3_image_and_krea_on_fal_are_sent_their_own_fields`, `uni_1_on_fal_edits_only_an_init_image`, `muse_image_on_fal_takes_a_size_or_a_ratio`, `vidu_hidream_and_ernie_on_fal_are_sent_their_own_fields`, `klings_long_page_on_fal_picks_its_skill_from_the_images`, `ideogram_vector_and_the_open_bases_on_fal_are_sent_their_own_fields` | 🟡 wiremock |
| operations: Nano Banana 3's upscaler, Topaz's four, Pixelcut's and Ideogram's cutouts, Pixelcut expand, Ideogram's object removal and Replace Background, Google's try-on | each its own endpoint and only its fields; the two cutouts in one call on the sync host, like the other matting rows | `operations_on_fal_are_sent_only_their_own_fields`, `pixelcut_and_ideogram_cutouts_on_fal_run_in_one_call` | 🟡 wiremock |
| `fal/nano-banana-3-segment` × a text prompt | `POST google/nano-banana-3/segment` `{image_url, objects: [text], placement: original, resolution: 2K}`; the cutout's transparency is the mask, one over all that was named; points and boxes refused | `nano_banana_3_on_fal_segments_what_a_prompt_names` | 🟡 wiremock |
| what these can't make | refused at the quote in the adapter's words, or, for what only the image's bytes show (its size), at submit before any call | conformance `an_image_adapter_refuses_at_submit_only_what_its_preflight_refuses` (`IMAGE_RULES`) | ✅ |
| price × every row | fal's own table, by tier, size, quality, image count and extra | conformance `fal_resold_image_prices_are_fals`, `gpt_image_on_fal_costs_what_fals_tables_say`, `fal_resold_image_rows_are_carried_with_fals_contract`, `fal_resold_image_sizes_are_the_ones_fal_takes_and_prices` | ✅ |

### xAI (Grok Imagine), direct, added 2026-12-23

`providers/image/xai.rs` and `providers/video/xai.rs`, read from
[docs.grok.com](https://docs.grok.com/developers/model-capabilities/imagine.md)
that day. Not verified live: no xAI key here
(`live_xai_images`, `live_xai_videos` in `tests/live_providers.rs` are ready
for one, about $0.59 in all).

| param × provider | what reaches the vendor (or what is billed) | proof | status |
|---|---|---|---|
| `xai/grok-imagine-image-2.0`, `grok-imagine-image` × prompt, init images | `POST /images/generations`, or `/images/edits` with `image: {url}` for one and `images: [{url}]` for several (≤ 5; ≤ 3 on 1.0), in the request's order; each a data URL typed by its bytes (JPEG, PNG or WebP; another kind is refused before the call); `response_format: "b64_json"`, so the image comes in the answer; never `n` | `text_goes_to_generations_with_the_tier_and_quality_it_is_priced_at`, `one_image_is_edited_alone_and_several_in_their_order`, `an_image_xai_cannot_read_is_refused_before_any_call`, `n_and_the_fields_litegen_owns_never_come_from_the_caller`, `xai_image_rows_are_carried_with_their_documented_contract` | 🟡 wiremock |
| `resolution` × xAI images | "1K" → `1k`, "1.5K" → `1.5k` (2.0 only), "2K" → `2k`; always sent, 1K when none is asked | `every_tier_a_row_offers_is_one_of_xais` | 🟡 wiremock |
| `quality` × `xai/grok-imagine-image-2.0` | `low` (the default) or `medium`, always sent: left out, xAI's `auto` picks one and bills it | `text_goes_to_generations_with_the_tier_and_quality_it_is_priced_at` | 🟡 wiremock |
| `aspect_ratio` × xAI images | as asked; beside exactly one image it is refused at the quote (xAI keeps that image's shape) | `an_edit_of_one_image_keeps_its_shape`, `an_image_adapter_refuses_at_submit_only_what_its_preflight_refuses` | 🟡 wiremock |
| `xai/grok-imagine-video-1.5`, `-1.5-lite`, `grok-imagine-video` × prompt, `duration_seconds`, `resolution`, `aspect_ratio`, `audio` | `POST /videos/generations`: `duration` (whole seconds, 1–15) and `resolution` always sent; `generate_audio` only when asked for (xAI's default is on); no `prompt` when a frame comes without one; no ratio with a first frame alone | `text_to_video_sends_xais_own_fields`, `a_first_frame_starts_the_clip_with_or_without_a_prompt`, `a_clip_from_one_image_takes_no_ratio`, `a_clip_with_no_frame_needs_a_prompt`, `xai_video_rows_are_carried_with_their_documented_contract` | 🟡 wiremock |
| ref roles × xAI video | `first_frame` → `image`; `last_frame` → `last_frame`; `keyframe` → `keyframes: [{image, timestamp_s}]`, one at 0 s as `image` and one at the clip's length as `last_frame`; `reference` → `reference_images`, in order. 1.5 takes them together (≤ 1, 1, 4 and 14), 1.0 a first frame or ≤ 7 references, Lite a first frame | `pinned_images_go_to_the_field_for_their_time`, `references_keep_their_order_and_go_beside_a_first_frame_on_1_5`, `every_other_row_whose_vendor_takes_frames_or_references_keeps_them_apart` | 🟡 wiremock |
| what xAI video can't make | refused at the quote: 1080p with references, voices, a last frame or a keyframe; over 10 s with references on 1.0; pinned images under 1/3 s apart | `a_guided_clip_is_720p_at_most_and_ten_seconds_on_the_first_model`, `images_pinned_closer_than_a_third_of_a_second_are_refused`, `a_direct_video_adapter_refuses_at_submit_only_what_its_preflight_refuses` | 🟡 wiremock |
| `extra.reference_audios` × `xai/grok-imagine-video-1.5` | up to 3 preset voices, `{"voice_id": "eve"}`; a clip of the caller's own (`url`) is refused: xAI opens it to trusted partners only, with no published price | `voices_are_xais_presets_three_at_most` | 🟡 wiremock |
| poll × xAI video | `GET /videos/{request_id}`: HTTP 202 or `pending` → processing, `done` → the clip's link, `failed` and `expired` → failed, in xAI's words; `done` with `respect_moderation: false` or no link → failed | `a_pending_job_is_still_running_with_or_without_a_body`, `a_finished_job_hands_over_its_clip_or_says_why_it_cant`, `a_job_that_ended_without_a_clip_says_why`, `every_video_and_3d_poll_fails_an_undocumented_state` | 🟡 wiremock |
| `xai/grok-imagine-edit-video`, `-extend-video` × prompt, `source_video`, `duration_seconds` | `POST /videos/edits` or `/videos/extensions` on `grok-imagine-video`: `video: {url}`, the MP4 as a data URL (≤ 50 MB, litegen's own limit); `duration`, the seconds added, on an extension alone. Priced at 480p or 720p by the clip's own pixels, since xAI keeps its size | `a_clip_is_edited_or_extended_at_its_own_endpoint` | 🟡 wiremock |
| price × every xAI row | xAI's per-image or per-second rate by resolution (and quality), plus each input image: $0.01, or $0.002 on the 1.0 models | `xai_image_rows_are_carried_with_their_documented_contract`, `xai_video_rows_are_carried_with_their_documented_contract`, `an_xai_request_is_quoted_at_xais_price_or_refused_before_anything_is_reserved` | ✅ |

### Alibaba (Model Studio), direct, added 2026-12-23

`providers/image/alibaba.rs` and `providers/video/alibaba.rs`, read from
[the Model Studio docs](https://www.alibabacloud.com/help/en/model-studio/model-api-reference)
that day. Not verified live: no Alibaba key here (`live_alibaba_images`,
`live_alibaba_videos` in `tests/live_providers.rs` are ready for one, about
$0.92 in all).

| param × provider | what reaches the vendor (or what is billed) | proof | status |
|---|---|---|---|
| the host × every Alibaba row | `api_base`, else the credential's workspace on its region's gateway, else the host its region shares (Singapore's by default); HappyWan is refused before any call without a workspace | `a_call_goes_to_its_keys_region_and_workspace`, `a_region_or_workspace_that_could_name_another_host_is_refused`, `an_orgs_own_key_never_goes_to_the_operators_workspace`, `happywan_asks_for_the_keys_workspace` | 🟡 wiremock |
| `alibaba/qwen-image-*`, `z-image-turbo` × prompt, init images | `POST /services/aigc/multimodal-generation/generation`, answered in the call: `input.messages[0].content` = the images in the request's order (each a data URL typed by its bytes), then the one `text`; `n: 1` (Z-Image has no `n`) | `qwen_image_makes_one_image_in_the_call`, `an_edit_keeps_the_last_images_shape`, `z_image_returns_the_prompt_it_rewrote`, `alibaba_image_rows_are_carried_with_their_documented_contract` | 🟡 wiremock |
| `alibaba/wan2.7-image*`, `vidu-image` × prompt, init images | the same body to `/services/aigc/image-generation/generation` with `X-DashScope-Async: enable`, then `GET /tasks/{id}`; a caller's link goes as it is, an upload as a data URL (for Vidu, published at litegen's own URL) | `wan_images_are_queued_and_waited_for`, `a_wan_task_ends_with_its_image_or_its_reason`, `vidus_image_model_is_a_task_at_a_listed_size`, `every_resumable_image_job_is_read_by_poll_job` | 🟡 wiremock |
| `size`, `resolution`, `aspect_ratio` × Alibaba images | `parameters.size`, always sent: the exact size (`WxH` → `W*H`), or the largest of the ratio at the tier (else the last image's shape, else a square); Wan with no ratio takes the tier itself (`2K`); Vidu's from its list. A size beside a tier or ratio is refused at the quote | `every_size_sent_is_one_its_model_makes`, `what_alibaba_cannot_make_is_refused_before_any_call` | 🟡 wiremock |
| `extra.prompt_extend`, `extra.watermark` × every Alibaba row that has them | always sent, `false` unless asked: Alibaba rewrites prompts by default and signs HappyHorse's videos. `prompt_extend_mode` turns the rewriting on | `extras_replace_the_rows_defaults_and_nothing_litegen_sends`, `wan_3_gets_the_prompt_as_written`, `happyhorse_picks_its_model_and_signs_nothing` | 🟡 wiremock |
| `alibaba/*` video × prompt, `duration_seconds`, `resolution`, `aspect_ratio`, `audio`, `seed`, `negative_prompt` | `POST /services/aigc/video-generation/video-synthesis`: `duration` (whole seconds) and `resolution` always sent; `ratio` only when asked, and never where a frame sets the shape; `audio` only when asked; `input.negative_prompt` on Wan 2.7 | `happywan_makes_a_clip_from_text`, `wan_3_gets_the_prompt_as_written`, `wan_2_7_picks_its_model`, `alibaba_video_rows_are_carried_with_their_documented_contract` | 🟡 wiremock |
| ref roles × Alibaba video | `input.media`, in the request's order: `first_frame`, `last_frame`, `reference` → `reference_image`, each a caller's link as it is or an upload as a data URL, with `reference_task_type: reference` on HappyWan. HappyHorse 1.1, Wan 2.7 and PixVerse V6 are sent to the model each mode has | `happywan_takes_frames_or_references`, `happyhorse_picks_its_model_and_signs_nothing`, `wan_2_7_picks_its_model`, `every_other_row_whose_vendor_takes_frames_or_references_keeps_them_apart` | 🟡 wiremock |
| `alibaba/pixverse-v6`, `viduq3-mix`, `viduq3-ad`, `viduq2-pro-fast` (resold) | by their long ids (`pixverse/pixverse-v6-kf2v`, `vidu/viduq3-mix_reference2video`); a tier and ratio as the `size` the page lists; images as links only (an upload is published at litegen's own URL), typed `image_url` or `image`; a PixVerse reference the prompt calls `@image1` goes under that `ref_name` | `pixverse_picks_its_model_and_its_size`, `pixverse_names_the_references_its_prompt_does`, `vidus_models_go_by_their_long_ids`, `every_resold_tier_and_ratio_has_a_size` | 🟡 wiremock |
| `alibaba/happywan-*-edit-video`, `-extend-video` × prompt, `source_video`, `duration_seconds`, `direction`, `resolution`, `audio`, `reference` images | the clip (MP4 or MOV, ≤ 200 MB) goes to Alibaba's own temporary storage first (`GET /uploads?action=getPolicy`, then the form), under the key that then queues the task, and in `input.media` as `reference_video` by its `oss://` address; `reference_task_type` `edit` (`duration: -1`) or `extend`, whose prompt starts "Extend @Video1 forward." or "backward."; `ratio: adaptive`. Singapore and Beijing keys only | `happywan_edits_or_extends_a_clip_it_stored_first`, `a_clip_alibaba_cant_store_queues_nothing` | 🟡 wiremock |
| what Alibaba can't make | refused at the quote: HappyWan Prime `hdr` below 4K, or 16:9 at 4K with a frame; Wan 2.7 references with a last frame or no prompt; PixVerse references with a prompt over 2,048 characters; a HappyHorse prompt over 5,000, a Chinese character counting as two; Wan Image Pro over 2048×2048 from images; `prompt_extend_mode: agent` from images | `what_alibaba_cannot_make_is_refused_before_any_call` (both adapters), `an_image_adapter_refuses_at_submit_only_what_its_preflight_refuses`, `a_direct_video_adapter_refuses_at_submit_only_what_its_preflight_refuses` | 🟡 wiremock |
| poll and cancel × Alibaba | `GET /tasks/{id}`: PENDING, RUNNING, SUCCEEDED, FAILED, CANCELED, and UNKNOWN once 24 hours have passed; `POST /tasks/{id}/cancel` while it is still queued | `every_status_maps`, `a_tasks_status_reads_as_alibaba_documents_it`, `only_a_queued_task_can_be_cancelled`, `every_video_and_3d_poll_fails_an_undocumented_state` | 🟡 wiremock |
| price × every Alibaba row | Singapore's International price: per image by tier, plus $0.003 for each image Qwen-Image 3.0 is given and twice as much for a rewritten Z-Image prompt; per second of output by resolution, HDR and (PixVerse) sound | `alibaba_image_rows_are_carried_with_their_documented_contract`, `alibaba_video_rows_are_carried_with_their_documented_contract`, `an_alibaba_request_is_quoted_at_alibabas_price_or_refused_before_anything_is_reserved` | ✅ |

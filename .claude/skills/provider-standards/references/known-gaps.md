# Known gaps and legacy patterns

This file lists core behaviors and legacy adapter patterns that a new
integration has to work around or report, re-checked against the code on
2026-11-03. Don't copy them, and don't paper over them inside a single adapter.

Several sessions are changing this code in parallel. Re-check an entry before
you rely on it. Most entries come with a grep that shows the current state,
because hand-made lists go stale. When you find an entry fixed, delete it from
this file.

## Contents

- [Billing](#billing)
- [Adapters](#adapters)
- [Lints and unused adapters](#lints-and-unused-adapters)

## Billing

- **Some variants bill at the default request's price.** Rules price most
  rows' variants (docs: `catalog-yaml.md` "Pricing"), but these can't be
  priced by variant today: an edit's input megapixels on BFL FLUX.2 (BFL
  bills them at its per-MP rate; a reference's size is unknown at the
  quote — output megapixels are priced by range since 2026-11-03), a FLUX 3
  Image Klein edit that keeps a large reference's size (its tier, up to
  $0.036; billed at 1K), FLUX 3 Image `resolution: match_input` (billed at
  its 2K ceiling, $0.10), FLUX 3 sizes within a few percent of a tier edge
  (BFL's equal-area bins vary by ratio; litegen's edges are 768², 1024²,
  1536², 2048²), Leonardo's rows (API prices only in its logged-in calculator), Luma ray-2
  and dream-machine below 1080p and at 9 s, ray-flash-2 and photon (Luma's API page
  lists only Ray3.2 and Uni-1.1; Ray 2's 5 s 1080p and 4k prices, from its
  upscale changelog, are rules since 2026-11-09), PixVerse v3.5 and v4.5 (off PixVerse's price page),
  PixelLab (a range by size, billed at its top), and TokenHub's
  rows (TokenHub bills the tokens each answer reports, `tokenhub_usage`;
  litegen bills its price table's per-output figure, so input-image tokens
  beyond it go unbilled, and its table gives no rate for text), and the resold
  rows fal bills by the token (Nano Banana 3, 2.1 and Lite, GPT Image,
  MAI-Image, MiniMax H3 Image: an image in is charged at fal's own figure for
  one, but the reasoning text of GPT Image 2.5 and 2.6 goes unbilled).
  An image sent to one of OpenAI's own rows is charged $0.012, fal's figure for a
  large one: OpenAI publishes its rate and no token count. One sent to Gemini 2.5
  Flash Image is charged as four tiles, whatever its size.
  *When a
  vendor publishes the price:* add the rule and a case to
  `varying_rows_price_the_variant_asked_for`.
- **A prompt's tokens are an estimate, and a model's thinking goes unbilled,
  where the vendor bills text by the token.** Those rows (OpenAI's and Google's
  image models, MiniMax H3 Image, and on fal GPT Image, Nano Banana 3, 2.1 and
  Lite, MAI-Image, MiniMax H3 Image and Gemini Omni Flash 1.2) charge what a
  prompt has past its first 1,000 tokens, counted as its UTF-8 bytes over 4
  (`prompt_tokens_over_1000` in `capabilities/pricing.rs`). The first 1,000 are
  part of the base price: $0.005 at OpenAI's $5 per million is the most a prompt
  can go uncharged. A tokenizer makes more of code and digits than one token to
  four bytes, so a long prompt of those is charged too little. Nothing in a
  request tells how many tokens a model will think, or a prompt enhancer write
  (MiniMax). *When a vendor counts a prompt before it bills it:* charge that
  count.
- **A failed job is free to its caller even when the vendor charged for it.**
  xAI bills a request its moderation stops ("we will still charge for the
  generation of the request", <https://docs.grok.com/developers/pricing.md>,
  2026-12-23), and litegen refunds every failed job, so the operator pays for
  those. They count against what the operator lets the organization use on the
  gateway's keys. Charging the caller would be a core change: a failure has no
  price of its own.
- **Wan 3.0 Prime keeps its price when Alibaba runs it as Wan 3.0.** "When
  resources are tight, individual wan3.0-video-prime tasks may be downgraded to
  wan3.0-video for inference", billed at that price (28.6% less at 1080P,
  <https://www.alibabacloud.com/help/en/model-studio/model-pricing>,
  2026-12-23). The finished generation's metadata names the model
  (`served_model`), but litegen has no way to charge less than it quoted.

## Adapters

- **Luma sends `resolution` only when asked.** When a caller names no
  `resolution`, the Vidu, Kling, TokenHub Kling, ByteDance, fal and MiniMax
  video adapters send the row's declared default, so the vendor makes what the
  request was priced at (Kling with TokenHub's Kling routes, ByteDance and fal
  since E10, 2026-11-12, and MiniMax's Hailuo path since 2026-12-23, through
  `extras.resolution.as_deref().or(model.string_default("resolution"))`).
  Luma's video rows (`luma/dream-machine`, `luma/ray-2`, `luma/ray-flash-2`)
  still leave it out, and Luma picks: it doesn't document its default, so those
  rows declare none. *When it does:* declare it on the row and send it the E10
  way. Current state:
  `grep -n 'extras.resolution' litegen-core/src/providers/video/luma.rs`.

## Lints and unused adapters

`cargo clippy --all-targets --all-features -- -D warnings` passes (since
2026-11-03; `src/mesh/`'s style lints are allowed in its own manifest,
`packages/3d-converter/mesh/Cargo.toml`). Keep it
so: a new finding is fixed, not allowed.

An adapter goes with its last model (`every_adapter_has_a_model_in_the_catalog`
in `proxy/registry.rs`), as OpenAI's video (Sora), Google's (Veo on the Gemini
API) and Hunyuan's images did. Google's own video would need a new one: Veo's
successor there, `gemini-omni-1.2-flash`, speaks the Interactions API, which
Google shows only as a call that blocks until the clip is done (read
2026-12-23).

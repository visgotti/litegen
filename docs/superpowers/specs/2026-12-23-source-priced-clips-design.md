# Clips priced by their source: design

2026-12-23. Approved by the user as a feature ("Yes, add them"); the choices below are litegen's own.

## What and why

Some vendors edit or extend a clip and charge by the length of the clip they are given. litegen can't
quote that today: `POST /v1/videos/cost` never reads the clip, and no price rule can name its length.
So 26 models at four vendors are left out. This adds them, with the same promise every other row
keeps: the quote, the reservation and the charge are one number, and it is the vendor's bill.

## Approaches considered

1. **Price rules read the source's measured length (chosen).** The clip is already read and measured
   before anything is reserved. The rules get its length, and the quote reads it too, for these rows
   only.
2. **The caller states the length.** Nothing to read, but a wrong number under-bills, and a gateway
   can't check it without reading the clip anyway.
3. **Quote the longest clip, settle on the vendor's bill.** Works for vendors that report a cost. Most
   don't, and a quote that is usually wrong is what litegen promises not to give.

## Prices

`PriceFacts` gains facts from the source clip, on a video operation only:

| Fact | What it is | Who needs it |
|---|---|---|
| `source_seconds` | its length, to the millisecond | everyone |
| `source_seconds_started` | the same, rounded up | Luma ("per started source second") |
| `source_megapixels` | its frame's pixels, in millions | xAI, whose output keeps the source's size |

- A rule gains one effect: `add_per_item_usd` × `per_item` **adds** to the price, where `per_item_usd`
  replaces it. `per_item` may name any derived fact, so "$0.01 per second of input" is
  `{ add_per_item_usd: 0.01, per_item: source_seconds }`.
- An operation with no `duration_seconds` param keeps its clip's length, so its `duration_seconds` is
  the source's. "$0.03 per second of generated video" stays `{ per_second_usd: 0.03 }`.
- `base_cost_usd` is the price of a 5 s, 854×480 source at the row's defaults.
- The loader refuses a `source_*` fact on a row that takes no `source_video`.

`ModelSchema::priced_by_source()` says whether a row's price needs the clip. Only then does the quote
read it. The quote and the submit build the same `VideoExtras` and price the same facts, and the
extras record what was measured, so a stored request says why it cost what it did.

## Measuring a clip nobody has to be trusted about

A header can say 1 s over 60 s of video. The vendor would bill 60. So for these rows:

- **The bytes measured are the bytes sent.** litegen downloads a URL once, measures that copy and sends
  that copy. It never forwards the caller's URL, which could answer differently the second time.
- **The clip is as long as it plays,** by the movie header, which is what `ffprobe` reports. Every other
  claim in the file is read to catch a lie: each picture and sound track's header, media header and
  sample table. When they disagree by more than a quarter of a second (a phone's trim that hides
  footage without cutting it, or a forged header), the clip is refused with the command that rewrites
  it. The quarter second is there because H.264 stores its frames out of order, so the media runs a
  few frames past what plays; a forged header can gain that much and no more. (Billing the longest
  claim instead overcharged every ordinary file by a frame, seen on real clips on 2026-12-23.)
- **Refused, with the same advice:** a fragmented MP4 (its length is spread through the file), a file
  with two movie headers, and one with no picture track.
- The size is the larger of the track header's and the sample description's. A file that forges both
  saves at most $0.02 a second at xAI. Accepted.

Rows whose price doesn't follow the source keep today's measuring.

Three rules for every operation on a clip, found on the way:

- `source_video` gains `min_duration_s`, so a client sees the shortest clip a model takes and is refused
  before the vendor is called. It replaces the fal adapter's own minimum.
- A clip may run 0.05 s over `max_duration_s`: one made to last 8 s often holds a frame more.
- A generation used as a source is refused when its stored container isn't one the model takes, before
  anything is reserved. Only the adapter said so before, after the quote.

## Models

| Vendor | Rows |
|---|---|
| fal (19) | FLUX 3 edit; Kling 4.0, 4.0 Flash, O3 Standard, Pro and 4K edit; Gemini Omni Flash 1.1 and 1.2 edit; HappyWan and HappyWan Prime edit and extend; HappyHorse edit; Grok Imagine edit and extend; Muse Video 2 edit and extend; Luma Ray 3.2 reframe; Bria erase |
| xAI (2) | Grok Imagine edit and extend |
| Alibaba (4) | HappyWan and HappyWan Prime edit and extend |
| BFL (1) | FLUX 3 edit |

- A price is per second of source plus per second made, unless the vendor says otherwise. Kling 4.0
  bills "input plus output", and its edit keeps the clip's length, so it is twice the source.
- Reference images go with an edit where the vendor takes them.
- Alibaba's direct API takes a clip only by URL. litegen puts the measured bytes in Alibaba's own
  temporary storage (48 h, that account and model only) and sends the `oss://` address, so it works
  from a laptop too.

Not carried, and why:

- Wan 3.0 edits and extensions: asked for only in the prompt's words, and nothing says how long the
  result is.
- HappyHorse 1.0 and Wan 2.7 edit on Alibaba itself: both go offline on 2027-03-01.
- MiniMax H3 Max reframe: "generated overlap seconds are also billable", with no window size given.
- MiniMax relight (needs a rendered light sphere) and Omni Flash's upscaler (litegen has no task for it).
- Reference videos and audio, and changing an edit's length (Kling, Luma).

## Tests

- Pricing: each new fact, the adding effect, and which rows are priced by their source.
- Measuring: honest clips, each forged header, a trimmed clip, a fragmented one, two movie headers, no
  picture.
- API: quote = charge for a clip sent as base64, an upload and a generation (a URL takes the same path
  after its download, which tests can't make from a loopback address); every refusal at the quote as at
  the submit; a row not priced by its source is quoted without reading it; the operator's file hook is
  asked at the quote too.
- Measuring, by hand on 2026-12-23: 16 files made with ffmpeg, quoted by a running server, against
  `ffprobe`.
- Each adapter: the request it sends, against the vendor's published schema. Conformance facts for every
  price (each vendor's own worked example) and bound.
- No live run: the user asked for none.

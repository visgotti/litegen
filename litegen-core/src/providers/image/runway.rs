use async_trait::async_trait;
use reqwest::{Client, Method};
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::capabilities::ModelSchema;
use crate::providers::auth::AuthSpec;
use crate::providers::key_check::Question;
use crate::providers::vendor_api::VendorApi;
use crate::providers::vendor_call::{job_id, send, with_json, Answer, Call, Refusal, Refused};
use crate::providers::{
    BaseGenerationRequest, CancelOutcome, Failure, GenerationOutput, ImageExtras, ImageProvider, KeyCheck, Made, ProviderError, ProviderInstanceConfig,
};
use crate::proxy::materializer::{MaterializedRefForm, MaterializedRequest};

/// Runway's free question about a key: its organization.
/// @see <https://docs.dev.runwayml.com/openapi.json> (2026-12-23) — `GET /v1/organization`: "Get usage tier and credit balance
///   information about the organization associated with the API key used to make the request."
/// @see <https://docs.dev.runwayml.com/errors/errors.md> (2026-12-23) — "401 | The provided API key is not valid.", which a
///   made-up key got (2026-12-23)
pub(crate) const KEY_QUESTION: Question =
    Question::get("Runway", "/organization", |a| a.body["creditBalance"].as_f64().is_some_and(|credits| credits <= 0.0).then(|| a.no_credit()))
        .with(|request| request.header("X-Runway-Version", RUNWAY_VERSION));

/// Runway image generation provider: Runway's Gen-4 image models, the
/// third-party models Runway resells on the same endpoint ([`RESOLD`]: GPT
/// Image, Gemini and Nano Banana, Seedream, Grok Imagine, Bria FIBO, Ideogram,
/// Muse, Krea, MiniMax), each sent its own branch of the request union, and
/// its one-image tools on endpoints of their own ([`TOOLS`]: an upscaler and a
/// vectorizer).
///
/// Shares the Runway developer API host (`api.dev.runwayml.com/v1`), Bearer auth,
/// and mandatory `X-Runway-Version` header with the Runway video provider.
/// Asynchronous: `POST /text_to_image` returns a task id; poll `GET /tasks/{id}`
/// until `SUCCEEDED`, then download the first `output` URL.
///
/// @see <https://docs.dev.runwayml.com/guides/using-the-api/> — text_to_image
///   Verbatim: "curl -X POST https://api.dev.runwayml.com/v1/text_to_image"
///   Verbatim: "\"promptText\": \"@EiffelTower painted in the style of @StarryNight\", \"model\": \"gen4_image\", \"ratio\": \"1920:1080\","
///   Verbatim: "-H \"Authorization: Bearer $RUNWAYML_API_SECRET\" -H \"X-Runway-Version: 2024-11-06\""
pub struct RunwayImageProvider {
    api: VendorApi,
    /// Result downloads: no redirects, so a URL that passed the public-address
    /// check cannot bounce into a private one.
    asset_client: Client,
    /// Whether a result URL must resolve to a public address. Only the tests,
    /// whose mock vendor runs on loopback, turn it off.
    pub(crate) public_assets_only: bool,
}

/// The API version every Runway request names (`X-Runway-Version`).
pub(crate) const RUNWAY_VERSION: &str = "2024-11-06";

/// What litegen itself sends to `POST /text_to_image`; `extra` cannot replace it.
const OWNED_FIELDS: &[&str] = &["promptText", "model", "ratio", "seed", "referenceImages"];

/// What litegen sends a resold model's branch; `extra` cannot replace it.
/// `outputCount` is litegen's too: one image a call, never a caller's count.
const RESOLD_OWNED_FIELDS: &[&str] =
    &["promptText", "negativePromptText", "model", "ratio", "seed", "referenceImages", "quality", "background", "outputFormat", "maskUri", "outputCount"];

/// One size a resold model takes: (litegen `aspect_ratio`, `resolution` tier,
/// or "" for a model with one tier, Runway `ratio`).
type Size = (&'static str, &'static str, &'static str);

/// A third-party image model Runway sells on `POST /v1/text_to_image`: its
/// branch of the request union, read 2026-11-10 and again 2026-12-23. Prices,
/// prompt limits and reference caps are on its catalog row.
/// @see <https://docs.dev.runwayml.com/openapi.json> (2026-12-23)
pub(crate) struct Resold {
    /// Runway's `model`, and the catalog id's suffix.
    wire: &'static str,
    /// Its `ratio` sizes by aspect and tier: each size of the branch's enum
    /// takes the named aspect within 4.5% of it and the tier nearest its
    /// pixels (GPT Image: Runway's own 1K / 2K / 4K lists).
    /// `scripts/model-drift/runway-sizes.mjs` writes a new model's table, and
    /// says where one is no longer Runway's.
    /// Empty when the branch's `ratio` is only "auto" (Ideogram Vector).
    sizes: &'static [Size],
    /// Whether `referenceImages[]` items take a `tag`: the GPT Image and
    /// Gemini branches do; the others set `additionalProperties: false`.
    tags: bool,
    /// Fewer images than this take no `ratio`. Bria FIBO Edit: "Choosing a
    /// size requires at least 2 reference images; a single image always keeps
    /// its own framing".
    ratio_min_refs: usize,
    /// `extra` switches that need a reference image: Grok's `edit` and
    /// Ideogram 4.5's `preciseEdit` ("Requires at least one reference image").
    needs_ref: &'static [&'static str],
    /// The sizes a request with reference images takes in place of `sizes`'
    /// own (Ideogram 4.5's widescreen 1K sizes).
    sizes_with_refs: &'static [Size],
    /// The `ratio` sent when neither an aspect nor a tier is asked, on a
    /// branch that needs one and can follow the images (Krea's `auto`).
    auto: Option<&'static str>,
    /// The most images a mask edit takes, the edited one included; 0 for a
    /// branch without `maskUri`.
    mask_images: usize,
}

/// A branch with none of the exceptions above.
const PLAIN: Resold = Resold { wire: "", sizes: &[], tags: false, ratio_min_refs: 0, needs_ref: &[], sizes_with_refs: &[], auto: None, mask_images: 0 };

/// gpt_image_2, gpt_image_2_5_flare, gpt_image_2_5_sunburst, gpt_image_2_6_flare, gpt_image_2_6_sunburst.
const GPT_IMAGE_2_SIZES: &[Size] = &[
    ("1:1", "1K", "1920:1920"),
    ("2:3", "1K", "1280:1920"),
    ("3:2", "1K", "1920:1280"),
    ("3:4", "1K", "1440:1920"),
    ("4:3", "1K", "1920:1440"),
    ("4:5", "1K", "1536:1920"),
    ("5:4", "1K", "1920:1536"),
    ("9:16", "1K", "1088:1920"),
    ("16:9", "1K", "1920:1088"),
    ("21:9", "1K", "2048:880"),
    ("1:1", "2K", "2560:2560"),
    ("2:3", "2K", "1712:2560"),
    ("3:2", "2K", "2560:1712"),
    ("3:4", "2K", "1920:2560"),
    ("4:3", "2K", "2560:1920"),
    ("4:5", "2K", "2048:2560"),
    ("5:4", "2K", "2560:2048"),
    ("9:16", "2K", "1440:2560"),
    ("16:9", "2K", "2560:1440"),
    ("21:9", "2K", "2912:1248"),
    ("1:1", "4K", "2880:2880"),
    ("2:3", "4K", "2336:3504"),
    ("3:2", "4K", "3504:2336"),
    ("3:4", "4K", "2448:3264"),
    ("4:3", "4K", "3264:2448"),
    ("4:5", "4K", "2560:3200"),
    ("5:4", "4K", "3200:2560"),
    ("9:16", "4K", "2160:3840"),
    ("16:9", "4K", "3840:2160"),
    ("21:9", "4K", "3840:1648"),
];

/// gemini_2.5_flash.
const GEMINI_2_5_FLASH_SIZES: &[Size] = &[
    ("1:1", "", "1024:1024"),
    ("2:3", "", "832:1248"),
    ("3:2", "", "1248:832"),
    ("3:4", "", "864:1184"),
    ("4:3", "", "1184:864"),
    ("4:5", "", "896:1152"),
    ("5:4", "", "1152:896"),
    ("9:16", "", "768:1344"),
    ("16:9", "", "1344:768"),
    ("21:9", "", "1536:672"),
];

/// gemini_image3_pro.
const GEMINI_IMAGE3_PRO_SIZES: &[Size] = &[
    ("1:1", "1K", "1024:1024"),
    ("2:3", "1K", "832:1248"),
    ("3:2", "1K", "1248:832"),
    ("3:4", "1K", "864:1184"),
    ("4:3", "1K", "1184:864"),
    ("4:5", "1K", "896:1152"),
    ("5:4", "1K", "1152:896"),
    ("9:16", "1K", "768:1344"),
    ("16:9", "1K", "1344:768"),
    ("21:9", "1K", "1536:672"),
    ("1:1", "2K", "2048:2048"),
    ("2:3", "2K", "1696:2528"),
    ("3:2", "2K", "2528:1696"),
    ("3:4", "2K", "1792:2400"),
    ("4:3", "2K", "2400:1792"),
    ("4:5", "2K", "1856:2304"),
    ("5:4", "2K", "2304:1856"),
    ("9:16", "2K", "1536:2752"),
    ("16:9", "2K", "2752:1536"),
    ("21:9", "2K", "3168:1344"),
    ("1:1", "4K", "4096:4096"),
    ("2:3", "4K", "3392:5056"),
    ("3:2", "4K", "5056:3392"),
    ("3:4", "4K", "3584:4800"),
    ("4:3", "4K", "4800:3584"),
    ("4:5", "4K", "3712:4608"),
    ("5:4", "4K", "4608:3712"),
    ("9:16", "4K", "3072:5504"),
    ("16:9", "4K", "5504:3072"),
    ("21:9", "4K", "6336:2688"),
];

/// gemini_image3.1_flash.
const GEMINI_IMAGE3_1_FLASH_SIZES: &[Size] = &[
    ("1:1", "0.5K", "512:512"),
    ("2:3", "0.5K", "416:624"),
    ("3:2", "0.5K", "624:416"),
    ("3:4", "0.5K", "432:592"),
    ("4:3", "0.5K", "592:432"),
    ("4:5", "0.5K", "448:576"),
    ("5:4", "0.5K", "576:448"),
    ("9:16", "0.5K", "384:672"),
    ("16:9", "0.5K", "672:384"),
    ("21:9", "0.5K", "768:336"),
    ("1:4", "0.5K", "256:1024"),
    ("4:1", "0.5K", "1024:256"),
    ("1:8", "0.5K", "176:1408"),
    ("8:1", "0.5K", "1408:176"),
    ("1:1", "1K", "1024:1024"),
    ("2:3", "1K", "832:1248"),
    ("3:2", "1K", "1248:832"),
    ("3:4", "1K", "864:1184"),
    ("4:3", "1K", "1184:864"),
    ("4:5", "1K", "896:1152"),
    ("5:4", "1K", "1152:896"),
    ("9:16", "1K", "768:1344"),
    ("16:9", "1K", "1344:768"),
    ("21:9", "1K", "1536:672"),
    ("1:4", "1K", "512:2048"),
    ("4:1", "1K", "2048:512"),
    ("1:8", "1K", "352:2816"),
    ("8:1", "1K", "2816:352"),
    ("1:1", "2K", "2048:2048"),
    ("2:3", "2K", "1696:2528"),
    ("3:2", "2K", "2528:1696"),
    ("3:4", "2K", "1792:2400"),
    ("4:3", "2K", "2400:1792"),
    ("4:5", "2K", "1856:2304"),
    ("5:4", "2K", "2304:1856"),
    ("9:16", "2K", "1536:2752"),
    ("16:9", "2K", "2752:1536"),
    ("21:9", "2K", "3168:1344"),
    ("1:4", "2K", "1024:4096"),
    ("4:1", "2K", "4096:1024"),
    ("1:8", "2K", "704:5632"),
    ("8:1", "2K", "5632:704"),
    ("1:1", "4K", "4096:4096"),
    ("2:3", "4K", "3392:5056"),
    ("3:2", "4K", "5056:3392"),
    ("3:4", "4K", "3584:4800"),
    ("4:3", "4K", "4800:3584"),
    ("4:5", "4K", "3712:4608"),
    ("5:4", "4K", "4608:3712"),
    ("9:16", "4K", "3072:5504"),
    ("16:9", "4K", "5504:3072"),
    ("21:9", "4K", "6336:2688"),
    ("1:4", "4K", "2048:8192"),
    ("4:1", "4K", "8192:2048"),
    ("1:8", "4K", "1408:11264"),
    ("8:1", "4K", "11264:1408"),
];

/// gemini_image3.1_flash_lite.
const GEMINI_IMAGE3_1_FLASH_LITE_SIZES: &[Size] = &[
    ("1:1", "", "1024:1024"),
    ("2:3", "", "848:1264"),
    ("3:2", "", "1264:848"),
    ("3:4", "", "896:1200"),
    ("4:3", "", "1200:896"),
    ("4:5", "", "928:1152"),
    ("5:4", "", "1152:928"),
    ("9:16", "", "768:1376"),
    ("16:9", "", "1376:768"),
    ("21:9", "", "1584:672"),
];

/// nano_banana_2.1.
const NANO_BANANA_2_1_SIZES: &[Size] = &[
    ("1:1", "1K", "1024:1024"),
    ("2:3", "1K", "848:1264"),
    ("3:2", "1K", "1264:848"),
    ("3:4", "1K", "896:1200"),
    ("4:3", "1K", "1200:896"),
    ("4:5", "1K", "928:1152"),
    ("5:4", "1K", "1152:928"),
    ("9:16", "1K", "768:1376"),
    ("16:9", "1K", "1376:768"),
    ("21:9", "1K", "1584:672"),
    ("1:4", "1K", "512:2064"),
    ("4:1", "1K", "2064:512"),
    ("1:8", "1K", "352:2928"),
    ("8:1", "1K", "2928:352"),
    ("1:1", "2K", "2048:2048"),
    ("2:3", "2K", "1696:2528"),
    ("3:2", "2K", "2528:1696"),
    ("3:4", "2K", "1792:2400"),
    ("4:3", "2K", "2400:1792"),
    ("4:5", "2K", "1856:2304"),
    ("5:4", "2K", "2304:1856"),
    ("9:16", "2K", "1536:2752"),
    ("16:9", "2K", "2752:1536"),
    ("21:9", "2K", "3168:1344"),
    ("1:4", "2K", "1024:4128"),
    ("4:1", "2K", "4128:1024"),
    ("1:8", "2K", "704:5856"),
    ("8:1", "2K", "5856:704"),
    ("1:1", "4K", "4096:4096"),
    ("2:3", "4K", "3392:5056"),
    ("3:2", "4K", "5056:3392"),
    ("3:4", "4K", "3584:4800"),
    ("4:3", "4K", "4800:3584"),
    ("4:5", "4K", "3712:4608"),
    ("5:4", "4K", "4608:3712"),
    ("9:16", "4K", "3072:5504"),
    ("16:9", "4K", "5504:3072"),
    ("21:9", "4K", "6336:2688"),
    ("1:4", "4K", "2048:8256"),
    ("4:1", "4K", "8256:2048"),
    ("1:8", "4K", "1408:11712"),
    ("8:1", "4K", "11712:1408"),
];

/// nano_banana_3. Its 8K sizes are not offered: a PNG of 67 megapixels runs
/// past the 64 MiB litegen downloads ([`super::fetch_result`]).
const NANO_BANANA_3_SIZES: &[Size] = &[
    ("1:1", "1K", "1024:1024"),
    ("2:3", "1K", "832:1248"),
    ("3:2", "1K", "1248:832"),
    ("3:4", "1K", "864:1152"),
    ("4:3", "1K", "1152:864"),
    ("4:5", "1K", "895:1120"),
    ("5:4", "1K", "1120:895"),
    ("9:16", "1K", "756:1344"),
    ("16:9", "1K", "1344:756"),
    ("21:9", "1K", "1493:640"),
    ("1:4", "1K", "512:2048"),
    ("4:1", "1K", "2048:512"),
    ("1:8", "1K", "352:2816"),
    ("8:1", "1K", "2816:352"),
    ("1:1", "2K", "2048:2048"),
    ("2:3", "2K", "1664:2496"),
    ("3:2", "2K", "2496:1664"),
    ("3:4", "2K", "1752:2336"),
    ("4:3", "2K", "2336:1752"),
    ("4:5", "2K", "1817:2272"),
    ("5:4", "2K", "2272:1817"),
    ("9:16", "2K", "1530:2720"),
    ("16:9", "2K", "2720:1530"),
    ("21:9", "2K", "3061:1312"),
    ("1:4", "2K", "1024:4096"),
    ("4:1", "2K", "4096:1024"),
    ("1:8", "2K", "704:5632"),
    ("8:1", "2K", "5632:704"),
    ("1:1", "4K", "4096:4096"),
    ("2:3", "4K", "3328:4992"),
    ("3:2", "4K", "4992:3328"),
    ("3:4", "4K", "3504:4672"),
    ("4:3", "4K", "4672:3504"),
    ("4:5", "4K", "3634:4544"),
    ("5:4", "4K", "4544:3634"),
    ("9:16", "4K", "3060:5440"),
    ("16:9", "4K", "5440:3060"),
    ("21:9", "4K", "6122:2624"),
    ("1:4", "4K", "2048:8192"),
    ("4:1", "4K", "8192:2048"),
    ("1:8", "4K", "1408:11264"),
    ("8:1", "4K", "11264:1408"),
];

/// muse_image.
const MUSE_IMAGE_SIZES: &[Size] = &[
    ("1:1", "", "1600:1600"),
    ("2:3", "", "1280:1920"),
    ("3:2", "", "1920:1280"),
    ("3:4", "", "1344:1792"),
    ("4:3", "", "1792:1344"),
    ("9:16", "", "1152:2016"),
    ("16:9", "", "2016:1152"),
    ("21:9", "", "2352:1008"),
];

/// muse_image_2.
const MUSE_IMAGE_2_SIZES: &[Size] = &[
    ("1:1", "", "1600:1600"),
    ("2:3", "", "1280:1920"),
    ("3:2", "", "1920:1280"),
    ("3:4", "", "1344:1792"),
    ("4:3", "", "1792:1344"),
    ("4:5", "", "1408:1760"),
    ("5:4", "", "1760:1408"),
    ("9:16", "", "1152:2048"),
    ("16:9", "", "2048:1152"),
    ("21:9", "", "2464:1056"),
    ("9:21", "", "1056:2464"),
];

/// krea_image_3.
const KREA_IMAGE_3_SIZES: &[Size] = &[
    ("1:1", "", "2048:2048"),
    ("2:3", "", "1680:2512"),
    ("3:2", "", "2512:1680"),
    ("3:4", "", "1776:2368"),
    ("4:3", "", "2368:1776"),
    ("4:5", "", "1824:2288"),
    ("5:4", "", "2288:1824"),
    ("9:16", "", "1536:2736"),
    ("16:9", "", "2736:1536"),
    ("21:9", "", "3136:1344"),
];

/// minimax_h3_image.
const MINIMAX_H3_IMAGE_SIZES: &[Size] = &[
    ("1:1", "1K", "1024:1024"),
    ("2:3", "1K", "832:1248"),
    ("3:2", "1K", "1248:832"),
    ("3:4", "1K", "896:1184"),
    ("4:3", "1K", "1184:896"),
    ("4:5", "1K", "928:1152"),
    ("5:4", "1K", "1152:928"),
    ("9:16", "1K", "768:1376"),
    ("16:9", "1K", "1376:768"),
    ("21:9", "1K", "1568:672"),
    ("9:21", "1K", "672:1568"),
    ("2:1", "1K", "1440:736"),
    ("1:2", "1K", "736:1440"),
    ("3:1", "1K", "1760:576"),
    ("1:3", "1K", "576:1760"),
    ("1:1", "2K", "2048:2048"),
    ("2:3", "2K", "1664:2496"),
    ("3:2", "2K", "2496:1664"),
    ("3:4", "2K", "1760:2368"),
    ("4:3", "2K", "2368:1760"),
    ("4:5", "2K", "1824:2304"),
    ("5:4", "2K", "2304:1824"),
    ("9:16", "2K", "1536:2720"),
    ("16:9", "2K", "2720:1536"),
    ("21:9", "2K", "3136:1344"),
    ("9:21", "2K", "1344:3136"),
    ("2:1", "2K", "2912:1440"),
    ("1:2", "2K", "1440:2912"),
    ("3:1", "2K", "3552:1184"),
    ("1:3", "2K", "1184:3552"),
    ("1:1", "4K", "4096:4096"),
    ("2:3", "4K", "3360:5024"),
    ("3:2", "4K", "5024:3360"),
    ("3:4", "4K", "3552:4736"),
    ("4:3", "4K", "4736:3552"),
    ("4:5", "4K", "3648:4576"),
    ("5:4", "4K", "4576:3648"),
    ("9:16", "4K", "3072:5472"),
    ("16:9", "4K", "5472:3072"),
    ("21:9", "4K", "6272:2688"),
    ("9:21", "4K", "2688:6272"),
    ("2:1", "4K", "5792:2912"),
    ("1:2", "4K", "2912:5792"),
    ("3:1", "4K", "7104:2368"),
    ("1:3", "4K", "2368:7104"),
];

/// seedream5.5. Its enum has 4K sizes too, which no page prices: "2 credits
/// per 1K or 1.5K image, 4 credits per 2K image" is the whole list.
const SEEDREAM5_5_SIZES: &[Size] = &[
    ("1:1", "1K", "1024:1024"),
    ("2:3", "1K", "832:1248"),
    ("3:2", "1K", "1248:832"),
    ("3:4", "1K", "864:1152"),
    ("4:3", "1K", "1152:864"),
    ("9:16", "1K", "800:1424"),
    ("16:9", "1K", "1424:800"),
    ("21:9", "1K", "1568:672"),
    ("1:1", "1.5K", "1536:1536"),
    ("2:3", "1.5K", "1248:1872"),
    ("3:2", "1.5K", "1872:1248"),
    ("3:4", "1.5K", "1344:1792"),
    ("4:3", "1.5K", "1792:1344"),
    ("9:16", "1.5K", "1152:2048"),
    ("16:9", "1.5K", "2048:1152"),
    ("21:9", "1.5K", "2352:1008"),
    ("1:1", "2K", "2048:2048"),
    ("2:3", "2K", "1664:2496"),
    ("3:2", "2K", "2496:1664"),
    ("3:4", "2K", "1776:2368"),
    ("4:3", "2K", "2368:1776"),
    ("9:16", "2K", "1584:2816"),
    ("16:9", "2K", "2816:1584"),
    ("21:9", "2K", "3136:1344"),
];

/// seedream5_pro.
const SEEDREAM5_PRO_SIZES: &[Size] = &[
    ("1:1", "1K", "1024:1024"),
    ("2:3", "1K", "864:1296"),
    ("3:2", "1K", "1296:864"),
    ("3:4", "1K", "896:1184"),
    ("4:3", "1K", "1184:896"),
    ("9:16", "1K", "768:1376"),
    ("16:9", "1K", "1376:768"),
    ("1:1", "2K", "2048:2048"),
    ("2:3", "2K", "1664:2496"),
    ("3:2", "2K", "2496:1664"),
    ("3:4", "2K", "1728:2304"),
    ("4:3", "2K", "2304:1728"),
    ("9:16", "2K", "1530:2720"),
    ("16:9", "2K", "2720:1530"),
];

/// seedream5_lite.
const SEEDREAM5_LITE_SIZES: &[Size] = &[
    ("1:1", "2K", "2048:2048"),
    ("2:3", "2K", "1664:2496"),
    ("3:2", "2K", "2496:1664"),
    ("3:4", "2K", "1728:2304"),
    ("4:3", "2K", "2304:1728"),
    ("9:16", "2K", "1600:2848"),
    ("16:9", "2K", "2848:1600"),
    ("21:9", "2K", "3136:1344"),
    ("1:1", "3K", "3072:3072"),
    ("2:3", "3K", "2496:3744"),
    ("3:2", "3K", "3744:2496"),
    ("3:4", "3K", "2592:3456"),
    ("4:3", "3K", "3456:2592"),
    ("9:16", "3K", "2304:4096"),
    ("16:9", "3K", "4096:2304"),
    ("21:9", "3K", "4704:2016"),
];

/// seedream5_flash.
const SEEDREAM5_FLASH_SIZES: &[Size] = &[
    ("1:1", "1K", "1024:1024"),
    ("2:3", "1K", "832:1248"),
    ("3:2", "1K", "1248:832"),
    ("3:4", "1K", "896:1184"),
    ("4:3", "1K", "1184:896"),
    ("9:16", "1K", "768:1376"),
    ("16:9", "1K", "1376:768"),
    ("21:9", "1K", "1568:672"),
    ("1:1", "2K", "2048:2048"),
    ("2:3", "2K", "1664:2496"),
    ("3:2", "2K", "2496:1664"),
    ("3:4", "2K", "1728:2304"),
    ("4:3", "2K", "2304:1728"),
    ("9:16", "2K", "1600:2848"),
    ("16:9", "2K", "2848:1600"),
    ("21:9", "2K", "3136:1344"),
];

/// grok_imagine_image_2.
const GROK_IMAGINE_IMAGE_2_SIZES: &[Size] = &[
    ("1:1", "1K", "1024:1024"),
    ("2:3", "1K", "832:1248"),
    ("3:2", "1K", "1248:832"),
    ("3:4", "1K", "864:1152"),
    ("4:3", "1K", "1152:864"),
    ("9:16", "1K", "720:1280"),
    ("16:9", "1K", "1280:720"),
    ("2:1", "1K", "1408:704"),
    ("1:2", "1K", "704:1408"),
    ("19.5:9", "1K", "1248:576"),
    ("9:19.5", "1K", "576:1248"),
    ("20:9", "1K", "1280:576"),
    ("9:20", "1K", "576:1280"),
    ("1:1", "2K", "2048:2048"),
    ("2:3", "2K", "1664:2496"),
    ("3:2", "2K", "2496:1664"),
    ("3:4", "2K", "1776:2368"),
    ("4:3", "2K", "2368:1776"),
    ("9:16", "2K", "1584:2816"),
    ("16:9", "2K", "2816:1584"),
    ("2:1", "2K", "2912:1456"),
    ("1:2", "2K", "1456:2912"),
    ("19.5:9", "2K", "2912:1344"),
    ("9:19.5", "2K", "1344:2912"),
    ("20:9", "2K", "3200:1440"),
    ("9:20", "2K", "1440:3200"),
];

/// bria_fibo_1_5.
const BRIA_FIBO_1_5_SIZES: &[Size] = &[
    ("1:1", "1K", "1024:1024"),
    ("2:3", "1K", "768:1152"),
    ("3:2", "1K", "1152:768"),
    ("3:4", "1K", "768:1024"),
    ("4:3", "1K", "1024:768"),
    ("4:5", "1K", "768:960"),
    ("5:4", "1K", "960:768"),
    ("9:16", "1K", "576:1024"),
    ("16:9", "1K", "1024:576"),
    ("1:1", "2K", "2048:2048"),
    ("2:3", "2K", "1536:2304"),
    ("3:2", "2K", "2304:1536"),
    ("3:4", "2K", "1536:2048"),
    ("4:3", "2K", "2048:1536"),
    ("4:5", "2K", "1536:1920"),
    ("5:4", "2K", "1920:1536"),
    ("9:16", "2K", "1152:2048"),
    ("16:9", "2K", "2048:1152"),
];

/// bria_fibo_edit_1_5.
const BRIA_FIBO_EDIT_1_5_SIZES: &[Size] = &[
    ("1:1", "", "1024:1024"),
    ("2:3", "", "768:1152"),
    ("3:2", "", "1152:768"),
    ("3:4", "", "768:1024"),
    ("4:3", "", "1024:768"),
    ("4:5", "", "768:960"),
    ("5:4", "", "960:768"),
    ("9:16", "", "576:1024"),
    ("16:9", "", "1024:576"),
];

/// ideogram_4_0.
const IDEOGRAM_4_0_SIZES: &[Size] = &[
    ("1:1", "", "2048:2048"),
    ("2:3", "", "1664:2496"),
    ("3:2", "", "2496:1664"),
    ("3:4", "", "1728:2304"),
    ("4:3", "", "2304:1728"),
    ("9:16", "", "1440:2560"),
    ("16:9", "", "2560:1440"),
    ("12:5", "", "3072:1280"),
    ("5:12", "", "1280:3072"),
];

/// ideogram_4_5.
const IDEOGRAM_4_5_SIZES: &[Size] = &[
    ("1:1", "1K", "1024:1024"),
    ("2:3", "1K", "832:1248"),
    ("3:2", "1K", "1248:832"),
    ("3:4", "1K", "864:1152"),
    ("4:3", "1K", "1152:864"),
    ("4:5", "1K", "896:1120"),
    ("5:4", "1K", "1120:896"),
    ("9:16", "1K", "720:1280"),
    ("16:9", "1K", "1280:720"),
    ("2:1", "1K", "1440:720"),
    ("1:2", "1K", "720:1440"),
    ("1:1", "2K", "2048:2048"),
    ("2:3", "2K", "1664:2496"),
    ("3:2", "2K", "2496:1664"),
    ("3:4", "2K", "1728:2304"),
    ("4:3", "2K", "2304:1728"),
    ("4:5", "2K", "1792:2240"),
    ("5:4", "2K", "2240:1792"),
    ("9:16", "2K", "1440:2560"),
    ("16:9", "2K", "2560:1440"),
    ("2:1", "2K", "2880:1440"),
    ("1:2", "2K", "1440:2880"),
];

/// ideogram_4_5 with reference images: "widescreen 1K sizes are `1024:576`,
/// `576:1024`, `1408:704`, `704:1408` instead of `1280:720`, `720:1280`,
/// `1440:720`, `720:1440`".
/// @see <https://docs.dev.runwayml.com/openapi.json> (2026-12-23)
const IDEOGRAM_4_5_REFERENCE_SIZES: &[Size] = &[("9:16", "1K", "576:1024"), ("16:9", "1K", "1024:576"), ("2:1", "1K", "1408:704"), ("1:2", "1K", "704:1408")];

/// Every resold image model litegen carries (models/runway.yaml). Not
/// carried: recraft_v4_1_flash, recraft_v4_1_vector and ideogram_4_6, which
/// Runway has not announced (none is on its models or pricing page), and the
/// `…_layers` models, whose layers have no place in an image answer.
/// @see <https://docs.dev.runwayml.com/guides/models.md> (2026-12-23)
/// @see <https://docs.dev.runwayml.com/guides/pricing.md> (2026-12-23)
const RESOLD: &[Resold] = &[
    Resold { wire: "gpt_image_2", sizes: GPT_IMAGE_2_SIZES, tags: true, ..PLAIN },
    Resold { wire: "gpt_image_2_5_flare", sizes: GPT_IMAGE_2_SIZES, tags: true, ..PLAIN },
    Resold { wire: "gpt_image_2_5_sunburst", sizes: GPT_IMAGE_2_SIZES, tags: true, ..PLAIN },
    Resold { wire: "gpt_image_2_6_flare", sizes: GPT_IMAGE_2_SIZES, tags: true, ..PLAIN },
    Resold { wire: "gpt_image_2_6_sunburst", sizes: GPT_IMAGE_2_SIZES, tags: true, ..PLAIN },
    Resold { wire: "gemini_2.5_flash", sizes: GEMINI_2_5_FLASH_SIZES, tags: true, ..PLAIN },
    Resold { wire: "gemini_image3_pro", sizes: GEMINI_IMAGE3_PRO_SIZES, tags: true, ..PLAIN },
    Resold { wire: "gemini_image3.1_flash", sizes: GEMINI_IMAGE3_1_FLASH_SIZES, tags: true, ..PLAIN },
    Resold { wire: "gemini_image3.1_flash_lite", sizes: GEMINI_IMAGE3_1_FLASH_LITE_SIZES, tags: true, ..PLAIN },
    Resold { wire: "nano_banana_2.1", sizes: NANO_BANANA_2_1_SIZES, tags: true, ..PLAIN },
    // "Send exactly one reference image and a mask the same size as it".
    Resold { wire: "nano_banana_3", sizes: NANO_BANANA_3_SIZES, tags: true, mask_images: 1, ..PLAIN },
    Resold { wire: "muse_image", sizes: MUSE_IMAGE_SIZES, ..PLAIN },
    Resold { wire: "muse_image_2", sizes: MUSE_IMAGE_2_SIZES, tags: true, ..PLAIN },
    // "`auto` picks the supported ratio closest to the first reference image, or `2048:2048` without reference images."
    Resold { wire: "krea_image_3", sizes: KREA_IMAGE_3_SIZES, auto: Some("auto"), ..PLAIN },
    Resold { wire: "minimax_h3_image", sizes: MINIMAX_H3_IMAGE_SIZES, ..PLAIN },
    Resold { wire: "seedream5.5", sizes: SEEDREAM5_5_SIZES, ..PLAIN },
    Resold { wire: "seedream5_pro", sizes: SEEDREAM5_PRO_SIZES, ..PLAIN },
    Resold { wire: "seedream5_lite", sizes: SEEDREAM5_LITE_SIZES, ..PLAIN },
    Resold { wire: "seedream5_flash", sizes: SEEDREAM5_FLASH_SIZES, ..PLAIN },
    Resold { wire: "grok_imagine_image_2", sizes: GROK_IMAGINE_IMAGE_2_SIZES, needs_ref: &["edit"], ..PLAIN },
    Resold { wire: "bria_fibo_1_5", sizes: BRIA_FIBO_1_5_SIZES, ..PLAIN },
    Resold { wire: "bria_fibo_edit_1_5", sizes: BRIA_FIBO_EDIT_1_5_SIZES, ratio_min_refs: 2, ..PLAIN },
    Resold { wire: "ideogram_4_0", sizes: IDEOGRAM_4_0_SIZES, ..PLAIN },
    Resold {
        wire: "ideogram_4_5",
        sizes: IDEOGRAM_4_5_SIZES,
        needs_ref: &["preciseEdit"],
        sizes_with_refs: IDEOGRAM_4_5_REFERENCE_SIZES,
        mask_images: 4,
        ..PLAIN
    },
    Resold { wire: "ideogram_vector", ..PLAIN },
];

/// A model that makes a new version of one image on an endpoint of its own:
/// `imageUri` and, where it takes one, a target size. No prompt.
/// @see <https://docs.dev.runwayml.com/openapi.json> (2026-12-23)
struct Tool {
    /// The catalog id's suffix.
    id: &'static str,
    /// Runway's `model`.
    wire: &'static str,
    endpoint: &'static str,
    /// `resolution` values, (litegen tier, Runway value); empty without one.
    resolution: &'static [(&'static str, &'static str)],
}

/// What litegen sends a [`Tool`]; `extra` cannot replace it.
const TOOL_OWNED_FIELDS: &[&str] = &["model", "imageUri", "resolution"];

/// Every one-image tool litegen carries. Not carried:
/// magnific_precision_upscaler_v2, priced by the size it makes ("25 credits
/// per image, or 150 credits when output exceeds 4096px"), which a request
/// doesn't say, and nano_banana_3_upscale's 8K (see [`NANO_BANANA_3_SIZES`]).
/// @see <https://docs.dev.runwayml.com/guides/pricing.md> (2026-12-23)
const TOOLS: &[Tool] = &[
    // POST /v1/image_upscale: "`resolution` sets the output size: `2k` (the default), `4k`, or `8k`."
    Tool { id: "nano_banana_3_upscale", wire: "nano_banana_3_upscale", endpoint: "image_upscale", resolution: &[("2K", "2k"), ("4K", "4k")] },
    // POST /v1/image_to_vector: "The source image to convert to SVG."
    Tool { id: "ideogram_vectorize", wire: "ideogram_vector", endpoint: "image_to_vector", resolution: &[] },
];

/// Which request a catalog id takes.
enum Native {
    /// Runway's own Gen-4 image models.
    Gen4(&'static str),
    /// A resold model's branch.
    Resold(&'static Resold),
    /// A one-image tool on its own endpoint.
    Tool(&'static Tool),
}

/// Whether a request's `extra` turns a switch on.
fn switched_on(extras: &ImageExtras, key: &str) -> bool {
    extras.extra.as_ref().and_then(|e| e.get(key)) == Some(&Value::Bool(true))
}

/// The `ratio` of a Gen-4 image, 16:9 when no shape is asked. `gen4_image` and
/// `gen4_image_turbo` share these on `POST /v1/text_to_image`, which has no
/// 3:2 or 2:3; another shape is refused, never made as the nearest.
/// @see <https://docs.dev.runwayml.com/openapi.json>
fn gen4_ratio(model: &ModelSchema, extras: &ImageExtras) -> Result<&'static str, ProviderError> {
    Ok(match extras.aspect_ratio.as_deref() {
        None | Some("16:9") => "1920:1080",
        Some("9:16") => "1080:1920",
        Some("1:1") => "1024:1024",
        Some("4:3") => "1440:1080",
        Some("3:4") => "1080:1440",
        Some("21:9") => "2112:912",
        Some(other) => return Err(ProviderError::InvalidRequest(format!("{} makes no {other} image", model.id))),
    })
}

/// The longest data URI Runway takes: `"maxLength": 5242880` ("to fit an
/// image within the 5MB limit, the binary file must be 3.3MB or less").
/// @see <https://docs.dev.runwayml.com/assets/inputs.md> (2026-10-30)
const MAX_DATA_URI_CHARS: usize = 5_242_880;

/// A reference as Runway takes it, for both the image and the video
/// adapter: a URL, or a data URI of a JPEG, PNG or WebP within
/// [`MAX_DATA_URI_CHARS`] ("Data URIs are accepted in any field where a URL is
/// accepted"; "GIF images are not supported"). Anything else is refused
/// before any call.
/// @see <https://docs.dev.runwayml.com/assets/inputs.md> (2026-10-30)
pub(crate) fn runway_uri(form: &MaterializedRefForm) -> Result<String, ProviderError> {
    let uri = form.to_url();
    if form.is_link() {
        return Ok(uri);
    }
    let kind = form.image_type();
    if !matches!(kind, Some("image/jpeg" | "image/png" | "image/webp")) {
        return Err(ProviderError::InvalidRequest(format!("runway takes a JPEG, PNG or WebP reference, not {}", kind.unwrap_or("an untyped one"))));
    }
    if uri.len() > MAX_DATA_URI_CHARS {
        return Err(ProviderError::InvalidRequest(format!(
            "runway takes a reference of at most {MAX_DATA_URI_CHARS} characters as a data URI (3.3 MB of image); this one is {}",
            uri.len()
        )));
    }
    Ok(uri)
}

/// What Runway says was wrong: its `error`, with each of its `issues`
/// ("Field-level validation issues when the request failed Zod body/query
/// validation") as `field: message`.
/// @see <https://docs.dev.runwayml.com/openapi.json> (2026-12-23) — every endpoint's 400
fn runway_error(body: &Value) -> Option<String> {
    let error = body["error"].as_str().or_else(|| body["message"].as_str());
    let issues: Vec<String> = body["issues"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|issue| {
            let message = issue["message"].as_str()?;
            let path: Vec<String> = issue["path"].as_array().into_iter().flatten().map(|p| p.as_str().map_or_else(|| p.to_string(), str::to_string)).collect();
            Some(if path.is_empty() { message.to_string() } else { format!("{}: {message}", path.join(".")) })
        })
        .collect();
    match (error, issues.is_empty()) {
        (Some(error), true) => Some(error.to_string()),
        (Some(error), false) => Some(format!("{error} ({})", issues.join("; "))),
        (None, false) => Some(issues.join("; ")),
        (None, true) => None,
    }
}

/// Send a task submit, its headers, key and body already set, and read the id
/// Runway gave the task: every Runway adapter's submit goes through here.
/// Runway says which refusals may be sent again: a 429 ("If the client makes
/// too many requests … | Yes") and a 5xx ("Runway is shedding load | Yes").
/// @see <https://docs.dev.runwayml.com/errors/errors.md> (2026-12-23)
pub(crate) async fn submit_task(request: reqwest::RequestBuilder) -> Result<String, ProviderError> {
    let in_runways_words = |answer: &Answer| {
        let why = runway_error(answer.json.as_ref()?).filter(|_| !answer.status.is_success())?;
        Some(Refusal { why, refused: Refused::by(answer.status) })
    };
    let task = send(request, "Runway", Call::Billed).await?.json_unless(in_runways_words)?;
    job_id(&task, "/id", "Runway")
}

/// What Runway made of a `task` that ended without a result, and bills. Of one
/// it failed it says so: "Unlike other failures, credits are not refunded for
/// `SAFETY.INPUT.*` failures." Of a cancelled one it says nothing.
/// @see <https://docs.dev.runwayml.com/errors/task-failures/> (2026-12-26)
pub(crate) fn made_of(task: &Value) -> Made {
    let refunded = task["status"] == "FAILED" && !task["failureCode"].as_str().is_some_and(|code| code.starts_with("SAFETY.INPUT"));
    if refunded {
        Made::Nothing
    } else {
        Made::Maybe
    }
}

/// Cancel a task that has not finished: `read` is its GET and `delete` its
/// DELETE (`/v1/tasks/{id}`), headers and key set. The same DELETE deletes a
/// finished task — refunding nothing and dropping its output — so the task's
/// status is read first and a finished one is left alone. One that still waited
/// then may have begun by the time it is deleted, and neither the DELETE's
/// answer nor Runway's documents say what it costs: so it counts as begun.
///
/// @see <https://docs.dev.runwayml.com/openapi.json> (2026-12-23) — `DELETE /v1/tasks/{id}`, "Cancel or
/// delete a task": "Tasks that are running, pending, or throttled can be canceled by invoking this
/// method. Invoking this method for other tasks will delete them." 204 on success; 404 for a task
/// already deleted or aborted.
pub(crate) async fn cancel_task(read: reqwest::RequestBuilder, delete: reqwest::RequestBuilder) -> Result<CancelOutcome, ProviderError> {
    let task = super::ask(read, "Runway").await?;
    if task.status == reqwest::StatusCode::NOT_FOUND {
        return Ok(CancelOutcome::NotFound);
    }
    if task.json.is_some_and(|task| matches!(task["status"].as_str(), Some("SUCCEEDED" | "FAILED" | "CANCELLED"))) {
        return Ok(CancelOutcome::AlreadyFinished);
    }
    let deleted = super::ask(delete, "Runway").await?;
    match deleted.status {
        status if status.is_success() => Ok(CancelOutcome::Requested),
        reqwest::StatusCode::NOT_FOUND => Ok(CancelOutcome::NotFound),
        _ => Err(deleted.failed()),
    }
}

impl RunwayImageProvider {
    pub fn new() -> Self {
        Self {
            api: VendorApi::new("runway", "https://api.dev.runwayml.com/v1", AuthSpec::bearer(), super::LONGEST_CALL),
            asset_client: super::download_client(),
            public_assets_only: true,
        }
    }

    /// The Runway model for a litegen id; `None` for an id with no arm, which
    /// is refused rather than billed as another model (L13).
    fn resolve_model(model_id: &str) -> Option<Native> {
        match model_id.strip_prefix("runway/").unwrap_or(model_id) {
            "gen4_image_turbo" | "gen4-image-turbo" => Some(Native::Gen4("gen4_image_turbo")),
            "gen4_image" | "gen4-image" => Some(Native::Gen4("gen4_image")),
            id => RESOLD.iter().find(|r| r.wire == id).map(Native::Resold).or_else(|| TOOLS.iter().find(|t| t.id == id).map(Native::Tool)),
        }
    }

    /// The body of a Gen-4 image request.
    fn gen4_body(
        &self,
        native: &'static str,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
    ) -> Result<Value, ProviderError> {
        let mut body = json!({
            "promptText": base.prompt,
            "model": self.api.wire_model(&model.id, native),
            "ratio": gen4_ratio(model, extras)?,
        });
        if let Some(seed) = base.seed {
            body["seed"] = Value::Number(seed.into());
        }

        // Reference images: {uri, tag}. uri may be a URL or a data URI of the
        // image's own type.
        let mut refs: Vec<Value> = Vec::new();
        for (i, r) in materialized.refs.iter().enumerate() {
            let tag = if r.role.is_empty() || r.role == "init" { format!("ref{i}") } else { r.role.clone() };
            refs.push(json!({ "uri": runway_uri(&r.form)?, "tag": tag }));
        }
        if !refs.is_empty() {
            body["referenceImages"] = Value::Array(refs);
        }

        if let Some(obj) = body.as_object_mut() {
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |k| OWNED_FIELDS.contains(&k)) {
                obj.insert(k.clone(), v.clone());
            }
        }
        Ok(body)
    }

    /// Whether an edit keeps its image's size, so its branch takes no
    /// `ratio`: under a mask, or Ideogram's `preciseEdit` ("Not available with
    /// `maskUri` or `preciseEdit`"; Nano Banana 3: "Leave out `ratio`: a mask
    /// edit keeps the shape of the image").
    fn keeps_size(r: &Resold, extras: &ImageExtras, masked: bool) -> bool {
        r.mask_images > 0 && (masked || switched_on(extras, "preciseEdit"))
    }

    /// A resold model's `ratio`: the size at the asked (else the row's
    /// default) aspect and tier, for a request of `images` reference images.
    /// With neither asked, a branch that can follow the images is told to
    /// ([`Resold::auto`]), and a row with no default aspect (its branch's
    /// `ratio` is optional) sends none: an edit then keeps its image's size.
    /// A tier alone is 1:1; an aspect alone is at the row's default tier, else
    /// the lowest. `None` for a branch whose `ratio` is only "auto".
    fn resold_ratio(r: &Resold, model: &ModelSchema, extras: &ImageExtras, images: usize) -> Result<Option<&'static str>, ProviderError> {
        use crate::capabilities::schema::ParamSpec;
        if r.sizes.is_empty() {
            return Ok(None);
        }
        let asked = extras.aspect_ratio.is_some() || extras.resolution.is_some();
        if !asked && r.auto.is_some() {
            return Ok(r.auto);
        }
        let default = |param: &str| match model.params.get(param) {
            Some(ParamSpec::AspectRatio(a)) => a.default.clone(),
            Some(ParamSpec::String(s)) => s.default.clone(),
            _ => None,
        };
        let default_aspect = default("aspect_ratio");
        if !asked && default_aspect.is_none() {
            return Ok(None);
        }
        let aspect = extras.aspect_ratio.clone().or(default_aspect).unwrap_or_else(|| "1:1".to_string());
        let tier = extras.resolution.clone().or_else(|| default("resolution")).unwrap_or_else(|| r.sizes[0].1.to_string());
        let with_refs = if images > 0 { r.sizes_with_refs } else { &[] };
        with_refs
            .iter()
            .chain(r.sizes)
            .find(|(a, t, _)| *a == aspect && *t == tier)
            .map(|size| Some(size.2))
            .ok_or_else(|| ProviderError::InvalidRequest(format!("{} has no {aspect} size at {tier:?}", model.id)))
    }

    /// The body of a resold model's branch: exactly its own fields.
    fn resold_body(
        &self,
        r: &Resold,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
    ) -> Result<Value, ProviderError> {
        let mut images = Vec::new();
        let mut mask = None;
        for rf in &materialized.refs {
            let uri = runway_uri(&rf.form)?;
            if rf.role == "mask" {
                // Ideogram 4.5 `maskUri`: "A black-and-white mask the same size
                // as the first reference image" (converted to black-edits by
                // the materializer, the row's convention).
                mask = Some(uri);
            } else if r.tags {
                images.push(json!({ "uri": uri, "tag": format!("ref{}", images.len()) }));
            } else {
                images.push(json!({ "uri": uri }));
            }
        }
        // The preflight refused a ratio the branch has no size for, or takes
        // none with.
        let ratio = if Self::keeps_size(r, extras, mask.is_some()) { None } else { Self::resold_ratio(r, model, extras, images.len()).unwrap_or(None) };
        // Ideogram 4.5's own default depends on the request ("`medium` when
        // generating from reference images and `high` otherwise, including
        // `preciseEdit`"): name the one the row prices, so a mask edit, which
        // that sentence doesn't place, is made at the price charged.
        let quality = extras.quality.clone().or_else(|| {
            let from_references = !images.is_empty() && !switched_on(extras, "preciseEdit");
            (r.wire == "ideogram_4_5").then(|| if from_references { "medium" } else { "high" }.to_string())
        });

        // `extra` first, so nothing below can be replaced by it.
        let mut body = json!({});
        for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |k| RESOLD_OWNED_FIELDS.contains(&k)) {
            body[k] = v.clone();
        }
        body["promptText"] = Value::String(base.prompt.clone());
        body["model"] = Value::String(self.api.wire_model(&model.id, r.wire).to_string());
        if let Some(ratio) = ratio {
            body["ratio"] = Value::String(ratio.to_string());
        }
        if let Some(seed) = base.seed {
            body["seed"] = Value::Number(seed.into());
        }
        // Each reaches only a branch whose row declares it (the validator).
        let negative = base.negative_prompt.clone().filter(|n| !n.is_empty());
        for (field, value) in
            [("quality", &quality), ("background", &extras.background), ("outputFormat", &extras.output_format), ("negativePromptText", &negative)]
        {
            if let Some(v) = value {
                body[field] = Value::String(v.clone());
            }
        }
        if !images.is_empty() {
            body["referenceImages"] = Value::Array(images);
        }
        if let Some(mask) = mask {
            body["maskUri"] = Value::String(mask);
        }
        Ok(body)
    }

    /// The body of a one-image tool's request: the image, and the size to make
    /// it (the row's default when none is asked).
    fn tool_body(&self, t: &Tool, model: &ModelSchema, extras: &ImageExtras, materialized: &MaterializedRequest) -> Result<Value, ProviderError> {
        let image = materialized.refs.first().map(|r| runway_uri(&r.form)).transpose()?;
        let mut body = json!({});
        for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |k| TOOL_OWNED_FIELDS.contains(&k)) {
            body[k] = v.clone();
        }
        body["model"] = Value::String(self.api.wire_model(&model.id, t.wire).to_string());
        body["imageUri"] = Value::String(image.ok_or_else(|| ProviderError::InvalidRequest(format!("{} needs an image", model.id)))?);
        let tier = extras.resolution.as_deref().or(model.string_default("resolution"));
        if let Some((_, wire)) = t.resolution.iter().find(|(name, _)| Some(*name) == tier) {
            body["resolution"] = Value::String(wire.to_string());
        }
        Ok(body)
    }

    /// A call to Runway's API, which wants its version on each.
    fn request(&self, method: Method, path: &str) -> Result<reqwest::RequestBuilder, ProviderError> {
        Ok(self.api.request(method, path)?.header("X-Runway-Version", RUNWAY_VERSION))
    }

    /// Ask about a task: its answer once it has succeeded.
    async fn look(&self, id: &str) -> Result<Option<Value>, ProviderError> {
        let task = super::ask(self.request(Method::GET, &format!("tasks/{id}"))?, "Runway").await?.json()?;
        match task["status"].as_str() {
            Some("SUCCEEDED") => Ok(Some(task)),
            Some("PENDING" | "THROTTLED" | "RUNNING") => Ok(None),
            Some("FAILED" | "CANCELLED") => {
                let why = task["failure"].as_str().or_else(|| task["error"].as_str()).unwrap_or("Unknown error");
                Err(super::failed(Failure::new(format!("Runway task failed: {why}"), made_of(&task)), &task))
            }
            other => Err(super::unknown_state("runway", other)),
        }
    }
}

impl Default for RunwayImageProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl RunwayImageProvider {
    /// A finished job's result, as `generate` returns it: its image
    /// downloaded, with the vendor's ids.
    async fn finish(&self, id: &str, task: Value) -> Result<GenerationOutput, super::NoImage> {
        let url = task["output"][0].as_str().or(task["output"].as_str()).ok_or_else(|| super::failed("Runway task output missing image URL", &task))?;
        let bytes = super::fetch_result(&self.asset_client, url, self.public_assets_only, "runway image").await?;
        // The resold models answer PNG, JPEG, WebP or (Ideogram Vector) SVG.
        let metadata = HashMap::from([("task_id".to_string(), json!(id)), ("url".to_string(), json!(url))]);
        Ok(super::output(bytes, "image/png", metadata))
    }
}

#[async_trait]
impl ImageProvider for RunwayImageProvider {
    fn name(&self) -> &str {
        "runway"
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        self.api.configure(config);
    }

    fn is_configured(&self) -> bool {
        self.api.is_configured()
    }

    /// What a model Runway resells can't take, refused before anything is
    /// quoted, reserved or sent; `generate` asks it first: a switch that
    /// edits (`edit`, `preciseEdit`) needs a reference image; Ideogram 4.5's
    /// "`very_low` requires reference images and is not available with
    /// `preciseEdit`"; a mask takes `mask_images` images at most (Ideogram:
    /// "Supports up to 3 additional reference images"; Nano Banana 3: "exactly
    /// one reference image"); an edit that keeps its image's size takes no
    /// ratio; Ideogram's `contextWindow` is "auto (requires maskUri)"; a ratio
    /// the branch has a size for at the tier; a branch that keeps a single
    /// image's framing takes a ratio only with `ratio_min_refs` images. The
    /// images are the request's, a mask aside.
    fn preflight(&self, model: &ModelSchema, _base: &BaseGenerationRequest, extras: &ImageExtras, roles: &[&str]) -> Result<(), ProviderError> {
        let Some(Native::Resold(r)) = Self::resolve_model(&model.id) else { return Ok(()) };
        let images = roles.iter().filter(|role| **role != "mask").count();
        let masked = images < roles.len();
        if let Some(key) = r.needs_ref.iter().find(|k| switched_on(extras, k)).filter(|_| images == 0) {
            return Err(ProviderError::InvalidRequest(format!("{}: `{key}` needs a reference image", model.id)));
        }
        if extras.quality.as_deref() == Some("very_low") && (images == 0 || switched_on(extras, "preciseEdit")) {
            return Err(ProviderError::InvalidRequest(format!("{}: quality very_low needs a reference image and no preciseEdit", model.id)));
        }
        if masked && images > r.mask_images {
            return Err(ProviderError::InvalidRequest(format!(
                "{}: takes at most {} image{} beside a mask",
                model.id,
                r.mask_images,
                if r.mask_images == 1 { "" } else { "s" }
            )));
        }
        if !masked && extras.extra.as_ref().is_some_and(|e| e["contextWindow"] == "auto") {
            return Err(ProviderError::InvalidRequest(format!("{}: `contextWindow: auto` needs a mask", model.id)));
        }
        if Self::keeps_size(r, extras, masked) {
            if extras.aspect_ratio.is_some() || extras.resolution.is_some() {
                return Err(ProviderError::InvalidRequest(format!("{}: this edit keeps its image's size: send no aspect_ratio or resolution", model.id)));
            }
            return Ok(());
        }
        if Self::resold_ratio(r, model, extras, images)?.is_some() && images < r.ratio_min_refs {
            return Err(ProviderError::InvalidRequest(format!(
                "{} keeps a single image's framing: an aspect_ratio needs at least {} images",
                model.id, r.ratio_min_refs
            )));
        }
        Ok(())
    }

    /// Submit `POST /text_to_image`, poll the task, fetch the first output.
    ///
    /// @see <https://docs.dev.runwayml.com/guides/using-the-api/> — `promptText`,
    ///   `model`, `ratio`, `referenceImages[]` ({uri, tag}), and `GET /tasks/{id}`.
    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
    ) -> Result<GenerationOutput, ProviderError> {
        // The quote asked the same before anything was reserved.
        let roles = materialized.roles();
        self.preflight(model, base, extras, &roles)?;
        let (endpoint, body) = match Self::resolve_model(&model.id) {
            Some(Native::Gen4(native)) => ("text_to_image", self.gen4_body(native, model, base, extras, materialized)?),
            Some(Native::Resold(r)) => ("text_to_image", self.resold_body(r, model, base, extras, materialized)?),
            Some(Native::Tool(t)) => (t.endpoint, self.tool_body(t, model, extras, materialized)?),
            None => return Err(ProviderError::ModelNotSupported { model: model.id.clone(), provider: "runway".into() }),
        };

        let id = submit_task(with_json(self.request(Method::POST, endpoint)?, body)).await?;
        // Accepted: from here on a failure must not re-send the job (L1).
        extras.vendor_job.record(&id);
        super::wait_for(super::ASK_EVERY, || self.look(&id), |task| self.finish(&id, task)).await
    }

    fn resumable(&self, _model: &ModelSchema) -> bool {
        true
    }

    /// One look at an accepted job, read as `generate` reads it.
    async fn poll_job(&self, _model: &str, job: &str, _resume: Option<&Value>) -> Result<crate::providers::ImageJobPoll, ProviderError> {
        super::look_again(self.look(job), |task| self.finish(job, task)).await
    }

    async fn check_key(&self) -> KeyCheck {
        self.api.check_key(&KEY_QUESTION).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::*;
    use wiremock::matchers::{method, path, path_regex};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    /// L13: every catalog row has its own arm, and an id with none is refused
    /// rather than billed as another model.
    #[test]
    fn every_catalog_row_resolves_and_an_unknown_id_does_not() {
        let catalog = crate::capabilities::CapabilityRegistry::shipped();
        for m in catalog.for_provider("runway").filter(|m| m.media_type == crate::capabilities::MediaType::Image) {
            assert!(RunwayImageProvider::resolve_model(&m.id).is_some(), "{} has no arm", m.id);
        }
        assert!(RunwayImageProvider::resolve_model("runway/not-a-model").is_none());
    }

    fn ref_schema(id: &str) -> crate::capabilities::ModelSchema {
        let r = crate::capabilities::CapabilityRegistry::shipped();
        r.get(id).expect("model").clone()
    }

    fn make_provider(api_base: &str) -> RunwayImageProvider {
        let mut p = RunwayImageProvider::new();
        let mut cfg = ProviderInstanceConfig { api_key: "rw-secret".to_string(), api_base: Some(api_base.to_string()), ..Default::default() };
        cfg.credentials.api_key = Some("rw-secret".to_string());
        p.configure(cfg);
        p.public_assets_only = false;
        p
    }

    fn make_base(prompt: &str, model: &str) -> BaseGenerationRequest {
        BaseGenerationRequest {
            prompt: prompt.to_string(),
            model: model.to_string(),
            n: 1,
            negative_prompt: None,
            seed: None,
            reference_images: vec![],
            strict: true,
            extra: None,
            metadata: None,
        }
    }

    fn make_extras() -> ImageExtras {
        ImageExtras {
            vendor_job: Default::default(),
            size: None,
            resolution: None,
            aspect_ratio: Some("16:9".to_string()),
            quality: None,
            style: None,
            steps: None,
            guidance_scale: None,
            strength: None,
            response_format: "url".to_string(),
            edit: None,
            views: Vec::new(),
            extra: None,
            output_format: None,
            background: None,
            expand: None,
            layout: None,
            mask_prompt: None,
            preserve_unmasked: None,
            feather_px: None,
            palette: None,
            directions: None,
        }
    }

    #[tokio::test]
    async fn generates_gen4_image_via_polling() {
        let server = MockServer::start().await;
        let image_server = MockServer::start().await;
        let image_url = format!("{}/out.png", image_server.uri());

        Mock::given(method("POST"))
            .and(path("/text_to_image"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "task_1" })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path_regex(r"/tasks/task_1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "task_1", "status": "SUCCEEDED", "output": [image_url.clone()]
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"RUNWAYPNG".to_vec()).insert_header("content-type", "image/png"))
            .mount(&image_server)
            .await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("runway/gen4_image");
        let base = make_base("a neon tokyo alley", "runway/gen4_image");
        let extras = make_extras();
        let materialized = MaterializedRequest { refs: vec![] };

        let result = provider.generate(&schema, &base, &extras, &materialized).await;
        // The vendor accepted the job before the poll: the router must never re-send it.
        assert_eq!(extras.vendor_job.get().as_deref(), Some("task_1"));
        assert!(result.is_ok(), "generate failed: {:?}", result.err());
        assert_eq!(result.unwrap().data, b"RUNWAYPNG");

        let received = server.received_requests().await.unwrap();
        let post = received.iter().find(|r| r.method == wiremock::http::Method::POST).unwrap();
        assert_eq!(post.headers.get("authorization").unwrap(), "Bearer rw-secret");
        assert_eq!(post.headers.get("x-runway-version").unwrap(), "2024-11-06");
        let body: Value = serde_json::from_slice(&post.body).unwrap();
        assert_eq!(body["promptText"], "a neon tokyo alley");
        assert_eq!(body["model"], "gen4_image");
        assert_eq!(body["ratio"], "1920:1080");
    }

    /// Every shape a Gen-4 row offers is one of the sixteen `ratio`s Runway's
    /// enum has, and one it doesn't have is refused, never made as another.
    /// @see <https://docs.dev.runwayml.com/openapi.json>
    #[test]
    fn every_gen4_shape_is_one_runway_makes() {
        const RATIOS: [&str; 16] = [
            "1024:1024",
            "1080:1080",
            "1168:880",
            "1360:768",
            "1440:1080",
            "1080:1440",
            "1808:768",
            "1920:1080",
            "1080:1920",
            "2112:912",
            "1280:720",
            "720:1280",
            "720:720",
            "960:720",
            "720:960",
            "1680:720",
        ];
        let asked = |aspect: Option<&str>| ImageExtras { size: None, aspect_ratio: aspect.map(str::to_string), ..make_extras() };
        for id in ["runway/gen4_image", "runway/gen4_image_turbo"] {
            let row = ref_schema(id);
            let Some(crate::capabilities::schema::ParamSpec::AspectRatio(aspects)) = row.params.get("aspect_ratio") else { panic!("{id}") };
            assert!(!aspects.allowed.is_empty());
            for aspect in std::iter::once(None).chain(aspects.allowed.iter().map(|a| Some(a.as_str()))) {
                let ratio = gen4_ratio(&row, &asked(aspect)).unwrap_or_else(|e| panic!("{id} {aspect:?}: {e}"));
                assert!(RATIOS.contains(&ratio), "{id} {aspect:?}: {ratio}");
            }
            assert!(matches!(gen4_ratio(&row, &asked(Some("3:2"))), Err(ProviderError::InvalidRequest(why)) if why.contains("3:2")), "{id}");
        }
    }

    // ─── Runway audit, 2026-10-30 ───────────────────────────────────────────    // ─── Runway audit, 2026-10-30 ───────────────────────────────────────────

    fn no_refs() -> MaterializedRequest {
        MaterializedRequest { refs: vec![] }
    }

    /// Runway answers every submit with a 400, so `generate()` returns before
    /// polling; only the outbound body matters.
    async fn refusing_server() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(400).set_body_json(json!({ "error": "stop" }))).mount(&server).await;
        server
    }

    async fn sent_bodies(server: &MockServer) -> Vec<Value> {
        server.received_requests().await.unwrap().iter().map(|r| serde_json::from_slice(&r.body).unwrap()).collect()
    }

    /// #16: `extra` adds Runway's own knobs but never replaces what litegen sends.
    #[tokio::test]
    async fn extra_cannot_replace_what_litegen_sends() {
        let server = refusing_server().await;
        let mut base = make_base("a lighthouse", "runway/gen4_image");
        base.seed = Some(3);
        let mut extras = make_extras();
        extras.extra = Some(json!({
            "model": "gen4_image_turbo", "promptText": "other", "ratio": "720:720", "seed": 9,
            "referenceImages": [], "contentModeration": { "publicFigureThreshold": "low" }
        }));
        let _ = make_provider(&server.uri()).generate(&ref_schema("runway/gen4_image"), &base, &extras, &no_refs()).await;
        let body = &sent_bodies(&server).await[0];
        assert_eq!(body["model"], "gen4_image");
        assert_eq!(body["promptText"], "a lighthouse");
        assert_eq!(body["ratio"], "1920:1080");
        assert_eq!(body["seed"], 3);
        assert!(body.get("referenceImages").is_none(), "{body}");
        assert_eq!(body["contentModeration"]["publicFigureThreshold"], "low");
    }

    /// #17, #18: a submit that timed out may have been accepted and billed, so
    /// it is never sent again; a 429 was turned away and may be ("429 | If the
    /// client makes too many requests … | Yes").
    /// @see <https://docs.dev.runwayml.com/errors/errors.md> (2026-10-30)
    #[tokio::test]
    async fn a_timed_out_submit_is_never_sent_again_and_a_rate_limited_one_may_be() {
        let slow = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "t" })).set_delay(std::time::Duration::from_secs(5)))
            .mount(&slow)
            .await;
        let mut p = make_provider(&slow.uri());
        p.api.client = reqwest::Client::builder().timeout(std::time::Duration::from_millis(100)).build().unwrap();
        let schema = ref_schema("runway/gen4_image");
        let err = p.generate(&schema, &make_base("x", "runway/gen4_image"), &make_extras(), &no_refs()).await.unwrap_err();
        assert!(matches!(err, ProviderError::Lost { .. }), "{err:?}");

        let limited = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(429).set_body_json(json!({ "error": "Too many requests" }))).mount(&limited).await;
        let err = make_provider(&limited.uri()).generate(&schema, &make_base("x", "runway/gen4_image"), &make_extras(), &no_refs()).await.unwrap_err();
        assert!(matches!(err, ProviderError::RequestFailed { retryable: true, status_code: Some(429), .. }), "{err:?}");
    }

    /// #21: "GIF images are not supported", and a data URI is at most
    /// 5,242,880 characters matching `^data:image\/.*`. A base64 reference goes
    /// with its own type; one Runway cannot take is refused before any call.
    /// @see <https://docs.dev.runwayml.com/assets/inputs.md> (2026-10-30)
    #[tokio::test]
    async fn a_reference_goes_with_its_own_type_and_one_runway_cannot_take_is_refused() {
        use base64::Engine;
        let b64 = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
        let one = |form| MaterializedRequest { refs: vec![crate::proxy::materializer::MaterializedRef { role: "init".into(), form, time_s: None }] };
        let server = refusing_server().await;
        let provider = make_provider(&server.uri());
        let schema = ref_schema("runway/gen4_image");
        let base = make_base("x", "runway/gen4_image");
        let jpeg = one(MaterializedRefForm::Base64(b64(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 16, b'J', b'F', b'I', b'F'])));
        let _ = provider.generate(&schema, &base, &make_extras(), &jpeg).await;
        let uri = sent_bodies(&server).await[0]["referenceImages"][0]["uri"].as_str().unwrap().to_string();
        assert!(uri.starts_with("data:image/jpeg;base64,"), "{}", &uri[..40.min(uri.len())]);

        for form in
            [MaterializedRefForm::Base64(b64(b"GIF89a\x01\x00\x01\x00")), MaterializedRefForm::Url(format!("data:image/png;base64,{}", "A".repeat(5_242_880)))]
        {
            let err = provider.generate(&schema, &base, &make_extras(), &one(form)).await.unwrap_err();
            assert!(matches!(err, ProviderError::InvalidRequest(_)), "{err:?}");
        }
        assert_eq!(server.received_requests().await.unwrap().len(), 1, "a refused reference reached Runway");
    }

    /// #13: a poll Runway answers with an error is that error, not a task
    /// still running ("404 | Requests will return a 404 when the referenced
    /// resource is not available | No").
    /// @see <https://docs.dev.runwayml.com/errors/errors.md> (2026-10-30)
    #[tokio::test]
    async fn a_poll_error_is_an_error() {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "t1" }))).mount(&server).await;
        Mock::given(method("GET"))
            .and(path("/tasks/t1"))
            .respond_with(ResponseTemplate::new(404).set_body_json(json!({ "error": "Task not found" })))
            .mount(&server)
            .await;
        let err = make_provider(&server.uri())
            .generate(&ref_schema("runway/gen4_image"), &make_base("x", "runway/gen4_image"), &make_extras(), &no_refs())
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::RequestFailed { status_code: Some(404), retryable: false, .. }), "{err:?}");
    }

    // ─── Resold models (2026-11-10) ─────────────────────────────────────────

    fn extras_with(aspect: Option<&str>, resolution: Option<&str>) -> ImageExtras {
        let mut e = make_extras();
        e.aspect_ratio = aspect.map(str::to_string);
        e.resolution = resolution.map(str::to_string);
        e
    }

    fn refs(roles: &[&str]) -> MaterializedRequest {
        MaterializedRequest {
            refs: roles
                .iter()
                .enumerate()
                .map(|(i, role)| crate::proxy::materializer::MaterializedRef {
                    role: role.to_string(),
                    form: MaterializedRefForm::Url(format!("https://example.com/{role}{i}.png")),
                    time_s: None,
                })
                .collect(),
        }
    }

    fn runway_image_rows() -> Vec<crate::capabilities::ModelSchema> {
        let catalog = crate::capabilities::CapabilityRegistry::shipped();
        let mut rows: Vec<_> = catalog.for_provider("runway").filter(|m| m.media_type == crate::capabilities::MediaType::Image).cloned().collect();
        rows.sort_by(|a, b| a.id.cmp(&b.id));
        rows
    }

    /// Every aspect × resolution a resold row offers reaches Runway as a size
    /// of that aspect (within the 4.5% Google's 4:3 / 5:4 / 1:8 sizes sit
    /// off), larger at each higher tier. Driven through `generate()` against a
    /// server that refuses every submit, so only the outbound `ratio` counts.
    #[tokio::test]
    async fn every_aspect_and_resolution_a_resold_row_offers_reaches_runway_as_its_size() {
        let server = refusing_server().await;
        let provider = make_provider(&server.uri());
        let mut checked = 0;
        for m in runway_image_rows().into_iter().filter(|m| !m.id.starts_with("runway/gen4")) {
            let aspects = match m.params.get("aspect_ratio") {
                Some(crate::capabilities::schema::ParamSpec::AspectRatio(a)) => a.allowed.clone(),
                _ => continue,
            };
            let tiers: Vec<Option<String>> = match m.params.get("resolution") {
                Some(crate::capabilities::schema::ParamSpec::String(s)) => s.enum_values.iter().cloned().map(Some).collect(),
                _ => vec![None],
            };
            // Bria FIBO Edit sizes only a request of two or more images.
            let materialized = if m.id.ends_with("bria_fibo_edit_1_5") { refs(&["init", "init"]) } else { no_refs() };
            for aspect in &aspects {
                let mut last_pixels = 0u64;
                for tier in &tiers {
                    let before = server.received_requests().await.unwrap().len();
                    let err = provider.generate(&m, &make_base("x", &m.id), &extras_with(Some(aspect), tier.as_deref()), &materialized).await.unwrap_err();
                    let sent = server.received_requests().await.unwrap();
                    assert_eq!(sent.len(), before + 1, "{} {aspect} {tier:?} never reached Runway: {err:?}", m.id);
                    let body: Value = serde_json::from_slice(&sent[before].body).unwrap();
                    let ratio = body["ratio"].as_str().unwrap_or_else(|| panic!("{} {aspect} {tier:?}: no ratio in {body}", m.id));
                    let (w, h) = ratio.split_once(':').map(|(w, h)| (w.parse::<f64>().unwrap(), h.parse::<f64>().unwrap())).unwrap();
                    let (a, b) = aspect.split_once(':').map(|(a, b)| (a.parse::<f64>().unwrap(), b.parse::<f64>().unwrap())).unwrap();
                    assert!(((w / h) / (a / b)).ln().abs() < 0.045, "{} {aspect} {tier:?} sent {ratio}", m.id);
                    let pixels = (w * h) as u64;
                    assert!(pixels > last_pixels, "{} {aspect}: {tier:?} ({ratio}) is no larger than the tier below", m.id);
                    last_pixels = pixels;
                    checked += 1;
                }
            }
        }
        assert!(checked > 400, "only {checked} cells checked");
    }

    /// A resold model gets exactly its own branch's fields: `quality`,
    /// `background` and tagged `referenceImages` on GPT Image; a plain
    /// `{uri}` and `outputFormat` on Seedream (its branch sets
    /// `additionalProperties: false`); never `outputCount`.
    /// @see <https://docs.dev.runwayml.com/openapi.json> (2026-11-10)
    #[tokio::test]
    async fn a_resold_model_sends_its_own_branchs_fields() {
        let server = refusing_server().await;
        let provider = make_provider(&server.uri());

        let mut extras = extras_with(Some("16:9"), Some("2K"));
        extras.quality = Some("xhigh".into());
        extras.background = Some("transparent".into());
        extras.extra = Some(json!({ "outputCount": 4, "model": "gen4_image", "ratio": "auto", "quality": "low" }));
        let id = "runway/gpt_image_2_5_sunburst";
        let _ = provider.generate(&ref_schema(id), &make_base("a lighthouse", id), &extras, &refs(&["init", "init"])).await;
        let body = &sent_bodies(&server).await[0];
        assert_eq!(body["model"], "gpt_image_2_5_sunburst");
        assert_eq!(body["promptText"], "a lighthouse");
        assert_eq!(body["ratio"], "2560:1440");
        assert_eq!(body["quality"], "xhigh");
        assert_eq!(body["background"], "transparent");
        assert_eq!(
            body["referenceImages"],
            json!([{ "uri": "https://example.com/init0.png", "tag": "ref0" }, { "uri": "https://example.com/init1.png", "tag": "ref1" }])
        );
        assert!(body.get("outputCount").is_none() && body.get("seed").is_none(), "{body}");

        let mut extras = extras_with(None, None);
        extras.output_format = Some("jpeg".into());
        extras.extra = Some(json!({ "grounding": true }));
        let id = "runway/seedream5_pro";
        let _ = provider.generate(&ref_schema(id), &make_base("a poster", id), &extras, &refs(&["init"])).await;
        let body = &sent_bodies(&server).await[1];
        assert_eq!(body["model"], "seedream5_pro");
        // The row's defaults, 1:1 at 1K.
        assert_eq!(body["ratio"], "1024:1024");
        assert_eq!(body["outputFormat"], "jpeg");
        assert_eq!(body["grounding"], true);
        assert_eq!(body["referenceImages"], json!([{ "uri": "https://example.com/init0.png" }]));
        assert!(body.get("quality").is_none() && body.get("background").is_none(), "{body}");

        // A model whose `ratio` is optional gets none unless one is asked for;
        // a resolution alone is 1:1 at that tier.
        let id = "runway/ideogram_4_5";
        let _ = provider.generate(&ref_schema(id), &make_base("a sign", id), &extras_with(None, None), &no_refs()).await;
        let _ = provider.generate(&ref_schema(id), &make_base("a sign", id), &extras_with(None, Some("2K")), &no_refs()).await;
        let id = "runway/ideogram_vector";
        let mut extras = extras_with(None, None);
        extras.quality = Some("high".into());
        let mut base = make_base("a fox logo", id);
        base.seed = Some(7);
        let _ = provider.generate(&ref_schema(id), &base, &extras, &no_refs()).await;
        let bodies = sent_bodies(&server).await;
        assert!(bodies[2].get("ratio").is_none(), "{}", bodies[2]);
        assert_eq!(bodies[3]["ratio"], "2048:2048");
        assert!(bodies[4].get("ratio").is_none(), "{}", bodies[4]);
        assert_eq!((bodies[4]["quality"].as_str(), bodies[4]["seed"].as_u64()), (Some("high"), Some(7)));
    }

    /// The models added 2026-12-23, each with exactly its own branch's
    /// fields: Krea takes `auto` ("picks the supported ratio closest to the
    /// first reference image") where no aspect is asked, and a
    /// `negativePromptText`; Muse Image 2's references carry tags; MiniMax
    /// H3 Image's faster model is a switch; Seedream 5.5 has a 1.5K tier.
    /// @see <https://docs.dev.runwayml.com/openapi.json> (2026-12-23)
    #[tokio::test]
    async fn the_models_of_december_2026_send_their_own_branchs_fields() {
        let server = refusing_server().await;
        let provider = make_provider(&server.uri());
        let send = |id: &'static str, extras: ImageExtras, materialized: MaterializedRequest, seed: Option<i64>, negative: Option<&'static str>| {
            let (provider, server) = (&provider, &server);
            async move {
                let mut base = make_base("a lighthouse", id);
                base.seed = seed;
                base.negative_prompt = negative.map(str::to_string);
                let _ = provider.generate(&ref_schema(id), &base, &extras, &materialized).await;
                sent_bodies(server).await.pop().expect("a request")
            }
        };
        let with = |aspect, resolution, extra: Value| {
            let mut e = extras_with(aspect, resolution);
            e.extra = Some(extra);
            e
        };
        let init = json!([{ "uri": "https://example.com/init0.png" }]);
        let tagged = json!([{ "uri": "https://example.com/init0.png", "tag": "ref0" }]);

        let e = with(None, None, json!({ "thinkingMode": "high", "variant": "jam", "negativePromptText": "x", "ratio": "x" }));
        assert_eq!(
            send("runway/krea_image_3", e, refs(&["init"]), Some(4294967295), Some("blurry, text")).await,
            json!({
                "model": "krea_image_3", "promptText": "a lighthouse", "ratio": "auto", "negativePromptText": "blurry, text",
                "thinkingMode": "high", "variant": "jam", "seed": 4294967295u32, "referenceImages": init,
            })
        );
        let body = send("runway/krea_image_3", extras_with(Some("16:9"), None), no_refs(), None, None).await;
        assert_eq!(body, json!({ "model": "krea_image_3", "promptText": "a lighthouse", "ratio": "2736:1536" }));

        let mut e = extras_with(Some("9:21"), None);
        e.output_format = Some("webp".into());
        assert_eq!(
            send("runway/muse_image_2", e, refs(&["init"]), None, None).await,
            json!({ "model": "muse_image_2", "promptText": "a lighthouse", "ratio": "1056:2464", "outputFormat": "webp", "referenceImages": tagged })
        );

        let e = with(Some("3:1"), Some("4K"), json!({ "highspeed": true }));
        assert_eq!(
            send("runway/minimax_h3_image", e, refs(&["init"]), None, None).await,
            json!({ "model": "minimax_h3_image", "promptText": "a lighthouse", "ratio": "7104:2368", "highspeed": true, "referenceImages": init })
        );

        let mut e = extras_with(None, Some("1.5K"));
        e.background = Some("transparent".into());
        assert_eq!(
            send("runway/seedream5.5", e, no_refs(), None, None).await,
            json!({ "model": "seedream5.5", "promptText": "a lighthouse", "ratio": "1536:1536", "background": "transparent" })
        );

        // Nano Banana 3 "Leave out `ratio`: a mask edit keeps the shape of the image and renders at 1K".
        let e = with(None, None, json!({ "thinkingLevel": "high" }));
        assert_eq!(
            send("runway/nano_banana_3", e, refs(&["init", "mask"]), None, None).await,
            json!({
                "model": "nano_banana_3", "promptText": "a lighthouse", "thinkingLevel": "high",
                "referenceImages": tagged, "maskUri": "https://example.com/mask1.png",
            })
        );
        let body = send("runway/nano_banana_3", extras_with(None, None), refs(&["init"]), None, None).await;
        assert_eq!(body, json!({ "model": "nano_banana_3", "promptText": "a lighthouse", "ratio": "1024:1024", "referenceImages": tagged }));
    }

    /// Ideogram 4.5: "With reference images, widescreen 1K sizes are
    /// `1024:576`, `576:1024`, `1408:704`, `704:1408` instead of `1280:720`,
    /// `720:1280`, `1440:720`, `720:1440`"; and with no quality asked, the one
    /// the row prices is named: "`medium` … when generating from reference
    /// images and `high` … otherwise, including `preciseEdit`".
    /// @see <https://docs.dev.runwayml.com/openapi.json> (2026-12-23)
    #[tokio::test]
    async fn ideogram_4_5_with_references_takes_their_sizes_and_quality() {
        let server = refusing_server().await;
        let provider = make_provider(&server.uri());
        let id = "runway/ideogram_4_5";
        let mut e = extras_with(None, None);
        e.extra = Some(json!({ "preciseEdit": true, "contextWindow": "0,0,512,512" }));
        for (extras, materialized, ratio, quality) in [
            (extras_with(Some("16:9"), None), no_refs(), Some("1280:720"), "high"),
            (extras_with(Some("16:9"), None), refs(&["init"]), Some("1024:576"), "medium"),
            (extras_with(Some("1:2"), Some("1K")), refs(&["init", "init"]), Some("704:1408"), "medium"),
            // The square and the 2K sizes are the same either way.
            (extras_with(Some("1:1"), None), refs(&["init"]), Some("1024:1024"), "medium"),
            (extras_with(Some("16:9"), Some("2K")), refs(&["init"]), Some("2560:1440"), "medium"),
            (e, refs(&["init"]), None, "high"),
            (extras_with(None, None), refs(&["init", "mask"]), None, "medium"),
        ] {
            let _ = provider.generate(&ref_schema(id), &make_base("a sign", id), &extras, &materialized).await;
            let body = sent_bodies(&server).await.pop().unwrap();
            assert_eq!((body["ratio"].as_str(), body["quality"].as_str()), (ratio, Some(quality)), "{body}");
        }
    }

    /// The one-image tools: each on its own endpoint with `imageUri`, the
    /// upscaler with its size ("`2k` (the default), `4k`, or `8k`"), neither
    /// with a prompt, a ratio or `referenceImages`.
    /// @see <https://docs.dev.runwayml.com/openapi.json> (POST /v1/image_upscale, /v1/image_to_vector, 2026-12-23)
    #[tokio::test]
    async fn a_one_image_tool_sends_the_image_to_its_own_endpoint() {
        let server = refusing_server().await;
        let provider = make_provider(&server.uri());
        let mut simple = extras_with(None, None);
        simple.extra = Some(json!({ "vectorizationMode": "simple", "imageUri": "x" }));
        for (id, extras, endpoint, want) in [
            (
                "runway/nano_banana_3_upscale",
                extras_with(None, None),
                "/image_upscale",
                json!({ "model": "nano_banana_3_upscale", "imageUri": "https://example.com/init0.png", "resolution": "2k" }),
            ),
            (
                "runway/nano_banana_3_upscale",
                extras_with(None, Some("4K")),
                "/image_upscale",
                json!({ "model": "nano_banana_3_upscale", "imageUri": "https://example.com/init0.png", "resolution": "4k" }),
            ),
            (
                "runway/ideogram_vectorize",
                simple,
                "/image_to_vector",
                json!({ "model": "ideogram_vector", "imageUri": "https://example.com/init0.png", "vectorizationMode": "simple" }),
            ),
        ] {
            let _ = provider.generate(&ref_schema(id), &make_base("", id), &extras, &refs(&["init"])).await;
            let sent = server.received_requests().await.unwrap().pop().expect("a request");
            assert_eq!(sent.url.path(), endpoint, "{id}");
            assert_eq!(serde_json::from_slice::<Value>(&sent.body).unwrap(), want, "{id}");
        }
    }

    /// A 400's `error` alone ("Validation of body failed") says nothing a
    /// caller can act on: its `issues` name the field.
    /// @see <https://docs.dev.runwayml.com/openapi.json> (POST /v1/text_to_image, 400, 2026-12-23)
    #[tokio::test]
    async fn a_refused_request_says_which_field_was_wrong() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({
                "error": "Validation of body failed",
                "issues": [
                    { "code": "too_big", "path": ["referenceImages", 0, "uri"], "message": "Invalid asset URI" },
                    { "code": "custom", "message": "Something else" },
                ],
            })))
            .mount(&server)
            .await;
        let id = "runway/gen4_image";
        let err = make_provider(&server.uri()).generate(&ref_schema(id), &make_base("x", id), &make_extras(), &no_refs()).await.unwrap_err();
        let shown = err.to_string();
        assert!(shown.contains("Validation of body failed (referenceImages.0.uri: Invalid asset URI; Something else)"), "{shown}");
    }

    /// Ideogram 4.5 edits the first reference image under `maskUri` ("A
    /// black-and-white mask the same size as the first reference image");
    /// the mask is no reference image itself.
    /// @see <https://docs.dev.runwayml.com/openapi.json> (2026-11-10)
    #[tokio::test]
    async fn an_ideogram_mask_goes_as_mask_uri() {
        let server = refusing_server().await;
        let id = "runway/ideogram_4_5";
        let _ = make_provider(&server.uri()).generate(&ref_schema(id), &make_base("a red door", id), &extras_with(None, None), &refs(&["init", "mask"])).await;
        let body = &sent_bodies(&server).await[0];
        assert_eq!(body["maskUri"], "https://example.com/mask1.png");
        assert_eq!(body["referenceImages"], json!([{ "uri": "https://example.com/init0.png" }]));
    }

    /// Requests Runway documents as impossible are refused before any call:
    /// - Bria FIBO Edit: "Choosing a size requires at least 2 reference images".
    /// - Ideogram 4.5: "`very_low` requires reference images and is not
    ///   available with `preciseEdit`".
    /// - `edit` (Grok) and `preciseEdit` (Ideogram) "Requires at least one
    ///   reference image".
    /// - Ideogram 4.5's `ratio` is "Not available with `maskUri` or
    ///   `preciseEdit`", its mask "Supports up to 3 additional reference
    ///   images", and `contextWindow` is "auto (requires maskUri)".
    /// - Nano Banana 3's mask edits "exactly one reference image" and takes
    ///   no `ratio`.
    /// @see <https://docs.dev.runwayml.com/openapi.json> (2026-12-23)
    /// @see <https://docs.dev.runwayml.com/guides/models.md> (2026-12-23)
    #[tokio::test]
    async fn a_request_runway_documents_as_impossible_is_refused_before_any_call() {
        let server = refusing_server().await;
        let provider = make_provider(&server.uri());
        let with = |quality: Option<&str>, extra: Option<Value>| {
            let mut e = extras_with(None, None);
            e.quality = quality.map(str::to_string);
            e.extra = extra;
            e
        };
        for (id, extras, materialized) in [
            ("runway/bria_fibo_edit_1_5", extras_with(Some("16:9"), None), refs(&["init"])),
            ("runway/ideogram_4_5", with(Some("very_low"), None), no_refs()),
            ("runway/ideogram_4_5", with(Some("very_low"), Some(json!({ "preciseEdit": true }))), refs(&["init"])),
            ("runway/grok_imagine_image_2", with(None, Some(json!({ "edit": true }))), no_refs()),
            ("runway/ideogram_4_5", with(None, Some(json!({ "preciseEdit": true }))), no_refs()),
            ("runway/ideogram_4_5", extras_with(Some("16:9"), None), refs(&["init", "mask"])),
            ("runway/ideogram_4_5", extras_with(None, Some("2K")), refs(&["init", "mask"])),
            ("runway/ideogram_4_5", extras_with(None, None), refs(&["init", "init", "init", "init", "init", "mask"])),
            ("runway/ideogram_4_5", with(None, Some(json!({ "preciseEdit": true, "contextWindow": "auto" }))), refs(&["init"])),
            ("runway/nano_banana_3", extras_with(Some("1:1"), None), refs(&["init", "mask"])),
            ("runway/nano_banana_3", extras_with(None, None), refs(&["init", "init", "mask"])),
        ] {
            let err = provider.generate(&ref_schema(id), &make_base("x", id), &extras, &materialized).await.unwrap_err();
            assert!(matches!(err, ProviderError::InvalidRequest(_)), "{id}: {err:?}");
        }
        assert!(server.received_requests().await.unwrap().is_empty(), "a refused request reached Runway");
    }

    /// The result's type is read from its bytes: Seedream's JPEG, Ideogram
    /// Vector's SVG ("returns one SVG per request").
    /// @see <https://docs.dev.runwayml.com/guides/pricing.md> (2026-11-10)
    #[tokio::test]
    async fn the_result_is_labelled_by_its_bytes() {
        for (id, bytes, want) in [
            ("runway/seedream5_flash", b"\xff\xd8\xff\xe0JFIF".to_vec(), "image/jpeg"),
            ("runway/ideogram_vector", b"<?xml version=\"1.0\"?><svg xmlns=\"http://www.w3.org/2000/svg\"/>".to_vec(), "image/svg+xml"),
        ] {
            let server = MockServer::start().await;
            let files = MockServer::start().await;
            Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "t1" }))).mount(&server).await;
            Mock::given(method("GET"))
                .and(path("/tasks/t1"))
                .respond_with(
                    ResponseTemplate::new(200).set_body_json(json!({ "id": "t1", "status": "SUCCEEDED", "output": [format!("{}/out", files.uri())] })),
                )
                .mount(&server)
                .await;
            Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_bytes(bytes)).mount(&files).await;
            let out = make_provider(&server.uri()).generate(&ref_schema(id), &make_base("x", id), &extras_with(None, None), &no_refs()).await.unwrap();
            assert_eq!(out.content_type, want, "{id}");
        }
    }

    /// #23: the result is fetched without the key, only from a public address,
    /// and at most 64 MiB; Runway has billed the task by then, so a refusal is
    /// final.
    #[tokio::test]
    async fn a_result_is_fetched_only_from_a_public_address() {
        let server = MockServer::start().await;
        let image_server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "t1" }))).mount(&server).await;
        Mock::given(method("GET"))
            .and(path("/tasks/t1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "t1", "status": "SUCCEEDED", "output": [format!("{}/out.png", image_server.uri())]
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"\x89PNG\r\n\x1a\n".to_vec())).mount(&image_server).await;
        let mut provider = make_provider(&server.uri());
        provider.public_assets_only = true;
        let err = provider.generate(&ref_schema("runway/gen4_image"), &make_base("x", "runway/gen4_image"), &make_extras(), &no_refs()).await.unwrap_err();
        assert!(matches!(err, ProviderError::Lost { unwell: false, .. }), "{err:?}");
        assert!(image_server.received_requests().await.unwrap().is_empty(), "a private address was fetched");
    }

    /// Runway's three adapters check a key by asking for its organization:
    /// "usage tier and credit balance information about the organization
    /// associated with the API key used to make the request".
    /// @see <https://docs.dev.runwayml.com/openapi.json> (2026-12-23) — `GET /v1/organization`
    /// @see <https://docs.dev.runwayml.com/errors/errors.md> (2026-12-23) — "401 | The provided API key is not valid."
    #[tokio::test]
    async fn a_key_is_checked_by_asking_for_its_organization() {
        use crate::providers::key_check::testing::{answer, image, mesh, reads, video};
        use crate::providers::KeyVerdict::*;
        let organization =
            |credits: i64| json!({ "tier": { "maxMonthlyCreditSpend": 100000, "models": {} }, "creditBalance": credits, "usage": { "models": {} } });
        let sent = reads(
            &[
                image::<RunwayImageProvider>(),
                video::<crate::providers::video::runway::RunwayProvider>(),
                mesh::<crate::providers::model3d::runway::RunwayModel3dProvider>(),
            ],
            "GET /organization",
            ("authorization", "Bearer the-key"),
            &[
                (answer(200, organization(2500)), Accepted, ""),
                (answer(200, organization(0)), Accepted, "no credit"),
                // What a made-up key got on 2026-12-23.
                (
                    answer(401, json!({ "error": "The API key you provided is correctly formatted, but it doesn't represent an active key. Has it been deactivated? The last 3 characters of the key we received are \"000\". You should check that this matches what you expect to be sending.", "docUrl": "https://docs.dev.runwayml.com/api" })),
                    Refused,
                    "it doesn't represent an active key",
                ),
            ],
        )
        .await;
        for r in sent {
            assert_eq!(r.headers.get("x-runway-version").unwrap(), RUNWAY_VERSION);
        }
    }
}

//! Catalog conformance: every model id and enumerated value we advertise in
//! `models/*.yaml` must still be one the vendor accepts.
//!
//! These assertions encode facts read out of vendor documentation on
//! 2026-08-16 (see `docs/superpowers/2026-08-16-provider-api-audit.md`). When a
//! vendor moves, one of these fails and points at the row to re-verify — which
//! is the whole reason they are data-driven rather than baked into the adapter
//! unit tests.

use litegen::capabilities::schema::ParamSpec;
use litegen::capabilities::CapabilityRegistry;

fn registry() -> CapabilityRegistry {
    CapabilityRegistry::shipped()
}

fn aspect_ratios(reg: &CapabilityRegistry, id: &str) -> Vec<String> {
    let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing from the catalog"));
    match schema.params.get("aspect_ratio") {
        Some(ParamSpec::AspectRatio(ar)) => ar.allowed.clone(),
        None => Vec::new(),
        other => panic!("{id} aspect_ratio is {other:?}, expected AspectRatio"),
    }
}

fn enum_values(reg: &CapabilityRegistry, id: &str, param: &str) -> Vec<String> {
    let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing from the catalog"));
    match schema.params.get(param) {
        Some(ParamSpec::String(s)) => s.enum_values.clone(),
        None => Vec::new(),
        other => panic!("{id} {param} is {other:?}, expected String"),
    }
}

/// The weekly drift check (`scripts/model-drift/`) watches only the models its
/// provider definition maps. Its node test enforces that, but a change verified
/// with `cargo test` alone never runs it — which is how three 3D models reached
/// the catalog unwatched. Each id must be a quoted key in
/// `scripts/model-drift/providers/<provider>.mjs`.
#[test]
fn every_model_is_mapped_in_its_drift_definition() {
    let mut root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    root.pop();
    let mut unmapped: Vec<String> = registry()
        .all()
        .filter(|m| m.provider != "mock")
        .filter(|m| {
            let path = root.join(format!("scripts/model-drift/providers/{}.mjs", m.provider));
            let src = std::fs::read_to_string(path).unwrap_or_default();
            !src.contains(&format!("'{}'", m.id)) && !src.contains(&format!("\"{}\"", m.id))
        })
        .map(|m| format!("{} → scripts/model-drift/providers/{}.mjs", m.id, m.provider))
        .collect();
    unmapped.sort();
    assert!(
        unmapped.is_empty(),
        "map each to the vendor id(s) its adapter sends, then run \
         `node --test 'scripts/model-drift/test/*.test.mjs'`: {unmapped:#?}"
    );
}

/// Model ids litegen no longer carries: past their vendor's shutdown, so
/// advertising one guarantees a runtime failure. The list also keeps a retired
/// id from coming back as a different model.
#[test]
fn no_retired_model_ids_are_advertised() {
    let reg = registry();
    // (catalog id, what happened)
    let retired: &[(&str, &str)] = &[
        ("openai/dall-e-2", "OpenAI shutdown 2026-05-12"),
        ("openai/dall-e-3", "OpenAI shutdown 2026-05-12"),
        ("google/imagen-3", "imagen-3.0-generate-002 shutdown 2025-11-10"),
        ("google/veo-2.0-generate-001", "Google shutdown 2026-06-30"),
        // Deprecated and past their earliest shutdown date, but not yet shut
        // down as of 2026-09-11 (their deprecations rows are not grayed); veo-3.1
        // is the replacement, so they stay out of the catalog.
        // @see https://ai.google.dev/gemini-api/docs/deprecations
        ("google/veo-3.0-generate-001", "deprecated; earliest shutdown 2026-06-30"),
        ("google/veo-3.0-fast-generate-001", "deprecated; earliest shutdown 2026-06-30"),
        ("runway/gen-3", "gen3a_turbo removed from the API 2026-07-30"),
        ("runway/gen-3-turbo", "gen3a_turbo removed from the API 2026-07-30"),
        ("bfl/flux-pro", "no /v1/flux-pro endpoint in api.bfl.ai/openapi.json"),
        // 2026-09-11 model-drift decisions (docs/superpowers/2026-09-11-model-drift-decisions.md):
        ("leonardo/veo3", "Leonardo retired Veo 3 (VEO3) 2026-06-29; replacement leonardo/veo3.1"),
        // "Kling 2.1 Pro is being retired on Tuesday, September 15, 2026 at
        // 9:30 AM AEST (UTC+10)." https://docs.leonardo.ai/docs/kling-2-1-pro.md
        ("leonardo/kling2.1", "Leonardo retired Kling 2.1 Pro (KLING2_1) 2026-09-15; successor Kling 3.0 Pro is v2-API only"),
        ("hunyuan/hunyuan-image-3", "Tencent deleted aiart SubmitTextToImageJob and QueryTextToImageJob 2026-09-22; successor TokenHub hy-image-v3"),
        ("luma/ray-3", "not in the Dream Machine model enum (ray-2 | ray-flash-2); ray-3.2 is Luma Agents API only"),
        ("luma/ray-hdr-3", "not in the Dream Machine model enum (ray-2 | ray-flash-2); ray-3.2 is Luma Agents API only"),
        ("bytedance/seedream-3-0-t2i-250415", "BytePlus deactivated it 2026-05-13; replacement bytedance/seedream-5-0-lite-260128"),
        ("bytedance/doubao-seedance-1-0-lite-i2v-250428", "BytePlus deactivated it 2026-05-13; replacement bytedance/seedance-1-0-pro-fast-251015"),
        // Scheduled shutdowns that took effect (2026-10-12 model-drift run):
        // pages and enum entries gone from https://kling.ai/document-api/api/image/2-1/image-generation.md
        ("kling/kling-v2", "Kling retired Image 2.0 2026-09-15; successor kling/kling-v2-1"),
        ("kling/kling-v1-5", "Kling retired Image 1.5 2026-09-15; successor kling/kling-v2-1"),
        ("kling/video-kling-v1-6", "Kling retired Video 1.6 2026-09-15; successors video-kling-v2-5-turbo / -v2-6"),
        ("kling/video-kling-v2-1", "Kling retired Video 2.1 2026-09-15; successors video-kling-v2-5-turbo / -v2-6"),
        // https://developers.openai.com/api/docs/deprecations: "Past deprecations"
        ("openai/sora", "OpenAI shut down the Videos API and Sora 2 2026-09-24; no replacement"),
        ("openai/sora-2-pro", "OpenAI shut down the Videos API and Sora 2 2026-09-24; no replacement"),
        // https://docs.aws.amazon.com/bedrock/latest/userguide/model-lifecycle-legacy.md: "Models that have reached EOL"
        ("bedrock/amazon.nova-canvas-v1:0", "Bedrock EOL 2026-09-30; no Amazon successor"),
        ("bedrock/amazon.nova-reel-v1:1", "Bedrock EOL 2026-09-30; no Amazon successor"),
        // Scheduled shutdowns that took effect (2026-10-30 build): OpenAI's
        // deprecations page, and Google's for the Gemini API's Veo previews.
        // @see https://developers.openai.com/api/docs/deprecations
        // @see https://ai.google.dev/gemini-api/docs/deprecations
        ("openai/gpt-image-1", "OpenAI shut down gpt-image-1 2026-10-23; replacement openai/gpt-image-2.5-sunburst or -flare"),
        (
            "google/veo-3.1-generate-preview",
            "Google shut down the Veo 3.1 previews 2026-10-22; successor gemini-omni-1.1-flash (Interactions API, not carried)",
        ),
        (
            "google/veo-3.1-fast-generate-preview",
            "Google shut down the Veo 3.1 previews 2026-10-22; successor gemini-omni-1.1-flash (Interactions API, not carried)",
        ),
        (
            "google/veo-3.1-lite-generate-preview",
            "Google shut down the Veo 3.1 previews 2026-10-22; successor gemini-omni-1.1-flash (Interactions API, not carried)",
        ),
        // The model-drift run of 2026-11-16: fal's registry answers 404 "Endpoint(s) not found" for both endpoints,
        // and their queue OpenAPI, model pages and llms.txt are gone too.
        // @see https://api.fal.ai/v1/models?endpoint_id=fal-ai/aura-flow (HTTP 404, 2026-11-16)
        // @see https://fal.ai/models/fal-ai/stable-diffusion-v35-medium/llms.txt (HTTP 404, 2026-11-16)
        ("fal/auraflow", "fal removed fal-ai/aura-flow (deprecated 2026-10-27) from its registry and docs by 2026-11-16; no successor named"),
        ("fal/sd35-medium", "fal removed fal-ai/stable-diffusion-v35-medium from its registry and docs by 2026-11-16; no successor named"),
        // Removed on 2026-12-23, ahead of fal's date: "Recraft 20b is being deprecated and will be sunset on Dec 31,
        // 2026 … Stops on Dec 31, 2026 at 00:00 PT (08:00 UTC). Move to Recraft V4.1 Text to Image."
        // @see https://fal.ai/changelog.md (2026-12-23)
        ("fal/recraft-v2", "fal removes fal-ai/recraft-20b 2026-12-31; successor fal/recraft-v4.1"),
        // Stability AI: "As of December 10, 2026, at 11:59 PM EST, we've retired our
        // image, 3D and legacy APIs … every endpoint under `/v2beta/stable-image` …
        // Requests to these endpoints no longer succeed." Each v2beta route answers 410
        // "This endpoint has been retired." (2026-12-23); its API makes audio only now.
        // @see https://docs.stability.ai/release-notes.md (December 10, 2026)
        ("stability/sd3-large", "Stability AI retired its image API 2026-12-10; no successor there"),
        ("stability/sd3-turbo", "Stability AI retired its image API 2026-12-10; no successor there"),
        ("stability/sd3.5-medium", "Stability AI retired its image API 2026-12-10; no successor there"),
        ("stability/core", "Stability AI retired its image API 2026-12-10; no successor there"),
        ("stability/ultra", "Stability AI retired its image API 2026-12-10; no successor there"),
        ("stability/sdxl", "Stability AI retired its v1 API 2026-12-10; no successor there"),
        ("stability/inpaint", "Stability AI retired its image API 2026-12-10; no successor there"),
        ("stability/outpaint", "Stability AI retired its image API 2026-12-10; no successor there"),
        ("stability/search-and-replace", "Stability AI retired its image API 2026-12-10; no successor there"),
        ("stability/remove-background", "Stability AI retired its image API 2026-12-10; no successor there"),
        // Replicate ran SD 3.5 through Stability's API: the model pages, their schemas
        // and llms.txt answer 404, and the owner page lists none of the three.
        // @see https://replicate.com/stability-ai (2026-12-23)
        ("replicate/sd3.5-large", "Replicate removed stability-ai/stable-diffusion-3.5-large by 2026-12-23; no successor named"),
        ("replicate/sd3.5-large-turbo", "Replicate removed stability-ai/stable-diffusion-3.5-large-turbo by 2026-12-23; no successor named"),
        ("replicate/sd3.5-medium", "Replicate removed stability-ai/stable-diffusion-3.5-medium by 2026-12-23; no successor named"),
        // Recraft: Flash V2 "Replaced V4.1 Flash" (November 2026); by 2026-12-23 the old id is
        // in neither agents.md's Models table nor the OpenAPI enum, and its page redirects.
        // @see https://www.recraft.ai/docs/api-reference/models/overview.md (2026-12-23)
        ("recraft/recraftv4_1_flash", "Recraft replaced V4.1 Flash; successor recraft/recraftv4_1_flash_v2"),
        // TokenHub: "HY、YT系列视频生成旧版本模型将于 北京时间 2026 年 9 月 30 日 00:00 起 正式下线，
        // 停止发起任务调用", its list "HY-Video-1.5，YT-Video-FX，YT-Video-2.0" (the price
        // page still shows all three).
        // @see https://cloud.tencent.com/announce/detail/2442 (2026-08-26; read 2026-12-23)
        ("tokenhub/yt-video-2.0", "TokenHub stopped taking its jobs 2026-09-30; Tencent names no successor, tokenhub/hy-video-v1.5 is its own image-to-video"),
        // The old 腾讯混元大模型 platform: "2026 年 9 月 30 日 00:00 全面停服下线 旧平台控制台、API 接口
        // 同步关停"; its images: "混元生图-1.0 … 产品终止全量服务：2026 年 9 月 30 日 00:00".
        // @see https://cloud.tencent.com/announce/detail/2287 (2026-05-12; read 2026-12-23)
        // @see https://cloud.tencent.com/announce/detail/2405 (2026-08-28; read 2026-12-23)
        ("hunyuan/hunyuan-image", "Tencent ended the old platform's image generation 2026-09-30; successor tokenhub/hy-image-v3.5"),
    ];
    let mut still_present = Vec::new();
    for (id, why) in retired {
        if reg.get(id).is_some() {
            still_present.push(format!("  {id} — {why}"));
        }
    }
    assert!(still_present.is_empty(), "retired models are still advertised:\n{}", still_present.join("\n"));
}

/// Carried models whose vendor has announced a shutdown date: (catalog id,
/// shutdown date, what happens). They stay advertised while the vendor still
/// serves them; from the day after the date the server serves them no more, by
/// itself, and `scripts/model-drift/retired.mjs`, which the Audit workflow runs
/// each morning, asks for the row's removal from `models/*.yaml` (and its entry's
/// from `scripts/model-drift/providers/<p>.mjs`); the id then moves to
/// `no_retired_model_ids_are_advertised`. No test here asks for it: on a
/// vendor's date nobody's change is wrong. The weekly `/model-drift` run adds
/// entries here as vendors announce shutdowns.
const SCHEDULED_SHUTDOWNS: &[(&str, &str, &str)] = &[
    // @see https://ai.google.dev/gemini-api/docs/deprecations
    // Google moved this shutdown from 2026-10-02 to 2027-03-15 (deprecations page, 2026-10-12).
    ("google/gemini-2.5-flash-image", "2027-03-15", "Google shuts down gemini-2.5-flash-image; successor google/gemini-3.1-flash-lite-image"),
    // @see https://developers.openai.com/api/docs/deprecations.md (2026-11-16): "| **Feb 10, 2027** |
    // `gpt-image-2`, `gpt-image-2-2026-04-21` | Deprecated | `gpt-image-2.6-sunburst` or `gpt-image-2.6-flare` |
    // Nov 10, 2026 |".
    ("openai/gpt-image-2", "2027-02-10", "OpenAI shuts down gpt-image-2; successor openai/gpt-image-2.6-sunburst or openai/gpt-image-2.6-flare"),
    // @see https://api.fal.ai/v1/models?endpoint_id=fal-ai/hunyuan-3d/v3.1/pro/image-to-3d (2026-12-23):
    // `"retires_at":"2027-02-08T08:00:00.000Z"`, `"replacement":"hunyuan-3d/v3.6/image-to-3d"`.
    ("fal/hunyuan3d-v3.1-pro", "2027-02-08", "fal retires fal-ai/hunyuan-3d/v3.1/pro/image-to-3d; successor fal/hunyuan3d-v3.6"),
    // @see https://docs.aws.amazon.com/bedrock/latest/userguide/model-lifecycle-legacy.md (2026-12-23), "Models with a
    // scheduled EOL date": "**Legacy date:** November 9, 2026", "**EOL date:** May 9, 2027". No successor on Bedrock.
    ("bedrock/stability.sd3-5-large-v1:0", "2027-05-09", "Bedrock EOL for Stable Diffusion 3.5 Large; no successor on Bedrock"),
    ("bedrock/stability.stable-image-core-v1:1", "2027-05-09", "Bedrock EOL for Stable Image Core 1.0; no successor on Bedrock"),
    ("bedrock/stability.stable-image-ultra-v1:1", "2027-05-09", "Bedrock EOL for Stable Image Ultra 1.0; no successor on Bedrock"),
];

/// L14: a scheduled shutdown is the row's own `retires_at`, so litegen stops
/// serving the model the day after it by itself, and the listing says when.
#[test]
fn every_scheduled_shutdown_is_its_rows_retires_at() {
    let reg = registry();
    for (id, date, _) in SCHEDULED_SHUTDOWNS {
        let row = reg.get(id).unwrap_or_else(|| panic!("{id} is scheduled but not in the catalog"));
        assert_eq!(row.retires_at.as_deref(), Some(*date), "{id}: retires_at");
    }
    for m in reg.all().filter(|m| m.retires_at.is_some()) {
        assert!(SCHEDULED_SHUTDOWNS.iter().any(|(id, ..)| *id == m.id), "{} retires but is not in SCHEDULED_SHUTDOWNS", m.id);
    }
}

/// A `replaced_by` names a model the catalog serves.
#[test]
fn every_replacement_is_a_catalog_model() {
    let reg = registry();
    for m in reg.all() {
        if let Some(to) = &m.replaced_by {
            let next = reg.get(to).unwrap_or_else(|| panic!("{} is replaced_by {to}, which the catalog does not carry", m.id));
            assert!(next.retires_at.is_none(), "{} is replaced by {to}, which itself retires", m.id);
        }
    }
}

/// Names a page or an example gives that are no model of the catalog, on purpose.
const NO_MODEL: &[&str] = &[
    // Made up: what an unknown model gets, and where a reader's own goes.
    "openai/gpt-image-9",
    "openai/my-image-model",
    "openai/my-model",
    // The runbook tells what an upgrade took out.
    "tokenhub/yt-video-2.0",
];

/// Every model named by the README, the documentation, the site, the dashboard,
/// the SDKs with their pages and examples, the example config and the API's own
/// document is one the catalog serves and no vendor has given up: those are the
/// ids a newcomer copies. So the pages change the day a vendor's announcement
/// reaches the row, not the day the first example stops working.
#[test]
fn every_model_a_page_or_an_example_names_is_one_that_goes_on() {
    use std::collections::{BTreeMap, BTreeSet};
    use utoipa::OpenApi;
    let reg = registry();
    let vendors: BTreeSet<&str> = reg.all().map(|m| m.provider.as_str()).collect();
    let mut named: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut read = |place: &str, text: &str| {
        // `providers/openai/…`, `@openai/agents` and `tokenhub/kling-*` are other names, so the characters they add count as part of one.
        for word in text.split(|c: char| !(c.is_ascii_alphanumeric() || "/._:-@*".contains(c))) {
            let word = word.trim_end_matches(['.', ':', '-']);
            let Some((vendor, name)) = word.split_once('/') else { continue };
            if vendors.contains(vendor) && !name.is_empty() && !name.contains(['/', '@', '*']) && !NO_MODEL.contains(&word) {
                named.entry(word.to_string()).or_default().insert(place.to_string());
            }
        }
    };
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut folders = ["docs", "sdks/typescript", "sdks/python", "apps/landing/src", "apps/landing/messages", "dashboard/src"].map(|f| root.join(f)).to_vec();
    let mut files = vec![root.join("README.md"), root.join("litegen.example.yaml")];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap_or_else(|e| panic!("{}: {e}", folder.display())).flatten() {
            let (path, name) = (entry.path(), entry.file_name().to_string_lossy().into_owned());
            if path.is_dir() {
                // What is installed, built or a test's, and docs/superpowers, which tells how things were.
                let skipped = ["node_modules", "dist", "generated", "_generated", "__pycache__", "test", "tests", "__tests__", "superpowers"];
                if !name.starts_with('.') && !skipped.contains(&name.as_str()) {
                    folders.push(path);
                }
            } else if [".md", ".ts", ".tsx", ".js", ".mjs", ".py", ".json", ".yaml"].iter().any(|end| name.ends_with(end))
                && !name.contains(".test.")
                // Written from the API's document, which is read below, or from the catalog: every model, and when it stops.
                && !name.contains(".generated.")
                && !["_schemas.py", "providers.md", "CHANGELOG.md", "package-lock.json"].contains(&name.as_str())
            {
                files.push(path);
            }
        }
    }
    for file in &files {
        read(&file.strip_prefix(root).unwrap().to_string_lossy(), &std::fs::read_to_string(file).unwrap_or_else(|e| panic!("{}: {e}", file.display())));
    }
    read("the OpenAPI document", &serde_json::to_string(&litegen::api::openapi::ApiDoc::openapi()).unwrap());
    let wrong: Vec<String> = named
        .iter()
        .filter_map(|(id, places)| {
            let why = match reg.get(id) {
                None => "is not in the catalog".to_string(),
                Some(m) => match (&m.retires_at, &m.deprecated_at) {
                    (Some(date), _) => format!("stops on {date}"),
                    (None, Some(date)) => format!("is deprecated since {date}"),
                    (None, None) => return None,
                },
            };
            Some(format!("  {id} {why}: {}", places.iter().cloned().collect::<Vec<_>>().join(", ")))
        })
        .collect();
    assert!(named.len() > 20 && files.len() > 100, "{} models in {} files", named.len(), files.len());
    assert!(wrong.is_empty(), "name a model that goes on, or add a made-up name to NO_MODEL:\n{}", wrong.join("\n"));
}

/// Whatever the API has a task for, a vendor's model does: one that only the
/// mock does is a route a caller can test with and never use.
#[test]
fn every_task_is_done_by_a_vendors_model() {
    use litegen::capabilities::{MediaType, ModelTask};
    let reg = registry();
    let undone: Vec<String> = [MediaType::Image, MediaType::Video, MediaType::Model3d]
        .into_iter()
        .flat_map(|media| ModelTask::ALL.into_iter().filter(move |task| task.allowed_for(media)).map(move |task| (media, task)))
        .filter(|(media, task)| !reg.all().any(|m| m.provider != "mock" && (m.media_type, m.task) == (*media, *task)))
        .map(|(media, task)| format!("{} {}", media.as_str(), task.as_str()))
        .collect();
    assert!(undone.is_empty(), "tasks that no vendor's model does: {undone:?}");
}

/// Once a scheduled model is removed, its entry must move to the retired list,
/// so SCHEDULED_SHUTDOWNS never silently guards nothing.
#[test]
fn scheduled_shutdowns_name_models_still_in_the_catalog() {
    let reg = registry();
    let gone: Vec<&str> = SCHEDULED_SHUTDOWNS.iter().filter(|(id, _, _)| reg.get(id).is_none()).map(|(id, _, _)| *id).collect();
    assert!(
        gone.is_empty(),
        "these SCHEDULED_SHUTDOWNS entries are no longer in the catalog; move them to \
         no_retired_model_ids_are_advertised: {gone:?}"
    );
}

/// Replacements for the retired ids must actually be present, or the fix
/// silently reduced the catalog instead of migrating it.
#[test]
fn replacement_models_are_advertised() {
    let reg = registry();
    for id in [
        "openai/gpt-image-2",
        "openai/gpt-image-2.5-sunburst",
        "openai/gpt-image-2.5-flare",
        // gpt-image-2's own successors (it shuts down 2027-02-10).
        "openai/gpt-image-2.6-sunburst",
        "openai/gpt-image-2.6-flare",
        // Google's replacement for Imagen and gemini-3.1-flash-image.
        "google/gemini-nano-banana-3",
        "google/gemini-3.1-flash-image",
        "google/gemini-3-pro-image",
        "runway/gen4-turbo",
        "runway/gen4.5",
        // FLUX.1 [pro] has no endpoint; FLUX.2 [pro] is BFL's documented default.
        "bfl/flux-2-pro",
    ] {
        assert!(reg.get(id).is_some(), "{id} should be in the catalog");
    }
}

/// Runway's `/v1/text_to_image` `ratio` enum has no true 3:2 pair, so `3:2`
/// and `2:3` must not be advertised. (That the adapter only ever *emits* enum
/// members is covered by `every_gen4_shape_is_one_runway_makes`, which calls
/// the real function rather than duplicating its table here.)
#[test]
fn runway_image_does_not_advertise_unmappable_ratios() {
    let reg = registry();
    for id in ["runway/gen4_image", "runway/gen4_image_turbo"] {
        let allowed = aspect_ratios(&reg, id);
        assert!(!allowed.is_empty(), "{id} declares no aspect ratios");
        for ar in ["3:2", "2:3"] {
            assert!(!allowed.contains(&ar.to_string()), "{id} advertises {ar:?}, which Runway's ratio enum cannot express");
        }
    }
}

/// `/v1/image_to_video` + `/v1/text_to_video` `ratio` enum for gen4 models.
#[test]
fn runway_video_aspect_ratios_are_in_the_gen4_enum() {
    const GEN4_RATIOS: [&str; 6] = ["1280:720", "720:1280", "1104:832", "832:1104", "960:960", "1584:672"];
    let reg = registry();
    for id in ["runway/gen4-turbo", "runway/gen4.5"] {
        let allowed = aspect_ratios(&reg, id);
        assert!(!allowed.is_empty(), "{id} declares no aspect ratios");
        for ar in allowed {
            assert!(GEN4_RATIOS.contains(&ar.as_str()), "{id} allows {ar:?}, not in the gen4 ratio enum");
        }
    }
}

/// `CreateImageRequest.quality`: `low|medium|high|auto` are the GPT image
/// values; `standard`/`hd` are dall-e-3-only and those models are gone.
#[test]
fn openai_image_quality_values_are_the_gpt_image_enum() {
    let reg = registry();
    for id in ["openai/gpt-image-2"] {
        for q in enum_values(&reg, id, "quality") {
            assert!(["auto", "low", "medium", "high"].contains(&q.as_str()), "{id} allows quality {q:?}; only auto/low/medium/high apply to GPT image models");
        }
    }
}

/// MiniMax-H3-Highspeed and MiniMax-H3-Lite on the V2 video API (new
/// 2026-11-03): each "Supports text-to-video, image-to-video (first / last
/// frame), and reference-to-video …; `480P` / `768P` resolution, **`2K` is
/// not supported**; 4–15s duration"; "reference images ≤ 9". Prices per
/// second: Highspeed "768P $0.06", "480P $0.04"; Lite "768P $0.04", "480P
/// $0.025" — the default request (768P, 5 s) is $0.30 and $0.20.
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-v2-create.md> (2026-11-03)
/// @see <https://platform.minimax.io/docs/pricing/overview.md> (2026-11-03)
#[test]
fn minimax_h3_highspeed_and_lite_are_carried_with_their_documented_contract() {
    let reg = registry();
    for (id, price) in [("minimax/MiniMax-H3-Highspeed", 0.30), ("minimax/MiniMax-H3-Lite", 0.20)] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(schema.capabilities.text_to_video && schema.capabilities.image_to_video, "{id}");
        match schema.params.get("duration_seconds") {
            Some(ParamSpec::Int(d)) => assert_eq!((d.min, d.max, d.default), (Some(4), Some(15), Some(5)), "{id}"),
            other => panic!("{id} duration_seconds is {other:?}"),
        }
        let mut res = enum_values(&reg, id, "resolution");
        res.sort();
        assert_eq!(res, ["480P", "768P"], "{id}: no 2K");
        let refs = schema.ref_inputs.as_ref().unwrap();
        assert_eq!(refs.roles.get("reference").map(|r| r.max_count), Some(9), "{id}");
        assert!(refs.roles.contains_key("first_frame") && refs.roles.contains_key("last_frame"), "{id}");
        assert!((schema.pricing.base_cost_usd - price).abs() < 1e-9, "{id}");
    }
}

/// MiniMax `image-01` `aspect_ratio` enum, verified against the embedded
/// OpenAPI at platform.minimax.io. This one already matched — the test locks it.
#[test]
fn minimax_image_aspect_ratios_match_the_documented_enum() {
    const MINIMAX_RATIOS: [&str; 8] = ["1:1", "16:9", "4:3", "3:2", "2:3", "3:4", "9:16", "21:9"];
    let reg = registry();
    for ar in aspect_ratios(&reg, "minimax/image-01") {
        assert!(MINIMAX_RATIOS.contains(&ar.as_str()), "minimax/image-01 allows {ar:?}, not in the documented enum");
    }
}

/// MiniMax `image-01` (`POST /v1/image_generation`): "width … Only effective
/// for `image-01`. Must be set together with `height`. Range [512, 2048],
/// must be divisible by 8" is the canonical `size`, and "seed … Using the same
/// seed and parameters produces reproducible images" the canonical `seed`. The
/// row declared neither.
/// @see <https://platform.minimax.io/docs/api-reference/image-generation-t2i.md> (2026-11-03)
#[test]
fn minimax_image_01_takes_a_size_and_a_seed() {
    use litegen::capabilities::schema::SizeSpec;
    let reg = registry();
    let schema = reg.get("minimax/image-01").expect("image-01 missing");
    match schema.params.get("size") {
        Some(ParamSpec::Size(SizeSpec::Freeform(f))) => {
            assert_eq!((f.min_width, f.max_width, f.min_height, f.max_height), (512, 2048, 512, 2048), "[512, 2048]");
            assert_eq!(f.multiple_of, Some(8), "divisible by 8");
        }
        other => panic!("image-01 size is {other:?}, expected a freeform 512-2048 box"),
    }
    assert!(matches!(schema.params.get("seed"), Some(ParamSpec::Seed(_))), "image-01 documents a reproducible seed");
}

/// Ideogram v3 `style_type` enum.
#[test]
fn ideogram_style_values_match_the_documented_enum() {
    const STYLE_TYPES: [&str; 5] = ["AUTO", "GENERAL", "REALISTIC", "DESIGN", "FICTION"];
    let reg = registry();
    for id in ["ideogram/ideogram-v3", "ideogram/ideogram-v3-turbo", "ideogram/ideogram-v3-quality"] {
        for s in enum_values(&reg, id, "style") {
            assert!(STYLE_TYPES.contains(&s.as_str()), "{id} allows style {s:?}, not in Ideogram's style_type enum");
        }
    }
}

/// Every Vidu endpoint our rows reach takes `seed`: "Random seed When not
/// passed or passed as 0, a random number will be used instead Manual setting
/// uses the specified seed" (text2video, img2video, start-end2video and
/// reference2video alike). No row declared it; 0 means random, so a seed
/// starts at 1.
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q3/text-to-video.md> (2026-11-03)
/// @see <https://platform.vidu.com/docs/start-end-to-video.md> (vidu2.0, 2026-11-03)
#[test]
fn every_vidu_row_takes_a_seed_that_fixes_the_clip() {
    let reg = registry();
    let rows: Vec<_> = reg.served().into_iter().filter(|m| m.provider == "vidu").collect();
    assert!(!rows.is_empty());
    for m in rows {
        match m.params.get("seed") {
            Some(ParamSpec::Seed(s)) => assert_eq!((s.min, s.max), (1, 2147483647), "{}: 0 is Vidu's random", m.id),
            other => panic!("{} seed is {other:?}", m.id),
        }
    }
}

/// Vidu's `audio` switch ("Whether to use the direct audio-video output
/// capability") is on viduq1's text2video ("Default: true") and
/// reference2video ("Default: false") and on viduq2-pro's img2video
/// ("Default: false"); neither row declared it. Its other endpoints have no
/// switch, which the adapter enforces (see its tests).
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q1/text-to-video.md> (2026-11-03)
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q2/image-to-video.md> (2026-11-03)
#[test]
fn vidu_q1_and_q2_pro_offer_their_audio_switch() {
    let reg = registry();
    for id in ["vidu/viduq1", "vidu/viduq2-pro"] {
        assert!(matches!(reg.get(id).unwrap().params.get("audio"), Some(ParamSpec::Bool(_))), "{id} documents `audio`");
    }
}

/// vidu2.0: "Duration | 4s, 8s" (Model Map), and the price table lists no
/// other length ("Image-to-video | vidu2.0 | 4S | …", "… | 8S | 720p | …").
/// The row took any whole second from 4 to 8, and the adapter snapped 5–7 to
/// 4 or 8 after billing the length asked for.
/// @see <https://platform.vidu.com/docs/model-map.md> (2026-11-03)
/// @see <https://platform.vidu.com/docs/pricing.md> (2026-11-03)
#[test]
fn vidu2_0_takes_4_or_8_seconds() {
    let reg = registry();
    match reg.get("vidu/vidu2.0").expect("vidu2.0 missing").params.get("duration_seconds") {
        Some(ParamSpec::Int(d)) => assert_eq!((d.values.clone(), d.default), (vec![4, 8], Some(4)), "4 or 8 s"),
        other => panic!("vidu2.0 duration_seconds is {other:?}"),
    }
}

/// Vidu's Model Map marks Text-to-Video as unsupported for `vidu2.0` and
/// `viduq2-pro`; only `viduq1` in our catalog supports it. Advertising
/// `text_to_video` routes a prompt-only request to `/ent/v2/text2video` with a
/// model that cannot serve it.
/// @see <https://platform.vidu.com/docs/model-map.md>
#[test]
fn vidu_models_only_advertise_text_to_video_when_supported() {
    let reg = registry();
    for id in ["vidu/vidu2.0", "vidu/viduq2-pro"] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(!schema.capabilities.text_to_video, "{id} advertises text_to_video, which Vidu's Model Map says it does not support");
    }
    let q1 = reg.get("vidu/viduq1").expect("viduq1 missing");
    assert!(q1.capabilities.text_to_video, "viduq1 does support text-to-video");
}

/// Recraft's seed parameter is `random_seed` and applies to all models. We
/// declared no seed at all, so a caller could not ask for a reproducible image.
#[test]
fn recraft_models_declare_a_seed_param() {
    let reg = registry();
    for id in ["recraft/recraftv3", "recraft/recraftv3_vector", "recraft/recraftv2", "recraft/recraftv4_1", "recraft/recraftv4_1_pro"] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(matches!(schema.params.get("seed"), Some(ParamSpec::Seed(_))), "{id} declares no seed param");
    }
}

/// Vidu's Model Map: viduq1 is 5s only at 1080p. A 4s request is rejected.
#[test]
fn vidu_q1_duration_and_resolution_match_the_model_map() {
    let reg = registry();
    let schema = reg.get("vidu/viduq1").expect("viduq1 missing");
    match schema.params.get("duration_seconds") {
        Some(ParamSpec::Int(f)) => {
            assert_eq!(f.min, Some(5), "viduq1 is 5s only");
            assert_eq!(f.max, Some(5), "viduq1 is 5s only");
        }
        other => panic!("viduq1 duration_seconds is {other:?}"),
    }
    match schema.params.get("resolution") {
        Some(ParamSpec::String(s)) => {
            assert_eq!(s.enum_values, vec!["1080p".to_string()], "viduq1 is 1080p only");
        }
        other => panic!("viduq1 resolution is {other:?}"),
    }
}

/// Vidu takes first/last frames (img2video, start-end2video) or reference
/// images (reference2video, whose `images` form's body has no frame field),
/// never both in one request, and TokenHub resells the same endpoints
/// (tokenhub.rs: "first/last frames or reference images, not both"). So the
/// `reference` role of every Vidu row that takes a frame, direct or on
/// TokenHub, names those frame roles in `not_with`, and the validator refuses
/// the mix before it is quoted or reserved.
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q1/reference-to-video.md> (2026-11-09)
/// @see <https://cloud.tencent.com/document/product/1823/135756> (2026-11-09)
#[test]
fn every_vidu_row_keeps_its_frames_and_references_apart() {
    let reg = registry();
    let mut checked = Vec::new();
    // Vidu direct, and the TokenHub rows tokenhub.rs sends to `vidu_submit`.
    for m in reg.all().filter(|m| m.provider == "vidu" || m.id.starts_with("tokenhub/vidu-video-")) {
        let Some(refs) = &m.ref_inputs else { continue };
        let Some(reference) = refs.roles.get("reference") else { continue };
        for frame in ["first_frame", "last_frame"].into_iter().filter(|f| refs.roles.contains_key(*f)) {
            assert!(reference.not_with.iter().any(|n| n == frame), "{}: the reference role names no {frame} in not_with: {:?}", m.id, reference.not_with);
            checked.push(m.id.as_str());
        }
    }
    assert!(checked.iter().any(|id| id.starts_with("vidu/")) && checked.iter().any(|id| id.starts_with("tokenhub/")), "{checked:?}");
}

/// frames-refs: the other video rows whose vendor takes first/last frames or
/// reference images, never both in one request. Each adapter refused the mix
/// only at submit, after the request was quoted and reserved, and /cost
/// called it fine:
/// - Ideogram: "Frames and references can't be combined in one request, except
///   on `kling-4`" (ideogram.rs refuses the mix too);
/// - TokenHub's WAND-Vega, MiniMax H3 and PixVerse take one or the other
///   (tokenhub.rs: "takes first/last frames or reference images, not both");
/// - Runway's image-to-video branch of these resold models has no
///   `references` (runway.rs `references_i2v: 0`: "reference images go
///   without a start frame (text-to-video)");
/// - MiniMax H3 direct sent the mix on, and MiniMax refuses it: frames and
///   references "cannot be mixed".
///
/// So each row's `reference` role names every frame role it declares in
/// `not_with`, and the validator refuses the mix (`ref_role_conflict`, in
/// either mode) before anything is quoted or reserved. Every other video row
/// with a reference role beside a frame role is listed as taking both:
/// Runway's Kling 4, Kling 4 Flash and Kling O3 send `references` with the
/// start frame, and Ideogram's Kling 4.0 takes both. Vidu's rows are the test
/// above's.
/// @see <https://developer.ideogram.ai/v2/ideogram-api/video.md> (2026-12-23)
/// @see <https://cloud.tencent.com/document/product/1823/138195> (2026-11-09)
/// @see <https://cloud.tencent.com/document/product/1823/135737> (2026-11-09)
/// @see <https://cloud.tencent.com/document/product/1823/135325> (2026-11-09)
/// @see <https://docs.dev.runwayml.com/openapi.json> (2026-11-10)
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-v2-create.md> (2026-11-11)
/// BytePlus's Seedance 2.x: first frame, first and last frames, and reference
/// images "are mutually exclusive and cannot be combined". Kling's omni-video
/// endpoint takes reference images beside a first and last frame.
/// @see <https://docs.byteplus.com/en/docs/modelark/create-video-generation-task-api> (2026-12-23)
/// @see <https://kling.ai/document-api/api/video/4-0/video-omni.md> (2026-12-23)
#[test]
fn every_other_row_whose_vendor_takes_frames_or_references_keeps_them_apart() {
    const FRAMES: [&str; 3] = ["first_frame", "last_frame", "init"];
    let apart = [
        "bfl/flux-3.1-video",
        // fal's FLUX 3.1: image-to-video takes the opening frame, reference-to-video the references.
        "fal/flux-3.1-video",
        "fal/flux-3.1-video-fast",
        // Kling 4.5 Preview: "Reference images cannot be provided together with a first frame or a last frame."
        "kling/video-kling-v4-5-preview",
        "fal/kling-video-v4.5-preview",
        // The models fal resells: each has an endpoint for frames and another for references, but Kling's others, below.
        "fal/seedance-2.6",
        "fal/seedance-2.6-flash",
        "fal/seedance-2.5",
        "fal/seedance-2.5-flash",
        "fal/seedance-2.0",
        "fal/seedance-2.0-fast",
        "fal/seedance-2.0-mini",
        "fal/veo-3.1",
        "fal/veo-3.1-fast",
        "fal/gemini-omni-flash-1.1",
        "fal/happy-wan",
        "fal/happy-wan-prime",
        "fal/wan-3.0",
        "fal/wan-3.0-prime",
        "fal/happy-horse-1.1",
        "fal/wan-2.7-video",
        "fal/minimax-h3",
        // Its reference-to-video takes frames too, each at the output's own token count: a price the row can't say.
        "fal/minimax-h3-max",
        "fal/minimax-h3-max-turbo",
        "fal/pixverse-v7",
        "fal/pixverse-c1",
        "fal/vidu-q4",
        "fal/grok-imagine-video-1.5",
        "fal/grok-imagine-video",
        "fal/muse-video-2",
        "fal/magi-2",
        "fal/heygen-video",
        "bytedance/dreamina-seedance-2-0-mini-260615",
        "bytedance/dreamina-seedance-2-0-fast-260128",
        "bytedance/dreamina-seedance-2-0-260128",
        "bytedance/dreamina-seedance-2-6-261215",
        "bytedance/dreamina-seedance-2-6-flash-261215",
        "bytedance/dreamina-seedance-2-5-260628",
        "bytedance/dreamina-seedance-2-5-flash-261115",
        "ideogram/minimax-h3",
        "ideogram/seedance-2",
        "ideogram/seedance-2-5",
        "tokenhub/wand-vega-video-1.0-lite",
        "tokenhub/minimax-video-h3",
        "tokenhub/minimax-video-h3-highspeed",
        "tokenhub/minimax-video-h3-lite",
        "tokenhub/minimax-video-h3-max",
        "tokenhub/pixverse-video-v6.0",
        "tokenhub/pixverse-video-c1",
        "tokenhub/pixverse-video-v5.6",
        "runway/gemini_omni_flash_1.1",
        "runway/gemini_omni_flash_1.2",
        "runway/hailuo3",
        "runway/seedance2",
        "runway/seedance2_fast",
        "runway/seedance2_mini",
        "runway/seedance2_5",
        "runway/grok_imagine_1_5",
        "runway/wan3",
        "runway/wan3_prime",
        "runway/seedance2_5_flash",
        "runway/seedance2_6",
        "runway/happywan",
        "runway/happywan_prime",
        "runway/pixverse_v7",
        "minimax/MiniMax-H3",
        "minimax/MiniMax-H3-Max",
        "minimax/MiniMax-H3-Highspeed",
        "minimax/MiniMax-H3-Lite",
        "minimax/MiniMax-H3-Max-Turbo",
        "minimax/MiniMax-H3-MG",
        "minimax/MiniMax-H3-NC",
        "pixverse/v7",
        "pixverse/v6",
        "pixverse/c1",
        "pixverse/v5.6",
        "pixverse/v5.5",
        // xAI: "Classic `grok-imagine-video` … rejects combining `image` with reference inputs."
        "xai/grok-imagine-video",
        // Alibaba's HappyWan and Wan 3.0: "`first_frame`/`last_frame` are mutually exclusive with
        // `reference_image`/`reference_video`/`reference_audio`. Do not mix them in the same request."
        // HappyHorse and PixVerse V6 have a model for each.
        "alibaba/happywan",
        "alibaba/happywan-prime",
        "alibaba/wan3.0-video",
        "alibaba/wan3.0-video-prime",
        "alibaba/happyhorse-1.1",
        "alibaba/pixverse-v6",
    ];
    let together = [
        // Alibaba's Wan 2.7 reference-to-video, of a first frame: "It can be passed together with
        // reference images for joint control." (The adapter refuses a last one there.)
        "alibaba/wan2.7-video",
        // "`image` combined with `reference_images` … is reference-to-video with a pinned first frame."
        "xai/grok-imagine-video-1.5",
        "ideogram/kling-4",
        "runway/kling_4",
        "runway/kling_4_flash",
        "runway/klingO3_standard",
        "runway/klingO3_pro",
        "runway/klingO3_4k",
        "kling/video-kling-v3-omni",
        "kling/video-kling-o1",
        "kling/video-kling-v4",
        "kling/video-kling-v4-flash",
        "fal/kling-video-v4",
        "fal/kling-video-v4-flash",
        "fal/kling-video-o3-standard",
        "fal/kling-video-o3-pro",
        "fal/kling-video-o3-4k",
        "tokenhub/kling-video-v3-omni",
        "tokenhub/kling-video-o1",
        "tokenhub/kling-video-v4",
        "tokenhub/kling-video-v4-flash",
    ];
    let reg = registry();
    let (mut seen, mut wrong) = (Vec::new(), Vec::new());
    for m in reg.all().filter(|m| m.media_type == MediaType::Video) {
        if m.provider == "vidu" || m.id.starts_with("tokenhub/vidu-video-") {
            continue;
        }
        let Some(refs) = &m.ref_inputs else { continue };
        let Some(reference) = refs.roles.get("reference") else { continue };
        let frames: Vec<&str> = FRAMES.into_iter().filter(|f| refs.roles.contains_key(*f)).collect();
        if frames.is_empty() {
            continue;
        }
        let id = m.id.as_str();
        seen.push(id);
        if together.contains(&id) {
            if !reference.not_with.is_empty() {
                wrong.push(format!("{id}: takes references beside a frame, but its reference role names {:?} in not_with", reference.not_with));
            }
            continue;
        }
        if !apart.contains(&id) {
            wrong.push(format!("{id}: a reference role beside {frames:?}; list it as apart or together"));
            continue;
        }
        let named: Vec<&str> = frames.iter().copied().filter(|f| reference.not_with.iter().any(|n| n == f)).collect();
        if named != frames {
            wrong.push(format!("{id}: the reference role names {:?} in not_with; its frame roles are {frames:?}", reference.not_with));
        }
        // Refused at validation, which /v1/videos/cost runs too, in either mode.
        for frame in &frames {
            for strict in [true, false] {
                let req: litegen::types::VideoGenerationRequest = serde_json::from_value(serde_json::json!({
                    "model": id, "prompt": "a lighthouse at dusk", "strict": strict,
                    "reference_images": [
                        { "type": "url", "value": "https://example.com/frame.png", "role": frame },
                        { "type": "url", "value": "https://example.com/reference.png", "role": "reference" },
                    ],
                }))
                .unwrap();
                match litegen::api::middleware::validator::validate_video(m, req) {
                    Err(e) if e.code == "ref_role_conflict" && e.param.as_deref() == Some("reference_images") => {}
                    Err(e) => wrong.push(format!("{id} {frame} + reference strict={strict}: {} {}", e.code, e.message)),
                    Ok(_) => wrong.push(format!("{id} {frame} + reference strict={strict}: accepted")),
                }
            }
        }
    }
    for id in apart.iter().chain(&together).filter(|id| !seen.contains(*id)) {
        wrong.push(format!("{id}: listed, but no video row of the catalog has a reference role beside a frame role there"));
    }
    wrong.sort();
    assert!(wrong.is_empty(), "{} findings over {} rows:\n{}", wrong.len(), seen.len(), wrong.join("\n"));
}

// ─── 3D family conformance ──────────────────────────────────────────────────
//
// No vendor 3D adapters ship yet, so these assert the family's structural
// contract across every advertised model3d row rather than vendor-specific ids.
// They gain subjects, not new code, when Meshy/Tripo3D land.

use litegen::capabilities::MediaType;

fn model3d_models(reg: &CapabilityRegistry) -> Vec<&litegen::capabilities::ModelSchema> {
    reg.all().filter(|m| m.media_type == MediaType::Model3d).collect()
}

#[test]
fn every_3d_model_declares_at_least_one_generation_mode() {
    let reg = registry();
    let models = model3d_models(&reg);
    assert!(!models.is_empty(), "the catalog advertises no model3d models");
    // An operation (`rig`, `animate`, …) declares its task and its
    // source_model instead: it has no generation mode by design.
    for m in models.into_iter().filter(|m| m.task == litegen::capabilities::ModelTask::Generate) {
        let c = &m.capabilities;
        assert!(
            c.text_to_3d || c.image_to_3d || c.multiview_to_3d,
            "{} is media_type model3d but advertises no 3D generation mode — \
             a client filtering on capabilities would never offer it",
            m.id
        );
    }
}

#[test]
fn every_3d_model_advertising_image_modes_declares_the_matching_ref_roles() {
    // Mode is INFERRED from reference roles, never passed explicitly, so a model
    // claiming image_to_3d with no `init` role can never actually be driven in
    // that mode.
    let reg = registry();
    for m in model3d_models(&reg) {
        if m.capabilities.image_to_3d {
            let roles = m.ref_inputs.as_ref().map(|r| &r.roles);
            assert!(roles.is_some_and(|r| r.contains_key("init")), "{} advertises image_to_3d but declares no `init` ref role", m.id);
        }
        if m.capabilities.multiview_to_3d {
            let roles = m.ref_inputs.as_ref().expect("multiview model needs ref_inputs");
            let views = roles.roles.keys().filter(|k| k.starts_with("view-")).count();
            assert!(
                views >= 2,
                "{} advertises multiview_to_3d but declares {} view-* roles; \
                 multiview needs at least two",
                m.id,
                views
            );
        }
    }
}

#[test]
fn model3d_enum_vocabularies_match_the_documented_vendor_sets() {
    // Values transcribed from the design spec §9 vendor tables. If a future
    // catalog row advertises something outside these, either the vendor moved
    // or the row is wrong — either way, re-verify before widening this list.
    let reg = registry();
    for m in model3d_models(&reg) {
        if let Some(ParamSpec::String(s)) = m.params.get("topology") {
            for v in &s.enum_values {
                assert!(matches!(v.as_str(), "triangle" | "quad"), "{}: topology '{}' is outside the documented set {{triangle, quad}}", m.id, v);
            }
        }
        if let Some(ParamSpec::String(s)) = m.params.get("symmetry") {
            for v in &s.enum_values {
                assert!(matches!(v.as_str(), "off" | "auto" | "on"), "{}: symmetry '{}' is outside the documented set {{off, auto, on}}", m.id, v);
            }
        }
        if let Some(ParamSpec::String(s)) = m.params.get("output_format") {
            assert!(!s.enum_values.is_empty(), "{}: output_format declares no values", m.id);
            for v in &s.enum_values {
                assert!(
                    matches!(v.as_str(), "glb" | "obj" | "fbx" | "usdz" | "stl" | "3mf"),
                    "{}: output_format '{}' is not a mesh container litegen supports",
                    m.id,
                    v
                );
            }
            assert!(
                s.enum_values.iter().any(|v| v == "glb"),
                "{}: every 3D model must be able to emit glb — it is the only \
                 self-contained format the dashboard viewer and the SDK assume",
                m.id
            );
        }
    }
}

#[test]
fn no_3d_model_advertises_image_or_video_only_params() {
    // A 3D row carrying `size`/`fps`/`duration_seconds` would render nonsense
    // controls in the Playground and in any schema-driven client panel. The
    // one exception is `fps` on a model that makes clips (3D doc §3C: "fps
    // reuses the existing canonical param"): clips have a frame rate.
    let reg = registry();
    for m in model3d_models(&reg) {
        for forbidden in ["size", "fps", "duration_seconds", "aspect_ratio"] {
            if forbidden == "fps" && m.params.contains_key("animations") {
                continue;
            }
            assert!(!m.params.contains_key(forbidden), "{} is a 3D model but advertises the {} param", m.id, forbidden);
        }
    }
}

#[test]
fn target_polycount_bounds_are_sane_where_declared() {
    let reg = registry();
    for m in model3d_models(&reg) {
        if let Some(ParamSpec::Int(i)) = m.params.get("target_polycount") {
            let (min, max) = (i.min.unwrap_or(0), i.max.unwrap_or(i64::MAX));
            assert!(min > 0, "{}: target_polycount min must be positive, got {}", m.id, min);
            assert!(max > min, "{}: target_polycount max {} <= min {}", m.id, max, min);
            assert!(
                max <= 10_000_000,
                "{}: target_polycount max {} is implausible; no phase-1 vendor \
                 accepts anything near it (Meshy tops out at 300k)",
                m.id,
                max
            );
        }
    }
}

// ─── Runway: vendor facts re-read 2026-09-11 (model-drift) ──────────────────

/// `gen4_turbo` appears only in the `POST /v1/image_to_video` model union
/// (`promptImage` required); `/v1/text_to_video` has no gen4_turbo branch, and
/// the model guide lists its input as "Image". Advertising text-to-video sent
/// prompt-only requests to an endpoint that rejects the model.
/// @see <https://docs.dev.runwayml.com/openapi.json> (2026-10-30)
#[test]
fn runway_gen4_turbo_is_image_to_video_only() {
    let reg = registry();
    let schema = reg.get("runway/gen4-turbo").expect("runway/gen4-turbo missing");
    assert!(!schema.capabilities.text_to_video, "gen4_turbo is not accepted by /v1/text_to_video");
    assert!(schema.capabilities.image_to_video);
    // promptImage is required: the start frame arrives as first_frame (or
    // init, the role this row took before first_frame), and a prompt-only
    // request is refused for want of one, before anything is billed.
    let roles = &schema.ref_inputs.as_ref().expect("gen4-turbo takes a start frame").roles;
    assert!(roles.contains_key("first_frame") && roles.contains_key("init"), "{:?}", roles.keys());
    let prompt_only: litegen::types::VideoGenerationRequest =
        serde_json::from_value(serde_json::json!({ "model": "runway/gen4-turbo", "prompt": "a drone shot" })).unwrap();
    let err = litegen::api::middleware::validator::validate_video(schema, prompt_only).unwrap_err();
    assert_eq!(err.code, "capability_unsupported", "{}", err.message);
}

/// `POST /v1/text_to_video` takes `ratio` ∈ `1280:720 | 720:1280` for gen4.5.
/// The catalog has one `allowed` list per model, not per mode, so a model that
/// advertises text-to-video may only offer ratios text-to-video accepts.
/// @see <https://docs.dev.runwayml.com/openapi.json> (2026-09-11)
#[test]
fn runway_gen4_5_ratios_are_in_the_text_to_video_enum() {
    const T2V_RATIOS: [&str; 2] = ["1280:720", "720:1280"];
    let reg = registry();
    let schema = reg.get("runway/gen4.5").expect("runway/gen4.5 missing");
    assert!(schema.capabilities.text_to_video, "gen4.5 is Runway's text-to-video model");
    let allowed = aspect_ratios(&reg, "runway/gen4.5");
    assert!(!allowed.is_empty(), "runway/gen4.5 declares no aspect ratios");
    for ar in allowed {
        assert!(T2V_RATIOS.contains(&ar.as_str()), "runway/gen4.5 allows {ar:?}, which /v1/text_to_video rejects for gen4.5");
    }
}

/// `POST /v1/text_to_image` `promptText`: "A non-empty string up to 1000
/// characters" (`maxLength: 1000`) for gen4_image and gen4_image_turbo. The
/// catalog said 5500.
/// @see <https://docs.dev.runwayml.com/openapi.json> (2026-09-11)
#[test]
fn runway_image_prompt_limit_is_the_prompt_text_max_length() {
    let reg = registry();
    for id in ["runway/gen4_image", "runway/gen4_image_turbo"] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(schema.prompt.max_length, Some(1000), "{id}: Runway's promptText maxLength is 1000");
    }
}

/// gen4_image_turbo's `/v1/text_to_image` branch lists `referenceImages` in
/// `required` ("An array of one to three images", `minItems: 1`). A role with
/// `required: false` lets a zero-reference request through to a 400, and
/// `text_to_image` promises a prompt-only request can work.
/// @see <https://docs.dev.runwayml.com/openapi.json> (2026-10-30) — `referenceImages`: "An array of
///   one to three images to be used as references for the generated image output."
#[test]
fn runway_gen4_image_turbo_requires_a_reference_image() {
    let reg = registry();
    let schema = reg.get("runway/gen4_image_turbo").expect("runway/gen4_image_turbo missing");
    let init = schema.ref_inputs.as_ref().and_then(|ri| ri.roles.get("init")).expect("gen4_image_turbo needs an init role for referenceImages");
    assert!(init.required && init.min_count >= 1 && init.max_count == 3, "referenceImages is required, one to three images: {init:?}");
    assert!(!schema.capabilities.text_to_image, "gen4_image_turbo cannot generate from a prompt alone");
    assert!(schema.capabilities.image_to_image);
}

/// The image models Runway resells on `POST /v1/text_to_image`, carried as
/// runway routes beside each vendor's own (the hub-route policy, 2026-11-04).
/// Each row matches its model's branch:
/// - the `promptText` maxLength;
/// - the aspect ratios and resolution tiers its `ratio` enum covers, every
///   aspect at every tier (image/runway.rs maps each cell to its size);
/// - its `referenceImages` maxItems;
/// - the price of its default request, at "$0.01 per credit".
///
/// recraft_v4_1_flash, recraft_v4_1_vector and ideogram_4_6 are in the API
/// document but on neither the models nor the pricing guide, so they are not
/// carried.
/// @see <https://docs.dev.runwayml.com/openapi.json> (2026-12-23)
/// @see <https://docs.dev.runwayml.com/guides/models.md> (2026-12-23)
/// @see <https://docs.dev.runwayml.com/guides/pricing.md> (2026-12-23)
#[test]
fn runway_resold_image_rows_are_carried_with_runways_contract() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    use litegen::capabilities::schema::MaskConvention;
    struct Row {
        id: &'static str,
        prompt_max: usize,
        aspects: &'static [&'static str],
        resolutions: &'static [&'static str],
        max_refs: u32,
        base_usd: f64,
    }
    let reg = registry();
    for r in [
        Row {
            id: "runway/gpt_image_2",
            prompt_max: 32000,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "21:9"],
            resolutions: &["1K", "2K", "4K"],
            max_refs: 16,
            base_usd: 0.2,
        },
        Row {
            id: "runway/gpt_image_2_5_flare",
            prompt_max: 32000,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "21:9"],
            resolutions: &["1K", "2K", "4K"],
            max_refs: 16,
            base_usd: 0.11,
        },
        Row {
            id: "runway/gpt_image_2_5_sunburst",
            prompt_max: 32000,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "21:9"],
            resolutions: &["1K", "2K", "4K"],
            max_refs: 16,
            base_usd: 0.11,
        },
        Row {
            id: "runway/gpt_image_2_6_flare",
            prompt_max: 32000,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "21:9"],
            resolutions: &["1K", "2K", "4K"],
            max_refs: 16,
            base_usd: 0.11,
        },
        Row {
            id: "runway/gpt_image_2_6_sunburst",
            prompt_max: 32000,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "21:9"],
            resolutions: &["1K", "2K", "4K"],
            max_refs: 16,
            base_usd: 0.11,
        },
        Row {
            id: "runway/gemini_2.5_flash",
            prompt_max: 45000,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "21:9"],
            resolutions: &[],
            max_refs: 3,
            base_usd: 0.05,
        },
        Row {
            id: "runway/gemini_image3_pro",
            prompt_max: 45000,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "21:9"],
            resolutions: &["1K", "2K", "4K"],
            max_refs: 14,
            base_usd: 0.2,
        },
        Row {
            id: "runway/gemini_image3.1_flash",
            prompt_max: 45000,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "21:9", "1:4", "4:1", "1:8", "8:1"],
            resolutions: &["0.5K", "1K", "2K", "4K"],
            max_refs: 14,
            base_usd: 0.07,
        },
        Row {
            id: "runway/gemini_image3.1_flash_lite",
            prompt_max: 45000,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "21:9"],
            resolutions: &[],
            max_refs: 14,
            base_usd: 0.04,
        },
        Row {
            id: "runway/nano_banana_2.1",
            prompt_max: 45000,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "21:9", "1:4", "4:1", "1:8", "8:1"],
            resolutions: &["1K", "2K", "4K"],
            max_refs: 14,
            base_usd: 0.04,
        },
        Row {
            id: "runway/muse_image",
            prompt_max: 4000,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "9:16", "16:9", "21:9"],
            resolutions: &[],
            max_refs: 10,
            base_usd: 0.01,
        },
        Row {
            id: "runway/nano_banana_3",
            prompt_max: 45000,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "21:9", "1:4", "4:1", "1:8", "8:1"],
            resolutions: &["1K", "2K", "4K"],
            max_refs: 14,
            base_usd: 0.04,
        },
        Row {
            id: "runway/muse_image_2",
            prompt_max: 32000,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "21:9", "9:21"],
            resolutions: &[],
            max_refs: 10,
            base_usd: 0.01,
        },
        Row {
            id: "runway/krea_image_3",
            prompt_max: 5000,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "21:9"],
            resolutions: &[],
            max_refs: 7,
            base_usd: 0.06,
        },
        Row {
            id: "runway/minimax_h3_image",
            prompt_max: 32000,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "21:9", "9:21", "2:1", "1:2", "3:1", "1:3"],
            resolutions: &["1K", "2K", "4K"],
            max_refs: 16,
            base_usd: 0.03,
        },
        Row {
            id: "runway/seedream5.5",
            prompt_max: 4000,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "9:16", "16:9", "21:9"],
            resolutions: &["1K", "1.5K", "2K"],
            max_refs: 10,
            base_usd: 0.02,
        },
        Row {
            id: "runway/seedream5_pro",
            prompt_max: 4000,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "9:16", "16:9"],
            resolutions: &["1K", "2K"],
            max_refs: 10,
            base_usd: 0.05,
        },
        Row {
            id: "runway/seedream5_lite",
            prompt_max: 4000,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "9:16", "16:9", "21:9"],
            resolutions: &["2K", "3K"],
            max_refs: 14,
            base_usd: 0.04,
        },
        Row {
            id: "runway/seedream5_flash",
            prompt_max: 4000,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "9:16", "16:9", "21:9"],
            resolutions: &["1K", "2K"],
            max_refs: 10,
            base_usd: 0.02,
        },
        Row {
            id: "runway/grok_imagine_image_2",
            prompt_max: 2500,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "9:16", "16:9", "2:1", "1:2", "19.5:9", "9:19.5", "20:9", "9:20"],
            resolutions: &["1K", "2K"],
            max_refs: 3,
            base_usd: 0.06,
        },
        Row {
            id: "runway/bria_fibo_1_5",
            prompt_max: 10000,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9"],
            resolutions: &["1K", "2K"],
            max_refs: 1,
            base_usd: 0.05,
        },
        Row {
            id: "runway/bria_fibo_edit_1_5",
            prompt_max: 10000,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9"],
            resolutions: &[],
            max_refs: 4,
            base_usd: 0.05,
        },
        Row {
            id: "runway/ideogram_4_0",
            prompt_max: 4000,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "9:16", "16:9", "12:5", "5:12"],
            resolutions: &[],
            max_refs: 1,
            base_usd: 0.07,
        },
        Row {
            id: "runway/ideogram_4_5",
            prompt_max: 10000,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "2:1", "1:2"],
            resolutions: &["1K", "2K"],
            max_refs: 5,
            base_usd: 0.25,
        },
        Row { id: "runway/ideogram_vector", prompt_max: 9500, aspects: &[], resolutions: &[], max_refs: 5, base_usd: 0.17 },
    ] {
        let id = r.id;
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(m.provider == "runway" && m.media_type == litegen::capabilities::MediaType::Image, "{id}");
        assert_eq!(m.prompt.max_length, Some(r.prompt_max), "{id}: promptText maxLength");
        assert_eq!(m.docs_url.as_deref(), Some("https://docs.dev.runwayml.com/api/#tag/Start-generating/paths/~1v1~1text_to_image/post"), "{id}");
        assert_eq!(aspect_ratios(&reg, id), r.aspects, "{id}: the aspects its ratio enum covers");
        assert_eq!(enum_values(&reg, id, "resolution"), r.resolutions, "{id}: its ratio enum's tiers");
        let init = m.ref_inputs.as_ref().and_then(|ri| ri.roles.get("init")).map(|role| role.max_count);
        assert_eq!(init, Some(r.max_refs), "{id}: referenceImages maxItems");
        assert!((m.pricing.base_cost_usd - r.base_usd).abs() < 1e-9, "{id}: {} (want {})", m.pricing.base_cost_usd, r.base_usd);
        // One image per call: outputCount is litegen's, never a caller's.
        assert!(!m.extra_allowlist.iter().any(|k| k == "outputCount" || k == "ratio" || k == "model"), "{id}: {:?}", m.extra_allowlist);
    }

    // Prices past the default, read from the guide's tables.
    let price = |id: &str, params: serde_json::Value, refs: usize| {
        let m = reg.get(id).unwrap();
        let mut req = serde_json::json!({ "model": id, "prompt": "x" });
        req.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
        req["reference_images"] = (0..refs).map(|i| serde_json::json!({ "type": "url", "value": format!("https://example.com/{i}.png") })).collect();
        let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
        unit_price_usd(m, &PriceFacts::new(m, &base, &req))
    };
    use serde_json::json as j;
    for (id, params, refs, usd) in [
        // gpt_image_2: "| `medium` | 5 | 11 |" (1K / 2K, 4K); "| `low` | 1 | 2 |".
        ("runway/gpt_image_2", j!({ "quality": "medium", "resolution": "2K" }), 0, 0.05),
        ("runway/gpt_image_2", j!({ "quality": "low", "resolution": "4K" }), 3, 0.02),
        // 2.5: 4K `max` 1:1 is 75, 2K `xhigh` 21:9 is 8, 1K `low` 4:5 is 1;
        // "(credits per image + 1 credit per reference image)".
        ("runway/gpt_image_2_5_flare", j!({ "quality": "max", "resolution": "4K" }), 2, 0.77),
        ("runway/gpt_image_2_5_flare", j!({ "quality": "low", "resolution": "4K", "aspect_ratio": "2:3" }), 0, 0.02),
        // 2.6 since 2026-11-16: "`high` costs the same as on GPT Image 2.5, and `low` and
        // `medium` cost more" — 4K `medium` 21:9 is 6, 1K `low` 4:5 is 4 (+1 per reference).
        // @see <https://docs.dev.runwayml.com/guides/pricing.md> (2026-11-16)
        ("runway/gpt_image_2_6_sunburst", j!({ "quality": "medium", "resolution": "4K", "aspect_ratio": "21:9" }), 0, 0.06),
        ("runway/gpt_image_2_5_sunburst", j!({ "quality": "xhigh", "resolution": "2K", "aspect_ratio": "21:9" }), 0, 0.08),
        ("runway/gpt_image_2_6_flare", j!({ "quality": "low", "aspect_ratio": "4:5" }), 1, 0.05),
        ("runway/gpt_image_2_6_sunburst", j!({ "resolution": "2K", "aspect_ratio": "16:9" }), 0, 0.06),
        // "5 credits per 512px image, … 16 credits per 4K image".
        ("runway/gemini_image3.1_flash", j!({ "resolution": "0.5K" }), 0, 0.05),
        ("runway/gemini_image3.1_flash", j!({ "resolution": "4K" }), 0, 0.16),
        ("runway/gemini_image3_pro", j!({ "resolution": "4K" }), 0, 0.4),
        ("runway/nano_banana_2.1", j!({ "resolution": "2K" }), 0, 0.06),
        ("runway/seedream5_pro", j!({ "resolution": "2K" }), 0, 0.09),
        // Grok: "four 1K `medium` images with two references is `4 × 6 + 2`".
        ("runway/grok_imagine_image_2", j!({ "quality": "low", "resolution": "2K" }), 3, 0.09),
        ("runway/grok_imagine_image_2", j!({}), 2, 0.08),
        ("runway/bria_fibo_1_5", j!({ "resolution": "2K" }), 0, 0.1),
        ("runway/ideogram_4_0", j!({ "quality": "high" }), 0, 0.11),
        // Ideogram 4.5 "defaults to `medium` when generating from reference
        // images and `high` otherwise, including `preciseEdit`".
        ("runway/ideogram_4_5", j!({}), 1, 0.08),
        ("runway/ideogram_4_5", j!({ "extra": { "preciseEdit": true } }), 1, 0.25),
        ("runway/ideogram_4_5", j!({ "quality": "very_low" }), 1, 0.01),
        ("runway/ideogram_vector", j!({ "quality": "high" }), 0, 0.22),
        ("runway/ideogram_vector", j!({ "quality": "high" }), 1, 0.35),
        // "4 credits per 1K image, 6 credits per 2K image, 12 credits per 4K image".
        ("runway/nano_banana_3", j!({ "resolution": "2K" }), 0, 0.06),
        ("runway/nano_banana_3", j!({ "resolution": "4K" }), 2, 0.12),
        // Muse and Krea: "reference images add no charge".
        ("runway/muse_image_2", j!({}), 10, 0.01),
        ("runway/krea_image_3", j!({}), 7, 0.06),
        // MiniMax's table, by references: "one 2K Highspeed image with 4 reference images is 7
        // credits, and four text-only 4K images are 28 credits"; 2K with 3 is 5, 1K with 16 is 14.
        ("runway/minimax_h3_image", j!({ "resolution": "2K", "extra": { "highspeed": true } }), 4, 0.07),
        ("runway/minimax_h3_image", j!({ "resolution": "4K" }), 0, 0.07),
        ("runway/minimax_h3_image", j!({ "resolution": "2K" }), 3, 0.05),
        ("runway/minimax_h3_image", j!({}), 16, 0.14),
        ("runway/minimax_h3_image", j!({ "resolution": "4K", "extra": { "highspeed": true } }), 16, 0.27),
        // Seedream 5.5: "`outputCount × (perImage + referenceCount × 0.8)`, rounded up to a whole
        // credit": 2K with two is 4 + 1.6, 1K with five 2 + 4.
        ("runway/seedream5.5", j!({ "resolution": "1.5K" }), 0, 0.02),
        ("runway/seedream5.5", j!({ "resolution": "2K" }), 2, 0.06),
        ("runway/seedream5.5", j!({}), 5, 0.06),
    ] {
        let got = price(id, params.clone(), refs);
        assert!((got - usd).abs() < 1e-9, "{id} {params} + {refs} refs: {got} (want {usd})");
    }

    // Bria FIBO Edit "1 to 4 images to edit": no prompt-only request.
    let edit = reg.get("runway/bria_fibo_edit_1_5").unwrap();
    let init = &edit.ref_inputs.as_ref().unwrap().roles["init"];
    assert!(init.required && init.min_count == 1 && !edit.capabilities.text_to_image);
    // Ideogram 4.5 `maskUri`: "Black areas are edited and white areas are preserved".
    let i45 = reg.get("runway/ideogram_4_5").unwrap();
    assert_eq!(i45.ref_inputs.as_ref().unwrap().roles["mask"].convention, Some(MaskConvention::BlackEdits));
    assert!(i45.capabilities.inpainting && i45.params.contains_key("region"));
    // `quality` that changes Runway's own default by request is left unset.
    assert!(matches!(i45.params.get("quality"), Some(ParamSpec::String(s)) if s.default.is_none()));
    // Nano Banana 3 `maskUri`: "White … areas are edited and black areas are preserved".
    let nano = reg.get("runway/nano_banana_3").unwrap();
    assert_eq!(nano.ref_inputs.as_ref().unwrap().roles["mask"].convention, Some(MaskConvention::WhiteEdits));
    assert!(nano.capabilities.inpainting && nano.params.contains_key("region"));
    // Krea's `auto` ratio follows the first image, so the row names no aspect of its own.
    assert!(matches!(reg.get("runway/krea_image_3").unwrap().params.get("aspect_ratio"), Some(ParamSpec::AspectRatio(a)) if a.default.is_none()));
    // Not announced: on neither the models nor the pricing guide.
    for id in ["runway/recraft_v4_1_flash", "runway/recraft_v4_1_vector", "runway/ideogram_4_6"] {
        assert!(reg.get(id).is_none(), "{id} has no published price");
    }
}

/// Runway's one-image tools: `POST /v1/image_upscale` and
/// `/v1/image_to_vector` each take one `imageUri` and no prompt, on endpoints
/// of their own. "6 credits per 2K image, 12 credits per 4K image";
/// "Converting an image on `POST /v1/image_to_vector` costs 11 credits, for
/// either `vectorizationMode`."
/// @see <https://docs.dev.runwayml.com/openapi.json> (2026-12-23)
/// @see <https://docs.dev.runwayml.com/guides/pricing.md> (2026-12-23)
#[test]
fn runway_one_image_tools_take_one_image_and_no_prompt() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    let reg = registry();
    for (id, endpoint, tiers, params, usd) in [
        ("runway/nano_banana_3_upscale", "image_upscale", &["2K", "4K"][..], serde_json::json!({}), 0.06),
        ("runway/nano_banana_3_upscale", "image_upscale", &["2K", "4K"][..], serde_json::json!({ "resolution": "4K" }), 0.12),
        ("runway/ideogram_vectorize", "image_to_vector", &[][..], serde_json::json!({ "extra": { "vectorizationMode": "simple" } }), 0.11),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(
            m.docs_url.as_deref(),
            Some(format!("https://docs.dev.runwayml.com/api/#tag/Start-generating/paths/~1v1~1{endpoint}/post").as_str()),
            "{id}"
        );
        assert_eq!(m.prompt.max_length, Some(0), "{id} takes no prompt");
        assert!(!m.capabilities.text_to_image && m.capabilities.image_to_image, "{id}");
        let init = &m.ref_inputs.as_ref().unwrap().roles["init"];
        assert!(init.required && init.min_count == 1 && init.max_count == 1, "{id}: one image");
        assert_eq!(enum_values(&reg, id, "resolution"), tiers, "{id}");
        let mut req = serde_json::json!({ "model": id, "prompt": "", "reference_images": [{ "type": "url", "value": "https://example.com/0.png" }] });
        req.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
        let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
        let got = unit_price_usd(m, &PriceFacts::new(m, &base, &req));
        assert!((got - usd).abs() < 1e-9, "{id} {params}: {got} (want {usd})");
    }
}

/// The video models Runway resells on `POST /v1/text_to_video` and
/// `/v1/image_to_video`, carried as runway routes beside each vendor's own
/// (the hub-route policy, 2026-11-04). Each row matches both of its model's
/// branches:
/// - the tighter `promptText` maxLength;
/// - the aspects and tiers of its `ratio` enum (or its `resolution` field):
///   every aspect at every tier, video/runway.rs mapping each to its size;
/// - the duration bounds both modes share (Veo "4, 6, 8", Kling 2.5 "5, 10");
/// - a last frame where `promptImage` takes position "last";
/// - its `references` maxItems (Kling O3 "accepts up to 7 reference images,
///   including keyframes", and every request has a first one: 6);
/// - the price of its default request, at "$0.01 per credit".
///
/// hailuo3_highspeed and hailuo3_lite are in the API document but on neither
/// the models nor the pricing guide, so they are not carried. Muse Video 2
/// has a text-to-video branch only: the next test's.
/// @see <https://docs.dev.runwayml.com/openapi.json> (2026-12-23)
/// @see <https://docs.dev.runwayml.com/assets/inputs.md> (2026-12-23)
/// @see <https://docs.dev.runwayml.com/guides/pricing.md> (2026-12-23)
#[test]
fn runway_resold_video_rows_are_carried_with_runways_contract() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    struct Row {
        id: &'static str,
        prompt_max: usize,
        aspects: &'static [&'static str],
        resolutions: &'static [&'static str],
        duration: (i64, i64, i64),
        last_frame: bool,
        references: u32,
        base_usd: f64,
    }
    let reg = registry();
    for r in [
        Row {
            id: "runway/veo3.1",
            prompt_max: 1000,
            aspects: &["9:16", "16:9"],
            resolutions: &["720p", "1080p"],
            duration: (4, 8, 8),
            last_frame: true,
            references: 0,
            base_usd: 3.2,
        },
        Row {
            id: "runway/veo3.1_fast",
            prompt_max: 1000,
            aspects: &["9:16", "16:9"],
            resolutions: &["720p", "1080p"],
            duration: (4, 8, 8),
            last_frame: true,
            references: 0,
            base_usd: 1.2,
        },
        Row {
            id: "runway/gemini_omni_flash",
            prompt_max: 4000,
            aspects: &["9:16", "16:9"],
            resolutions: &[],
            duration: (3, 10, 5),
            last_frame: false,
            references: 0,
            base_usd: 0.5,
        },
        Row {
            id: "runway/gemini_omni_flash_1.1",
            prompt_max: 4000,
            aspects: &["9:16", "16:9"],
            resolutions: &["360p", "720p", "1080p", "4k"],
            duration: (3, 10, 5),
            last_frame: true,
            references: 5,
            base_usd: 0.5,
        },
        Row {
            id: "runway/gemini_omni_flash_1.2",
            prompt_max: 4000,
            aspects: &["9:16", "16:9"],
            resolutions: &["360p", "720p", "1080p", "4k"],
            duration: (3, 15, 5),
            last_frame: true,
            references: 5,
            base_usd: 0.35,
        },
        Row {
            id: "runway/kling2.5_turbo_pro",
            prompt_max: 2500,
            aspects: &["1:1", "9:16", "16:9"],
            resolutions: &["720p", "1080p"],
            duration: (5, 10, 5),
            last_frame: true,
            references: 0,
            base_usd: 0.6,
        },
        Row {
            id: "runway/kling3.0_standard",
            prompt_max: 2500,
            aspects: &["1:1", "9:16", "16:9"],
            resolutions: &[],
            duration: (3, 15, 5),
            last_frame: true,
            references: 0,
            base_usd: 0.65,
        },
        Row {
            id: "runway/kling3.0_pro",
            prompt_max: 2500,
            aspects: &["1:1", "9:16", "16:9"],
            resolutions: &[],
            duration: (3, 15, 5),
            last_frame: true,
            references: 0,
            base_usd: 0.85,
        },
        Row {
            id: "runway/kling3.0_4k",
            prompt_max: 2500,
            aspects: &["1:1", "9:16", "16:9"],
            resolutions: &[],
            duration: (3, 15, 5),
            last_frame: true,
            references: 0,
            base_usd: 2.15,
        },
        Row {
            id: "runway/klingO3_standard",
            prompt_max: 2500,
            aspects: &["1:1", "9:16", "16:9"],
            resolutions: &[],
            duration: (3, 15, 5),
            last_frame: true,
            references: 6,
            base_usd: 0.65,
        },
        Row {
            id: "runway/klingO3_pro",
            prompt_max: 2500,
            aspects: &["1:1", "9:16", "16:9"],
            resolutions: &[],
            duration: (3, 15, 5),
            last_frame: true,
            references: 6,
            base_usd: 0.85,
        },
        Row {
            id: "runway/klingO3_4k",
            prompt_max: 2500,
            aspects: &["1:1", "9:16", "16:9"],
            resolutions: &[],
            duration: (3, 15, 5),
            last_frame: true,
            references: 6,
            base_usd: 2.15,
        },
        Row {
            id: "runway/kling_4",
            prompt_max: 26000,
            aspects: &["1:1", "9:16", "16:9", "21:9"],
            resolutions: &["720p", "1080p", "4k"],
            duration: (3, 30, 10),
            last_frame: true,
            references: 10,
            base_usd: 2.35,
        },
        Row {
            id: "runway/kling_4_5",
            prompt_max: 52000,
            aspects: &["1:1", "3:4", "4:3", "9:16", "16:9", "21:9"],
            resolutions: &["480p", "1080p"],
            duration: (3, 45, 5),
            last_frame: true,
            references: 0,
            base_usd: 1.23,
        },
        Row {
            id: "runway/kling_4_flash",
            prompt_max: 26000,
            aspects: &["1:1", "9:16", "16:9", "21:9"],
            resolutions: &[],
            duration: (3, 20, 5),
            last_frame: false,
            references: 10,
            base_usd: 0.47,
        },
        Row {
            id: "runway/hailuo3",
            prompt_max: 6000,
            aspects: &["21:9", "16:9", "4:3", "1:1", "3:4", "9:16"],
            resolutions: &["768P", "2K"],
            duration: (5, 15, 5),
            last_frame: true,
            references: 9,
            base_usd: 0.5,
        },
        Row {
            id: "runway/h3_max",
            prompt_max: 6000,
            aspects: &[],
            resolutions: &["480P", "768P"],
            duration: (5, 15, 5),
            last_frame: true,
            references: 0,
            base_usd: 0.4,
        },
        Row {
            id: "runway/seedance2",
            prompt_max: 10000,
            aspects: &["1:1", "3:4", "4:3", "9:16", "16:9", "21:9"],
            resolutions: &["480p", "720p", "1080p", "4k"],
            duration: (4, 15, 5),
            last_frame: true,
            references: 9,
            base_usd: 1.5,
        },
        Row {
            id: "runway/seedance2_fast",
            prompt_max: 10000,
            aspects: &["1:1", "3:4", "4:3", "9:16", "16:9", "21:9"],
            resolutions: &["480p", "720p"],
            duration: (4, 15, 5),
            last_frame: true,
            references: 9,
            base_usd: 1.2,
        },
        Row {
            id: "runway/seedance2_mini",
            prompt_max: 10000,
            aspects: &["1:1", "3:4", "4:3", "9:16", "16:9", "21:9"],
            resolutions: &["480p", "720p"],
            duration: (4, 15, 5),
            last_frame: true,
            references: 9,
            base_usd: 0.75,
        },
        Row {
            id: "runway/seedance2_5",
            prompt_max: 15000,
            aspects: &["1:1", "3:4", "4:3", "9:16", "16:9", "21:9"],
            resolutions: &["480p", "720p", "1080p", "4k"],
            duration: (4, 30, 5),
            last_frame: true,
            references: 30,
            base_usd: 1.5,
        },
        Row {
            id: "runway/seedance2_5_flash",
            prompt_max: 15000,
            aspects: &["1:1", "3:4", "4:3", "9:16", "16:9", "21:9"],
            resolutions: &["480p", "720p"],
            duration: (4, 30, 5),
            last_frame: true,
            references: 10,
            base_usd: 1.0,
        },
        Row {
            id: "runway/seedance2_6",
            prompt_max: 15000,
            aspects: &["1:1", "3:4", "4:3", "9:16", "16:9", "21:9"],
            resolutions: &["720p", "1080p", "4k"],
            duration: (4, 30, 5),
            last_frame: true,
            references: 30,
            base_usd: 1.6,
        },
        Row {
            id: "runway/grok_imagine_1_5",
            prompt_max: 2500,
            aspects: &["1:1", "16:9", "9:16", "4:3", "3:4", "3:2", "2:3"],
            resolutions: &["480p", "720p", "1080p"],
            duration: (1, 15, 5),
            last_frame: false,
            references: 7,
            base_usd: 0.8,
        },
        Row {
            id: "runway/grok_imagine_1_5_lite",
            prompt_max: 2500,
            aspects: &["1:1", "2:3", "3:2", "3:4", "4:3", "9:16", "16:9"],
            resolutions: &["480p", "720p", "1080p"],
            duration: (1, 15, 5),
            last_frame: false,
            references: 0,
            base_usd: 0.15,
        },
        Row {
            id: "runway/wan3",
            prompt_max: 20000,
            aspects: &["1:1", "3:4", "4:3", "9:16", "16:9"],
            resolutions: &["480p", "720p", "1080p"],
            duration: (2, 30, 5),
            last_frame: true,
            references: 10,
            base_usd: 0.5,
        },
        Row {
            id: "runway/wan3_prime",
            prompt_max: 20000,
            aspects: &["1:1", "3:4", "4:3", "9:16", "16:9"],
            resolutions: &["480p", "720p", "1080p"],
            duration: (2, 30, 5),
            last_frame: true,
            references: 10,
            base_usd: 0.7,
        },
        Row {
            id: "runway/happywan",
            prompt_max: 25000,
            aspects: &["1:1", "3:4", "4:3", "9:16", "16:9", "21:9"],
            resolutions: &["480p", "720p", "1080p"],
            duration: (2, 45, 5),
            last_frame: true,
            references: 50,
            base_usd: 1.0,
        },
        Row {
            id: "runway/happywan_prime",
            prompt_max: 25000,
            aspects: &["1:1", "3:4", "4:3", "9:16", "16:9", "21:9"],
            resolutions: &["480p", "720p", "1080p", "4k"],
            duration: (2, 45, 5),
            last_frame: true,
            references: 50,
            base_usd: 1.4,
        },
        Row {
            id: "runway/happyhorse_1_0",
            prompt_max: 2500,
            aspects: &["1:1", "3:4", "4:3", "9:16", "16:9"],
            resolutions: &["720p", "1080p"],
            duration: (3, 15, 5),
            last_frame: false,
            references: 0,
            base_usd: 0.75,
        },
        Row {
            id: "runway/pixverse_v7",
            prompt_max: 2048,
            aspects: &["16:9", "4:3", "3:2", "21:9", "1:1", "9:16", "3:4", "2:3"],
            resolutions: &["480p", "720p", "1080p", "2k"],
            duration: (3, 60, 5),
            last_frame: false,
            references: 30,
            base_usd: 0.3552,
        },
    ] {
        let id = r.id;
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(m.provider == "runway" && m.media_type == litegen::capabilities::MediaType::Video, "{id}");
        assert!(m.capabilities.text_to_video && m.capabilities.image_to_video, "{id}: both modes");
        assert_eq!(m.prompt.max_length, Some(r.prompt_max), "{id}: promptText maxLength");
        assert_eq!(m.docs_url.as_deref(), Some("https://docs.dev.runwayml.com/api/#tag/Start-generating/paths/~1v1~1image_to_video/post"), "{id}");
        assert_eq!(aspect_ratios(&reg, id), r.aspects, "{id}: the aspects its ratio enum covers");
        assert_eq!(enum_values(&reg, id, "resolution"), r.resolutions, "{id}: its tiers");
        match m.params.get("duration_seconds") {
            Some(ParamSpec::Int(d)) => assert_eq!((d.min, d.max, d.default), (Some(r.duration.0), Some(r.duration.1), Some(r.duration.2)), "{id}: duration"),
            other => panic!("{id} duration_seconds: {other:?}"),
        }
        let roles = &m.ref_inputs.as_ref().unwrap_or_else(|| panic!("{id}: no ref_inputs")).roles;
        assert_eq!(roles.get("first_frame").map(|role| role.max_count), Some(1), "{id}: a start frame");
        assert_eq!(roles.contains_key("last_frame"), r.last_frame, "{id}: promptImage position \"last\"");
        assert_eq!(roles.get("reference").map_or(0, |role| role.max_count), r.references, "{id}: references maxItems");
        assert!((m.pricing.base_cost_usd - r.base_usd).abs() < 1e-9, "{id}: {} (want {})", m.pricing.base_cost_usd, r.base_usd);
    }
    // Discrete durations: Veo "enum": [4, 6, 8]; Kling 2.5 Turbo Pro [5, 10].
    for (id, values) in [("runway/veo3.1", vec![4, 6, 8]), ("runway/veo3.1_fast", vec![4, 6, 8]), ("runway/kling2.5_turbo_pro", vec![5, 10])] {
        assert!(matches!(reg.get(id).unwrap().params.get("duration_seconds"), Some(ParamSpec::Int(d)) if d.values == values), "{id}");
    }

    // Prices past the default, read from the guide.
    let price = |id: &str, params: serde_json::Value, roles: &[&str]| {
        let m = reg.get(id).unwrap();
        let mut req = serde_json::json!({ "model": id, "prompt": "x" });
        req.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
        req["reference_images"] = roles
            .iter()
            .enumerate()
            .map(|(i, role)| serde_json::json!({ "type": "url", "value": format!("https://example.com/{i}.png"), "role": role }))
            .collect();
        let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
        unit_price_usd(m, &PriceFacts::new(m, &base, &req))
    };
    use serde_json::json as j;
    for (id, params, roles, usd) in [
        // "| `veo3.1 (no audio)` | 20 credits per second"; fast "(no audio) | 10".
        ("runway/veo3.1", j!({ "audio": false }), &[][..], 1.6),
        ("runway/veo3.1_fast", j!({ "audio": false, "duration_seconds": 4 }), &[][..], 0.4),
        // "Kling 3.0 Standard and Pro use the no-audio rate when `audio` is `false`"; O3 does not.
        ("runway/kling3.0_pro", j!({ "audio": false, "duration_seconds": 10 }), &[][..], 1.2),
        ("runway/klingO3_pro", j!({ "audio": false }), &[][..], 0.85),
        ("runway/kling_4", j!({ "resolution": "720p", "duration_seconds": 5 }), &[][..], 0.785),
        // hailuo3 "15 credits per second, plus 2 credits per reference image".
        ("runway/hailuo3", j!({ "resolution": "2K", "duration_seconds": 10 }), &["reference", "reference", "reference"][..], 1.56),
        ("runway/h3_max", j!({ "resolution": "480P" }), &[][..], 0.25),
        ("runway/seedance2", j!({ "resolution": "4k" }), &[][..], 7.5),
        // Seedance 2.5 "A preview (`draft: true` …) bills at the 480p rate".
        ("runway/seedance2_5", j!({ "extra": { "draft": true } }), &[][..], 1.0),
        ("runway/seedance2_5", j!({ "resolution": "1080p", "duration_seconds": 10 }), &[][..], 6.8),
        ("runway/gemini_omni_flash", j!({}), &["first_frame"][..], 0.51),
        ("runway/gemini_omni_flash_1.1", j!({ "resolution": "4k" }), &["first_frame"][..], 1.51),
        ("runway/gemini_omni_flash_1.2", j!({ "resolution": "360p", "duration_seconds": 3 }), &["reference", "reference"][..], 0.08),
        ("runway/grok_imagine_1_5", j!({ "resolution": "1080p" }), &["first_frame"][..], 1.46),
        ("runway/grok_imagine_1_5_lite", j!({ "resolution": "480p" }), &["first_frame"][..], 0.11),
        ("runway/wan3_prime", j!({ "resolution": "1080p", "duration_seconds": 10 }), &[][..], 2.8),
        ("runway/happyhorse_1_0", j!({ "resolution": "1080p" }), &[][..], 1.5),
        // Kling 4.0 "4K is billed at 54.9 credits per second without an input video … HDR adds
        // 4.7 credits per output second at 1080p and 7.8 at 4K."
        // @see <https://docs.dev.runwayml.com/changelog.md> (2026-12-23)
        ("runway/kling_4", j!({ "resolution": "4k", "duration_seconds": 5 }), &[][..], 2.745),
        ("runway/kling_4", j!({ "duration_seconds": 5, "extra": { "hdr": true } }), &[][..], 1.41),
        ("runway/kling_4", j!({ "resolution": "4k", "duration_seconds": 5, "extra": { "hdr": true } }), &[][..], 3.135),
        // Kling 4.5 "6.6 credits per second (draft previews)".
        ("runway/kling_4_5", j!({ "resolution": "480p", "duration_seconds": 10 }), &[][..], 0.66),
        // Seedance: 2.5 "(4K) | 110", a 4K preview still "at the 480p rate"; 2.6 "(1080p) | 72" and
        // "(4K) | 117"; 2.5 Flash "(480p) | 13".
        ("runway/seedance2_5", j!({ "resolution": "4k" }), &[][..], 5.5),
        ("runway/seedance2_5", j!({ "resolution": "4k", "extra": { "draft": true } }), &[][..], 1.0),
        ("runway/seedance2_6", j!({ "resolution": "1080p" }), &["reference"][..], 3.6),
        ("runway/seedance2_6", j!({ "resolution": "4k", "duration_seconds": 4 }), &[][..], 4.68),
        ("runway/seedance2_5_flash", j!({ "resolution": "480p", "duration_seconds": 4 }), &[][..], 0.52),
        // HappyWan "(480p) | 5"; Prime "(720p) | 14", "(4K SDR) | 51" and "(4K HDR) | 59".
        ("runway/happywan", j!({ "resolution": "480p" }), &[][..], 0.25),
        ("runway/happywan_prime", j!({ "resolution": "720p" }), &[][..], 0.7),
        ("runway/happywan_prime", j!({ "resolution": "4k", "extra": { "dynamicRange": "sdr" } }), &[][..], 2.55),
        ("runway/happywan_prime", j!({ "resolution": "4k", "extra": { "dynamicRange": "hdr" } }), &[][..], 2.95),
        // PixVerse V7 "(1080p) | 14.208" and "(2k) | 26.64"; "Image references … add no charge".
        ("runway/pixverse_v7", j!({ "resolution": "1080p", "duration_seconds": 10 }), &["reference"][..], 1.4208),
        ("runway/pixverse_v7", j!({ "resolution": "2k" }), &[][..], 1.332),
    ] {
        let got = price(id, params.clone(), roles);
        assert!((got - usd).abs() < 1e-9, "{id} {params} {roles:?}: {got} (want {usd})");
    }
    for id in ["runway/hailuo3_highspeed", "runway/hailuo3_lite"] {
        assert!(reg.get(id).is_none(), "{id} has no published price");
    }
}

/// Muse Video 2 is on `POST /v1/text_to_video` only: text and up to 20
/// reference images, no frames; one 720p tier; "`duration` is an integer and
/// defaults to 10 seconds"; "8 credits per second of output, with no
/// additional charge for image, video, or audio references".
/// @see <https://docs.dev.runwayml.com/openapi.json> (2026-12-23)
/// @see <https://docs.dev.runwayml.com/guides/models.md> (2026-12-23)
/// @see <https://docs.dev.runwayml.com/guides/pricing.md> (2026-12-23)
#[test]
fn runway_muse_video_2_makes_video_from_text_and_references_only() {
    let reg = registry();
    let m = reg.get("runway/muse_video_2").expect("runway/muse_video_2 missing");
    assert!(m.capabilities.text_to_video && !m.capabilities.image_to_video);
    assert_eq!((m.prompt.required, m.prompt.max_length), (true, Some(32000)));
    assert_eq!(aspect_ratios(&reg, &m.id), ["1:1", "3:4", "4:3", "9:16", "16:9", "21:9"]);
    assert!(!m.params.contains_key("resolution") && !m.params.contains_key("audio"), "one tier, always with sound");
    assert!(matches!(m.params.get("duration_seconds"), Some(ParamSpec::Int(d)) if (d.min, d.max, d.default) == (Some(4), Some(30), Some(10))));
    let roles = &m.ref_inputs.as_ref().unwrap().roles;
    assert_eq!(roles.iter().map(|(k, r)| (k.as_str(), r.max_count)).collect::<Vec<_>>(), [("reference", 20)]);
    assert!((m.pricing.base_cost_usd - 0.8).abs() < 1e-9, "{}", m.pricing.base_cost_usd);
}

/// #9: gen4.5's `outputFormat` turns the output into "a ProRes .mov", "a .zip
/// of PNG frames" or a 10-bit .mp4, each with "an additional per-second credit
/// surcharge: 5 credits per second for `prores` and `png_sequence`, and 20
/// credits per second for every 10-bit and deeper profile". The row prices,
/// labels and delivers an H.264 .mp4, so neither it nor `proresProfile` is a
/// caller's knob until each format is priced and delivered as what it is.
/// @see <https://docs.dev.runwayml.com/openapi.json> (POST /v1/text_to_video, 2026-10-30)
/// @see <https://docs.dev.runwayml.com/guides/pricing.md> (2026-10-30)
#[test]
fn runway_gen4_5_returns_only_the_mp4_it_prices() {
    let reg = registry();
    let schema = reg.get("runway/gen4.5").expect("runway/gen4.5 missing");
    for key in ["outputFormat", "proresProfile"] {
        assert!(!schema.extra_allowlist.iter().any(|k| k == key), "runway/gen4.5 allowlists {key:?}: {:?}", schema.extra_allowlist);
    }
}

// ─── OpenAI: vendor facts re-read 2026-09-11 (model-drift) ──────────────────

/// The gpt-image-2 model page lists `v1/images/edits` as "Supported" and
/// inpainting as a supported feature, and `CreateImageEditRequest.model`
/// names gpt-image-2. The catalog declared text-to-image only, so a reference
/// image or mask was refused, and on 2026-10-23 gpt-image-1 (our only other
/// edit-capable OpenAI model) shuts down.
/// @see <https://developers.openai.com/api/docs/models/gpt-image-2> (2026-09-11)
#[test]
fn openai_gpt_image_2_advertises_editing_and_inpainting() {
    let reg = registry();
    let schema = reg.get("openai/gpt-image-2").expect("openai/gpt-image-2 missing");
    assert!(schema.capabilities.text_to_image);
    assert!(schema.capabilities.image_to_image, "images/edits supports gpt-image-2");
    assert!(schema.capabilities.inpainting, "gpt-image-2 lists inpainting");
    let ri = schema.ref_inputs.as_ref().expect("gpt-image-2 needs ref_inputs to accept an image or mask");
    for role in ["init", "mask"] {
        assert!(ri.roles.contains_key(role), "gpt-image-2 declares no {role:?} role");
    }
    match &ri.provider_format {
        litegen::capabilities::schema::RefProviderFormat::Multipart(mp) => {
            assert_eq!(mp.field_map.get("init").map(String::as_str), Some("image"));
            assert_eq!(mp.field_map.get("mask").map(String::as_str), Some("mask"));
        }
        other => panic!("images/edits is multipart; gpt-image-2 provider_format is {other:?}"),
    }
}

// ─── MiniMax: vendor facts re-read 2026-09-11 (model-drift) ─────────────────

/// Hailuo resolutions, per model and mode (t2v / i2v / fl2v pages):
/// MiniMax-Hailuo-02 text-to-video takes `768P | 1080P`, first & last frame
/// takes `768P | 1080P` ("does not support 512P"), and only image-to-video adds
/// `512P`; MiniMax-Hailuo-2.3 takes `768P | 1080P` everywhere. Both models
/// advertise text-to-video and one list serves every mode, so the list must
/// be the text-to-video one.
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-t2v.md> (2026-09-11)
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-fl2v.md> (2026-09-11)
#[test]
fn minimax_hailuo_resolutions_are_valid_for_every_advertised_mode() {
    let reg = registry();
    for id in ["minimax/MiniMax-Hailuo-02", "minimax/MiniMax-Hailuo-2.3"] {
        let values = enum_values(&reg, id, "resolution");
        assert!(!values.is_empty(), "{id} declares no resolutions");
        for r in values {
            assert!(["768P", "1080P"].contains(&r.as_str()), "{id} allows resolution {r:?}; text-to-video and first/last-frame reject it");
        }
    }
}

/// On the **v1** API, first & last frame generation accepts only
/// `MiniMax-Hailuo-02`. A `last_frame` role on any other v1 model sends
/// `last_frame_image` with a model the fl2v request does not accept (and makes
/// /v1/models report `supports_last_frame: true`). The H3 models are exempt:
/// they go through the v2 surface, which takes roled image items.
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-fl2v.md> (2026-09-11)
#[test]
fn minimax_v1_models_other_than_hailuo_02_declare_no_last_frame() {
    let reg = registry();
    let has_last_frame =
        |id: &str| reg.get(id).unwrap_or_else(|| panic!("{id} missing")).ref_inputs.as_ref().is_some_and(|ri| ri.roles.contains_key("last_frame"));
    assert!(has_last_frame("minimax/MiniMax-Hailuo-02"), "MiniMax-Hailuo-02 is the fl2v model");
    for id in [
        "minimax/MiniMax-Hailuo-2.3",
        "minimax/MiniMax-Hailuo-2.3-Fast",
        "minimax/T2V-01",
        "minimax/T2V-01-Director",
        "minimax/I2V-01",
        "minimax/I2V-01-live",
        "minimax/I2V-01-Director",
        "minimax/S2V-01",
    ] {
        assert!(!has_last_frame(id), "{id} declares a last_frame role, but fl2v only accepts MiniMax-Hailuo-02");
    }
}

/// `fast_pretreatment` "Applies only to `MiniMax-Hailuo-2.3` and
/// `MiniMax-Hailuo-02`" (t2v; the i2v page says the same, plus 2.3-Fast).
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-t2v.md> (2026-09-11)
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-i2v.md> (2026-09-11)
#[test]
fn minimax_hailuo_models_allowlist_fast_pretreatment() {
    let reg = registry();
    for id in ["minimax/MiniMax-Hailuo-02", "minimax/MiniMax-Hailuo-2.3"] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(
            schema.extra_allowlist.iter().any(|k| k == "fast_pretreatment"),
            "{id} extra_allowlist is missing fast_pretreatment: {:?}",
            schema.extra_allowlist
        );
    }
}

// ─── Google: vendor facts re-read 2026-09-11 (model-drift) ──────────────────

/// Gemini 3.1 Flash Image and 3.1 Flash Lite Image each document a 14-row
/// aspect-ratio table: the 10 classic ratios (including 4:5 and 5:4, which the
/// catalog was missing) plus 1:4, 4:1, 1:8 and 8:1. The v1beta discovery doc's
/// `ImageConfig.aspectRatio` lists the same 14.
/// @see <https://ai.google.dev/gemini-api/docs/generate-content/image-generation#aspect_ratios_and_image_size> (2026-09-11)
#[test]
fn gemini_3_1_flash_image_models_advertise_the_fourteen_documented_aspect_ratios() {
    const DOCUMENTED: [&str; 14] = ["1:1", "1:4", "1:8", "2:3", "3:2", "3:4", "4:1", "4:3", "4:5", "5:4", "8:1", "9:16", "16:9", "21:9"];
    let mut documented: Vec<String> = DOCUMENTED.iter().map(|s| s.to_string()).collect();
    documented.sort();
    let reg = registry();
    for id in ["google/gemini-3.1-flash-image", "google/gemini-3.1-flash-lite-image"] {
        let mut allowed = aspect_ratios(&reg, id);
        allowed.sort();
        assert_eq!(allowed, documented, "{id} aspect ratios differ from Google's per-model table");
    }
}

/// Gemini 3 Pro Image and Gemini 2.5 Flash Image document the same 10 aspect
/// ratios: 4:5 and 5:4 yes, the 1:4/4:1/1:8/8:1 extremes no. Pro's table is
/// headed "3.1 Pro Image", but its 1K/2K/4K sizes and 1120/2000 tokens are
/// gemini-3-pro-image's. 2.5 Flash gained 4:5 and 5:4 by 2026-10-12.
/// @see <https://ai.google.dev/gemini-api/docs/generate-content/image-generation#aspect_ratios_and_image_size> (2026-10-12)
#[test]
fn gemini_3_pro_and_2_5_flash_image_advertise_the_ten_documented_aspect_ratios() {
    const DOCUMENTED: [&str; 10] = ["1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "21:9"];
    let mut documented: Vec<String> = DOCUMENTED.iter().map(|s| s.to_string()).collect();
    documented.sort();
    let reg = registry();
    for id in ["google/gemini-3-pro-image", "google/gemini-2.5-flash-image"] {
        let mut allowed = aspect_ratios(&reg, id);
        allowed.sort();
        assert_eq!(allowed, documented, "{id} aspect ratios differ from Google's table");
    }
}

/// Gemini 2.5 Flash Image: "Maximum images per prompt: 3" (Google's model
/// page) and "`gemini-2.5-flash-image` works best with up to 3 images as
/// input" (the Gemini API image page). The row took one.
/// @see <https://docs.cloud.google.com/gemini-enterprise-agent-platform/models/gemini/2-5-flash-image> (2026-11-03)
/// @see <https://ai.google.dev/gemini-api/docs/image-generation> (2026-11-03)
#[test]
fn gemini_2_5_flash_image_takes_three_input_images() {
    let reg = registry();
    let refs = reg
        .get("google/gemini-2.5-flash-image")
        .expect("gemini-2.5-flash-image missing")
        .ref_inputs
        .as_ref()
        .expect("gemini-2.5-flash-image declares no ref_inputs");
    assert_eq!(refs.max_total, 3, "up to 3 input images");
    assert_eq!(refs.roles.get("init").map(|r| r.max_count), Some(3), "the init role must allow all 3");
}

/// No Gemini image row declares `seed`. `GenerationConfig.seed` (int32) is a
/// generic generateContent field, but Google's image-model pages name only
/// "Temperature: 0.0-2.0 (default 1.0) topP: 0.0-1.0 (default 0.95) topK: 64
/// (fixed) candidateCount: 1" and promise no reproducible image: advertising a
/// seed promises what the vendor does not document (the conservative reading).
/// @see <https://docs.cloud.google.com/gemini-enterprise-agent-platform/models/gemini/2-5-flash-image> (2026-11-03)
#[test]
fn gemini_image_rows_declare_no_seed() {
    let reg = registry();
    let rows: Vec<_> = reg.served().into_iter().filter(|m| m.provider == "google").collect();
    assert!(!rows.is_empty());
    for m in rows {
        assert!(!m.params.contains_key("seed"), "{} declares a seed Google does not document for its image models", m.id);
    }
}

/// "Gemini 3 image models let you to mix up to 14 reference images": 14 objects
/// on 3.1 Flash Lite, 10 objects + 4 characters on 3.1 Flash, 6 objects +
/// 5 characters + 3 style references on 3 Pro. The catalog capped them at 3.
/// @see <https://ai.google.dev/gemini-api/docs/generate-content/image-generation#use-14-images> (2026-09-11)
#[test]
fn gemini_3_image_models_accept_fourteen_reference_images() {
    let reg = registry();
    for id in ["google/gemini-3.1-flash-image", "google/gemini-3.1-flash-lite-image", "google/gemini-3-pro-image"] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        let refs = schema.ref_inputs.as_ref().unwrap_or_else(|| panic!("{id} declares no ref_inputs"));
        assert_eq!(refs.max_total, 14, "{id} ref_inputs.max_total");
        let init = refs.roles.get("init").unwrap_or_else(|| panic!("{id} declares no init role"));
        assert_eq!(init.max_count, 14, "{id} init.max_count");
    }
}

/// Gemini Nano Banana 3 (GA 2026-12-08): its table lists the 14 ratios at 1K,
/// 2K, 4K and 8K (8K "requires additional upsampling time": a 300 s client
/// timeout, past litegen's 120 s vendor timeout, so it is not offered); "512px
/// (0.5K) resolution (not supported on Gemini Nano Banana 3 …)".
/// `imageConfig.background` is "Available only on Gemini Nano Banana 3". A hard
/// mask is "a matching-size binary PNG", "White pixels (> 127) are editable;
/// black pixels (<= 127) remain preserved", inside the "up to 14 images in
/// total". "$0.0336 per 1K image, $0.0504 per 2K image, $0.113 per 4K image".
/// @see <https://aistudio.google.com/docs/image-generation?generate-content=true> (2026-12-23)
/// @see <https://aistudio.google.com/docs/models/gemini-nano-banana-3> (2026-12-23)
#[test]
fn gemini_nano_banana_3_is_carried_with_its_documented_contract() {
    use litegen::capabilities::{MaskConvention, RegionInput};
    let id = "google/gemini-nano-banana-3";
    let reg = registry();
    let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
    assert!(m.capabilities.text_to_image && m.capabilities.image_to_image && m.capabilities.inpainting, "{id}: {:?}", m.capabilities);
    let mut ratios = aspect_ratios(&reg, id);
    ratios.sort();
    let mut documented = aspect_ratios(&reg, "google/gemini-nano-banana-2.1");
    documented.sort();
    assert_eq!((ratios.len(), &ratios), (14, &documented), "{id}: the ratios of Nano Banana 2.1's table");
    assert_eq!(enum_values(&reg, id, "resolution"), ["1K", "2K", "4K"], "{id}");
    assert_eq!(enum_values(&reg, id, "background"), ["transparent", "opaque"], "{id}");
    let ri = m.ref_inputs.as_ref().unwrap_or_else(|| panic!("{id} declares no ref_inputs"));
    assert_eq!((ri.max_total, ri.roles["init"].max_count), (14, 14), "{id}: up to 14 images, the mask among them");
    assert_eq!((ri.roles["mask"].max_count, ri.roles["mask"].convention), (1, Some(MaskConvention::WhiteEdits)), "{id}");
    assert!(matches!(m.params.get("region"), Some(ParamSpec::Region(r)) if r.input == RegionInput::Mask), "{id}: a region is drawn as the mask");
    assert!((m.pricing.base_cost_usd - 0.0336).abs() < 1e-9, "{id}: 1K, the default");
    // Google names it the replacement of 3.1 Flash Image (deprecations page).
    let old = reg.get("google/gemini-3.1-flash-image").expect("gemini-3.1-flash-image missing");
    assert_eq!(old.replaced_by.as_deref(), Some(id));
}

/// Of the Gemini rows only Nano Banana 3 takes a background or a mask: both
/// are "Available only on Gemini Nano Banana 3 (`gemini-nano-banana-3`)".
/// @see <https://aistudio.google.com/docs/image-generation?generate-content=true> (2026-12-23)
#[test]
fn only_nano_banana_3_takes_a_background_or_a_mask_at_google() {
    let reg = registry();
    let taking: Vec<&str> = reg
        .all()
        .filter(|m| m.provider == "google")
        .filter(|m| m.params.contains_key("background") || m.ref_inputs.as_ref().is_some_and(|r| r.roles.contains_key("mask")))
        .map(|m| m.id.as_str())
        .collect();
    assert_eq!(taking, ["google/gemini-nano-banana-3"]);
}

/// Nano Banana 3's direct upsampling (`imageConfig.task: "UPSCALE"`), a row of
/// its own as fal's and Runway's upscalers are: "Image-only input (1 to 14
/// images, no text prompt)", one returned per image, so one here; "Setting
/// `aspectRatio` … returns a `400 INVALID_ARGUMENT` error". 2K, Google's
/// default, is the only tier: "Configure a client timeout of 300 seconds or
/// higher for `4K` and `8K` upsampling", past litegen's 120 s. The price is a
/// 2K image's $0.0504 and "Each upsampled input image consumes `1,120` input
/// image tokens" at $1.50 per 1M: $0.00168.
/// @see <https://aistudio.google.com/docs/image-generation?generate-content=true#direct-upsampling> (2026-12-23)
/// @see <https://aistudio.google.com/docs/pricing#gemini-nano-banana-3> (2026-12-23)
#[test]
fn gemini_nano_banana_3_upscale_takes_one_image_and_no_prompt() {
    let id = "google/gemini-nano-banana-3-upscale";
    let reg = registry();
    let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
    assert!(m.capabilities.image_to_image && !m.capabilities.text_to_image && !m.capabilities.inpainting, "{id}: {:?}", m.capabilities);
    assert_eq!((m.prompt.required, m.prompt.max_length), (false, Some(0)), "{id} takes no prompt");
    let ri = m.ref_inputs.as_ref().unwrap_or_else(|| panic!("{id} declares no ref_inputs"));
    let init = &ri.roles["init"];
    assert_eq!((ri.max_total, ri.roles.len(), init.required, init.min_count, init.max_count), (1, 1, true, 1, 1), "{id}: one image");
    assert_eq!(enum_values(&reg, id, "resolution"), ["2K"], "{id}");
    assert_eq!(m.params.len(), 1, "{id}: no ratio, no background");
    assert!((m.pricing.base_cost_usd - 0.05208).abs() < 1e-9, "{id}: $0.0504 + $0.00168");
}

/// The Gemini Developer API's `ImageConfig` has `aspectRatio`, `imageSize`
/// and, for Nano Banana 3, `background` and `task`; python-genai's
/// `_ImageConfig_to_mldev` raises for
/// `person_generation` ("only supported in Gemini Enterprise Agent Platform
/// mode, not in Gemini Developer API mode"). The adapter forwards allowlisted
/// extras into `generationConfig.imageConfig`, so allowlisting it guarantees an
/// unknown-field 400 whenever it is used.
/// @see <https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta> (schemas.ImageConfig, 2026-12-23)
/// @see <https://github.com/googleapis/python-genai/blob/main/google/genai/models.py> (`_ImageConfig_to_mldev`)
#[test]
fn gemini_image_models_do_not_allowlist_the_vertex_only_person_generation() {
    let reg = registry();
    for id in ["google/gemini-3.1-flash-image", "google/gemini-3.1-flash-lite-image", "google/gemini-3-pro-image"] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(
            !schema.extra_allowlist.iter().any(|k| k == "personGeneration"),
            "{id} allowlists personGeneration, which the Gemini Developer API's ImageConfig does not accept"
        );
    }
}

// ─── Ideogram: vendor facts re-read 2026-09-11 (model-drift) ────────────────

/// Ideogram 3.0's `aspect_ratio` enum (`AspectRatioV3`). We advertise `W:H`
/// and the adapter swaps ':' for 'x'; our list omitted 1x2 and 2x1.
/// @see <https://developer.ideogram.ai/openapi.json> (components.schemas.AspectRatioV3), read 2026-09-11
#[test]
fn ideogram_aspect_ratios_are_exactly_the_v3_enum() {
    const V3_RATIOS: [&str; 15] = ["1x3", "3x1", "1x2", "2x1", "9x16", "16x9", "10x16", "16x10", "2x3", "3x2", "3x4", "4x3", "4x5", "5x4", "1x1"];
    let mut theirs: Vec<String> = V3_RATIOS.iter().map(|s| s.to_string()).collect();
    theirs.sort();
    let reg = registry();
    for id in ["ideogram/ideogram-v3", "ideogram/ideogram-v3-turbo", "ideogram/ideogram-v3-quality"] {
        let mut ours: Vec<String> = aspect_ratios(&reg, id).iter().map(|ar| ar.replace(':', "x")).collect();
        ours.sort();
        assert_eq!(ours, theirs, "{id} aspect ratios differ from Ideogram's AspectRatioV3 enum");
    }
}

// ─── Recraft: vendor facts re-read 2026-09-11 (model-drift) ─────────────────

/// The enumerated `size` values a Recraft model advertises.
fn recraft_sizes(reg: &CapabilityRegistry, id: &str) -> Vec<(u32, u32)> {
    let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing from the catalog"));
    match schema.params.get("size") {
        Some(ParamSpec::Size(litegen::capabilities::schema::SizeSpec::Enum(e))) => {
            let mut v = e.values.clone();
            v.sort();
            v
        }
        None => Vec::new(),
        other => panic!("{id} size is {other:?}, expected an enumerated SizeSpec"),
    }
}

/// Recraft V4 / V4.1 raster sizes. We had copied the V2/V3 list, of which only
/// 1024x1024 is valid on V4.1.
/// @see <https://www.recraft.ai/docs/api-reference/appendix.md> ("List of supported image sizes"), read 2026-09-11
#[test]
fn recraft_v4_1_sizes_are_the_v4_table() {
    let mut v4: Vec<(u32, u32)> = vec![
        (1024, 1024),
        (1536, 768),
        (768, 1536),
        (1280, 832),
        (832, 1280),
        (1216, 896),
        (896, 1216),
        (1152, 896),
        (896, 1152),
        (832, 1344),
        (1280, 896),
        (896, 1280),
        (1344, 768),
        (768, 1344),
    ];
    v4.sort();
    // V4, its Utility twin and V4 Styles share the column (2026-12-23).
    for id in ["recraft/recraftv4_1", "recraft/recraftv4", "recraft/recraftv4_1_utility", "recraft/recraftv4_styles"] {
        assert_eq!(recraft_sizes(&registry(), id), v4, "{id}");
    }
}

/// Recraft V4 Pro / V4.1 Pro (2K) raster sizes — none of the V2/V3 sizes we
/// advertised is on this list.
/// @see <https://www.recraft.ai/docs/api-reference/appendix.md> ("List of supported image sizes"), read 2026-09-11
#[test]
fn recraft_v4_1_pro_sizes_are_the_v4_pro_table() {
    let mut pro: Vec<(u32, u32)> = vec![
        (2048, 2048),
        (3072, 1536),
        (1536, 3072),
        (2560, 1664),
        (1664, 2560),
        (2432, 1792),
        (1792, 2432),
        (2304, 1792),
        (1792, 2304),
        (1664, 2688),
        (2560, 1792),
        (1792, 2560),
        (2688, 1536),
        (1536, 2688),
    ];
    pro.sort();
    for id in ["recraft/recraftv4_1_pro", "recraft/recraftv4_pro", "recraft/recraftv4_1_utility_pro", "recraft/recraftv4_styles_pro"] {
        assert_eq!(recraft_sizes(&registry(), id), pro, "{id}");
    }
}

/// Recraft V2 / V3 raster sizes are the Appendix's V2/V3 column, all 14 of it:
/// "Exact size `WxH` … Must be one of the sizes listed for the model; any other
/// value is rejected." The OpenAPI `ImageSize` enum also lists 1707x1024 (10:6),
/// which the column doesn't: the vendor contradicts itself, so the conservative
/// reading (the per-model column) holds.
/// @see <https://www.recraft.ai/docs/api-reference/appendix.md> ("Image sizes"), read 2026-11-03
/// @see <https://external.api.recraft.ai/doc/spec/external-api.yaml> (ImageSize), read 2026-11-03
#[test]
fn recraft_v2_v3_sizes_are_the_v2_v3_table() {
    let mut v2_v3: Vec<(u32, u32)> = vec![
        (1024, 1024),
        (2048, 1024),
        (1024, 2048),
        (1536, 1024),
        (1024, 1536),
        (1365, 1024),
        (1024, 1365),
        (1280, 1024),
        (1024, 1280),
        (1024, 1707),
        (1434, 1024),
        (1024, 1434),
        (1820, 1024),
        (1024, 1820),
    ];
    v2_v3.sort();
    let reg = registry();
    for id in ["recraft/recraftv3", "recraft/recraftv2"] {
        assert_eq!(recraft_sizes(&reg, id), v2_v3, "{id}");
    }
}

/// Recraft V4.1 Flash V2 (2026-11-16), which "Replaced V4.1 Flash" with the
/// same contract and price: "The fastest and cheapest Recraft API model …
/// Raster only, no styles.", prompt "Up to 10,000 characters", the 1K sizes of
/// V4.1, `random_seed` and `controls.colors`; "Not supported by Flash V2:
/// `style`, `style_id`, `style_match`, style references, `negative_prompt`,
/// and `text_layout`."; "\$0.007".
/// @see <https://www.recraft.ai/docs/api-reference/models/recraft-v4-1-flash-v2.md> (2026-12-23)
/// @see <https://www.recraft.ai/docs/api-reference/pricing.md> (2026-12-23)
#[test]
fn recraft_v4_1_flash_is_carried_with_its_documented_contract() {
    use litegen::capabilities::schema::SizeSpec;
    let reg = registry();
    let v41 = reg.get("recraft/recraftv4_1").expect("recraftv4_1 missing");
    let id = "recraft/recraftv4_1_flash_v2";
    let flash = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
    assert!((flash.pricing.base_cost_usd - 0.007).abs() < 1e-9, "{id}");
    assert!(flash.capabilities.text_to_image && !flash.capabilities.image_to_image, "{id}: generate image only");
    assert_eq!(flash.prompt.max_length, Some(10000), "{id}");
    for k in ["style", "negative_prompt"] {
        assert!(!flash.params.contains_key(k), "{id} takes no {k}");
    }
    assert_eq!(flash.extra_allowlist, ["controls", "zdr"], "{id}: no style_id on Flash");
    assert!(matches!(flash.params.get("seed"), Some(ParamSpec::Seed(_))) && flash.params.contains_key("palette"), "{id}");
    match (flash.params.get("size"), v41.params.get("size")) {
        (Some(ParamSpec::Size(SizeSpec::Enum(a))), Some(ParamSpec::Size(SizeSpec::Enum(b)))) => assert_eq!(a.values, b.values, "{id}: the 1K table"),
        other => panic!("{id}: {other:?}"),
    }
}

/// Recraft's other generation models (carried 2026-12-23), all "`prompt` …
/// Up to 10,000 characters" on `POST /v1/images/generations`: V4, V4.1 Utility
/// and V4 Styles, each raster or vector, 1K or Pro (2K). "Not supported by V4:
/// `negative_prompt`, `style` (curated styles), `text_layout`", as on V4.1.
///
/// Prices, one table a family: V4 $0.04 / $0.08, Pro $0.25 / $0.30; V4.1
/// Utility $0.035 / $0.08, Pro $0.21 / $0.30; V4 Styles $0.035 / $0.05, Pro
/// $0.10 / $0.12, and "Generating with style references also creates a style,
/// which adds \$0.005 per request."
/// @see <https://www.recraft.ai/docs/api-reference/pricing.md> (2026-12-23)
/// @see <https://www.recraft.ai/docs/api-reference/models/recraft-v4-styles.md> (2026-12-23)
#[test]
fn recraft_v4_utility_and_styles_rows_are_carried_at_recrafts_prices() {
    let reg = registry();
    for (family, prices) in
        [("recraftv4", [0.04, 0.08, 0.25, 0.30]), ("recraftv4_1_utility", [0.035, 0.08, 0.21, 0.30]), ("recraftv4_styles", [0.035, 0.05, 0.10, 0.12])]
    {
        for (suffix, usd) in ["", "_vector", "_pro", "_pro_vector"].into_iter().zip(prices) {
            let id = format!("recraft/{family}{suffix}");
            let m = reg.get(&id).unwrap_or_else(|| panic!("{id} missing"));
            assert!(m.capabilities.text_to_image && !m.capabilities.image_to_image, "{id}");
            assert!((m.pricing.base_cost_usd - usd).abs() < 1e-9, "{id}: {} (want {usd})", m.pricing.base_cost_usd);
            assert_eq!(m.prompt.max_length, Some(10000), "{id}");
            assert!(["style", "negative_prompt", "layout"].iter().all(|k| !m.params.contains_key(*k)), "{id}: V2 / V3 parameters");
            assert_eq!(m.extra_allowlist, ["style_id", "style_match", "controls", "zdr"], "{id}");
            assert_eq!(m.params.contains_key("size"), !suffix.contains("vector"), "{id}: vectors take a ratio only");
            assert_eq!(m.tags.iter().any(|t| t == "vector"), suffix.contains("vector"), "{id}");
            if family == "recraftv4_styles" {
                let refs = m.ref_inputs.as_ref().unwrap_or_else(|| panic!("{id} takes no style references"));
                assert_eq!((refs.max_total, refs.roles["style"].max_count), (10, 10), "{id}: \"1 to 10\" references");
                let got = quote_with_roles(&reg, &id, serde_json::json!({}), &["style", "style"]);
                assert!((got - usd - 0.005).abs() < 1e-9, "{id} with two references: {got}");
            } else {
                assert!(m.ref_inputs.is_none(), "{id}");
            }
        }
    }
}

/// Recraft's image tools (carried 2026-12-23), one endpoint and one price each:
/// inpainting, background generation and outpainting $0.04 (raster, V3; "Up
/// to 1,000 characters"), Erase region $0.002, Vectorization $0.01 and
/// Vectorizer Pro $0.04, Crisp upscale $0.004, Creative upscale $0.25, Enhance
/// details $0.21, Remix image $0.04. All but the first three take no prompt.
/// The mask's "Pure white pixels (`255`) are regenerated". Outpaint adds "from 0
/// to 4096" pixels a side.
/// @see <https://www.recraft.ai/docs/api-reference/pricing.md> (2026-12-23)
/// @see <https://www.recraft.ai/docs/api-reference/tools/inpainting.md> (2026-12-23)
/// @see <https://www.recraft.ai/docs/api-reference/tools/outpainting.md> (2026-12-23)
#[test]
fn recraft_image_tools_are_carried_at_recrafts_prices() {
    use litegen::capabilities::MaskConvention;
    let reg = registry();
    for (tool, usd, prompted, masked) in [
        ("inpaint", 0.04, true, true),
        ("generate-background", 0.04, true, true),
        ("outpaint", 0.04, true, false),
        ("erase-region", 0.002, false, true),
        ("vectorize", 0.01, false, false),
        ("vectorize-pro", 0.04, false, false),
        ("upscale-crisp", 0.004, false, false),
        ("upscale-creative", 0.25, false, false),
        ("enhance-details", 0.21, false, false),
        ("remix", 0.04, false, false),
    ] {
        let id = format!("recraft/{tool}");
        let m = reg.get(&id).unwrap_or_else(|| panic!("{id} missing"));
        assert!((m.pricing.base_cost_usd - usd).abs() < 1e-9, "{id}: {} (want {usd})", m.pricing.base_cost_usd);
        assert!(m.capabilities.image_to_image && !m.capabilities.text_to_image, "{id} works on an image");
        assert_eq!((m.prompt.required, m.prompt.max_length), (prompted, Some(if prompted { 1000 } else { 0 })), "{id}");
        let refs = m.ref_inputs.as_ref().unwrap_or_else(|| panic!("{id} takes no image"));
        assert!(refs.roles["init"].required, "{id}");
        assert_eq!(refs.roles.get("mask").map(|r| r.convention), masked.then_some(Some(MaskConvention::WhiteEdits)), "{id}");
        assert!(m.extra_allowlist.iter().any(|k| k == "zdr"), "{id}");
    }
    assert!(matches!(reg.get("recraft/outpaint").unwrap().params.get("expand"), Some(ParamSpec::Expand(e)) if e.required && e.max_px == Some(4096)));
    assert_eq!(reg.get("recraft/remix").unwrap().string_default("aspect_ratio"), Some("1:1"), "Remix requires a size");
}

/// V3's image to image (`POST /v1/images/imageToImage`): an init image with
/// `strength` "from `0` to `1`. `0` is almost identical", at $0.04 raster and
/// $0.08 vector, the text-to-image rate. "The image-to-image price is for
/// V3.", so no V4 row takes one.
/// @see <https://www.recraft.ai/docs/api-reference/tools/image-to-image.md> (2026-12-23)
/// @see <https://www.recraft.ai/docs/api-reference/pricing.md> (2026-12-23)
#[test]
fn recraft_v3_alone_makes_an_image_from_an_image_and_a_prompt() {
    let reg = registry();
    for m in reg.for_provider("recraft").filter(|m| m.capabilities.text_to_image) {
        let v3 = ["recraft/recraftv3", "recraft/recraftv3_vector"].contains(&m.id.as_str());
        assert_eq!(m.capabilities.image_to_image, v3, "{}", m.id);
        assert_eq!(m.ref_inputs.as_ref().is_some_and(|r| r.roles.contains_key("init")), v3, "{}", m.id);
        assert_eq!(m.params.contains_key("strength"), v3, "{}", m.id);
    }
}

/// Every Recraft generation model takes an aspect ratio as `size: "w:h"`, the
/// Appendix's 14 ratios: "**Aspect ratio** `w:h`, for example `16:9`. Works
/// with every model. Prefer it." Vector models take only that form.
/// @see <https://www.recraft.ai/docs/api-reference/appendix.md> ("Image sizes"), read 2026-11-03
#[test]
fn every_recraft_generation_model_takes_the_appendix_aspect_ratios() {
    use litegen::capabilities::ParamSpec;
    let ratios = ["1:1", "2:1", "1:2", "3:2", "2:3", "4:3", "3:4", "5:4", "4:5", "6:10", "14:10", "10:14", "16:9", "9:16"];
    let reg = registry();
    // The text-to-image rows; remove- and replace-background take an image.
    for m in reg.for_provider("recraft").filter(|m| m.capabilities.text_to_image) {
        match m.params.get("aspect_ratio") {
            Some(ParamSpec::AspectRatio(a)) => assert_eq!(a.allowed, ratios, "{}", m.id),
            other => panic!("{} takes no aspect_ratio: {other:?}", m.id),
        }
    }
}

/// Maximum prompt length: 10000 for every V4 / V4.1 model, 1000 for V2 / V3.
/// @see <https://www.recraft.ai/docs/api-reference/appendix.md> ("Maximum prompt length"), read 2026-09-11
#[test]
fn recraft_prompt_limits_match_the_appendix() {
    let reg = registry();
    for (id, limit) in [
        ("recraft/recraftv4_1", 10000),
        ("recraft/recraftv4_1_pro", 10000),
        ("recraft/recraftv3", 1000),
        ("recraft/recraftv3_vector", 1000),
        ("recraft/recraftv2", 1000),
    ] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(schema.prompt.max_length, Some(limit), "{id} prompt max_length");
    }
}

/// `negative_prompt` is a V2 / V3 parameter: declared on V2 (which lacked it),
/// not on V4.1 (which had it).
/// @see <https://www.recraft.ai/docs/api-reference/endpoints.md> (Generate image → Parameters), read 2026-09-11
#[test]
fn recraft_negative_prompt_is_declared_exactly_on_v2_v3() {
    let reg = registry();
    for id in ["recraft/recraftv3", "recraft/recraftv3_vector", "recraft/recraftv2"] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(schema.params.contains_key("negative_prompt"), "{id} should declare negative_prompt");
    }
    for id in ["recraft/recraftv4_1", "recraft/recraftv4_1_pro"] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(!schema.params.contains_key("negative_prompt"), "{id} declares negative_prompt, which Recraft documents for V2 / V3 models only");
    }
}

/// `text_layout` is "V3 models only".
/// @see <https://www.recraft.ai/docs/api-reference/endpoints.md> (Generate image → Parameters), read 2026-09-11
#[test]
fn recraft_text_layout_is_only_allowlisted_on_v3() {
    let reg = registry();
    for m in reg.for_provider("recraft") {
        if m.extra_allowlist.iter().any(|k| k == "text_layout") {
            assert!(m.id.starts_with("recraft/recraftv3"), "{} allowlists text_layout, a V3-only parameter", m.id);
        }
    }
}

/// V4.1 takes styles through `style_id` / style references only; the curated
/// `style` names (and substyles) are the V2 / V3 system. The adapter already
/// never forwards `style` to V4.x, so advertising it promised a no-op.
/// @see <https://www.recraft.ai/docs/api-reference/models/recraft-v4-1.md> ("Styles: Apply via style_id or attached style references")
/// @see <https://www.recraft.ai/docs/api-reference/styles.md>, read 2026-09-11
#[test]
fn recraft_v4_1_declares_no_curated_style() {
    let reg = registry();
    for id in ["recraft/recraftv4_1", "recraft/recraftv4_1_pro"] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(!schema.params.contains_key("style"), "{id} advertises a curated `style`");
        assert!(!schema.extra_allowlist.iter().any(|k| k == "substyle"), "{id} allowlists substyle");
        assert!(schema.extra_allowlist.iter().any(|k| k == "style_id"), "{id} must keep style_id, its only style input");
    }
}

// ─── Vidu: vendor facts re-read 2026-09-11 (model-drift) ────────────────────

/// Q1 now takes 3:4 and 4:3 ("Accepted values: 16:9, 9:16, 3:4, 4:3, 1:1",
/// text2video; reference2video the same plus auto); vidu2.0, which no
/// endpoint page documents any more, keeps 16:9, 9:16 and 1:1.
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q1/text-to-video.md> (2026-10-30)
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q1/reference-to-video.md> (2026-10-30)
#[test]
fn vidu_3_4_and_4_3_are_only_advertised_for_q1_and_q2_models() {
    let reg = registry();
    let ratios = aspect_ratios(&reg, "vidu/vidu2.0");
    assert!(!ratios.is_empty(), "vidu/vidu2.0 declares no aspect ratios");
    for ar in ratios {
        assert!(["16:9", "9:16", "1:1"].contains(&ar.as_str()), "vidu/vidu2.0 allows {ar:?}");
    }
    let mut q1 = aspect_ratios(&reg, "vidu/viduq1");
    q1.sort();
    assert_eq!(q1, ["16:9", "1:1", "3:4", "4:3", "9:16"]);
    for ar in aspect_ratios(&reg, "vidu/viduq2-pro") {
        assert!(["16:9", "9:16", "3:4", "4:3", "1:1"].contains(&ar.as_str()), "vidu/viduq2-pro allows {ar:?}, not in reference2video's aspect_ratio list");
    }
}

/// No current Vidu page documents `style`: Q1's text2video body is model,
/// prompt, duration, seed, aspect_ratio, resolution, audio, payload,
/// off_peak, watermark, wm_position, wm_url, meta_data and callback_url.
/// `off_peak` is allowlisted nowhere: "Tasks submitted in off-peak mode will
/// be generated within 48 hours", while litegen fails a job still running
/// after 2 hours (and bills it). Q2's bodies have no `bgm` or
/// `movement_amplitude`.
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q1/text-to-video.md> (2026-10-30)
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q2/image-to-video.md> (2026-10-30)
#[test]
fn vidu_rows_allowlist_only_fields_their_bodies_take() {
    let reg = registry();
    for m in reg.for_provider("vidu") {
        for k in ["style", "off_peak"] {
            assert!(!m.extra_allowlist.iter().any(|a| a == k), "{} allowlists `{k}`", m.id);
        }
    }
    // E4a: `callback_url` was their only key, and it is litegen's.
    for id in ["vidu/viduq2-pro", "vidu/viduq2-pro-fast"] {
        assert!(reg.get(id).unwrap().extra_allowlist.is_empty(), "{id}");
    }
}

/// E4b, N3: a price compares the extra it reads exactly as sent, so every
/// extra a pricing rule reads is typed (`true` and `"true"` are not one
/// value): fal/hyper3d-rodin `addons`, runway/ideogram_4_5 `preciseEdit`,
/// runway/seedance2_5 `draft`, pixverse/v5.5 `generate_multi_clip_switch`.
#[test]
fn every_extra_a_price_reads_is_typed() {
    let reg = registry();
    let mut read = Vec::new();
    for m in reg.all() {
        let served = serde_json::to_value(m).unwrap();
        for rule in &m.pricing.variable_pricing {
            for key in rule.when.keys().filter_map(|k| k.strip_prefix("extra.")) {
                let kind = served["extra_params"][key]["kind"].as_str().map(str::to_string);
                read.push((m.id.clone(), key.to_string(), kind));
            }
        }
    }
    read.sort();
    // A row may read one key in several rules.
    read.dedup();
    let want: Vec<(String, String, Option<String>)> = [
        ("alibaba/happywan-prime", "dynamic_range", "string"),
        ("alibaba/happywan-prime-edit-video", "dynamic_range", "string"),
        ("alibaba/happywan-prime-extend-video", "dynamic_range", "string"),
        ("alibaba/z-image-turbo", "prompt_extend", "bool"),
        ("bfl/flux-3-extend-video", "draft", "bool"),
        ("bfl/flux-3-video", "draft", "bool"),
        ("bfl/flux-3.1-video", "mode", "string"),
        ("fal/happy-wan-prime", "hdr", "bool"),
        ("fal/happy-wan-prime-edit-video", "hdr", "bool"),
        ("fal/happy-wan-prime-extend-video", "hdr", "bool"),
        ("fal/hi3d-v3", "resolution", "string"),
        ("fal/hyper3d-rodin", "addons", "string"),
        ("fal/kling-image-v4-long", "length", "string"),
        ("fal/kling-v4-edit-video", "hdr", "bool"),
        ("fal/kling-video-v4", "hdr", "bool"),
        ("fal/krea-3", "reasoning_level", "string"),
        ("fal/meshy-v7.5", "geometry_resolution", "string"),
        ("fal/nano-banana-2", "enable_image_search", "bool"),
        ("fal/nano-banana-2", "enable_web_search", "bool"),
        ("fal/nano-banana-2", "thinking_level", "string"),
        ("fal/nano-banana-pro", "enable_web_search", "bool"),
        ("fal/seed3d-v3", "geometry_quality", "string"),
        ("fal/trellis-2", "resolution", "int"),
        ("fal/trellis-2-retexture", "resolution", "int"),
        ("fal/tripo-h3.1", "geometry_quality", "string"),
        ("fal/tripo-h3.1", "texture_quality", "string"),
        ("fal/tripo-h3.1-multiview", "geometry_quality", "string"),
        ("fal/tripo-h3.1-multiview", "texture_quality", "string"),
        ("fal/tripo-h3.5", "geometry_quality", "string"),
        ("fal/tripo-h3.5", "texture_quality", "string"),
        ("fal/tripo-p2", "texture_quality", "string"),
        ("fal/z-image-turbo", "enable_prompt_expansion", "bool"),
        ("ideogram/ideogram-3-transparent", "upscale_factor", "string"),
        ("kling/video-kling-v4", "dynamic_range", "string"),
        ("meshy/meshy-7.1", "geometry_resolution", "string"),
        ("meshy/meshy-7.5", "geometry_resolution", "string"),
        ("pixverse/v5.5", "generate_multi_clip_switch", "bool"),
        ("replicate/flux-2-dev", "go_fast", "bool"),
        ("replicate/flux-3-video", "draft", "bool"),
        ("runway/happywan_prime", "dynamicRange", "string"),
        ("runway/ideogram_4_5", "preciseEdit", "bool"),
        ("runway/kling_4", "hdr", "bool"),
        ("runway/minimax_h3_image", "highspeed", "bool"),
        ("runway/seedance2_5", "draft", "bool"),
        ("runway/trellis_2", "resolution", "int"),
        ("runway/tripo3d_h3_1", "geometryQuality", "string"),
        ("runway/tripo3d_h3_1", "textureQuality", "string"),
        ("runway/tripo3d_h3_5", "geometryQuality", "string"),
        ("runway/tripo3d_h3_5", "textureQuality", "string"),
        ("tokenhub/kling-image-v4-long", "length", "string"),
        ("tokenhub/kling-video-v4", "dynamic_range", "string"),
        ("tripo/h3.1", "geometry_quality", "string"),
        ("tripo/h3.1", "texture_quality", "string"),
        ("tripo/h3.5", "geometry_quality", "string"),
        ("tripo/h3.5", "texture_quality", "string"),
        ("tripo/p1", "texture_quality", "string"),
        ("tripo/p2", "texture_quality", "string"),
        ("tripo/texture", "texture_quality", "string"),
    ]
    .iter()
    .map(|(id, key, kind)| (id.to_string(), key.to_string(), Some(kind.to_string())))
    .collect();
    assert_eq!(read, want);
}

/// E4c: `safety_tolerance` is a string on fal's FLUX.1 [pro] and FLUX.2 rows
/// ("1"-"6", "1"-"5"), an integer on fal's FLUX 3 rows (0-4), and an
/// integer on BFL (0-4, 0-5 or 0-6, per model generation) and Replicate. A
/// client cannot tell from the name, so each row types it as its own endpoint
/// takes it.
#[test]
fn safety_tolerance_is_typed_as_each_vendor_takes_it() {
    let reg = registry();
    let mut seen = 0;
    for m in reg.all().filter(|m| m.provider != "mock" && m.extra_allowlist.iter().any(|k| k == "safety_tolerance")) {
        let t = serde_json::to_value(m).unwrap()["extra_params"]["safety_tolerance"].clone();
        let want = match m.id.as_str() {
            // FLUX1.1 [pro] ultra, its Redux twins and FLUX.1 [pro] Fill: the same "1"-"6"
            // enum in each endpoint's queue spec (model-drift review, 2026-11-16).
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-pro/v1.1-ultra> (2026-11-16)
            "fal/flux-pro"
            | "fal/flux-kontext-pro"
            | "fal/flux-kontext-max"
            | "fal/flux-pro-1.1-ultra"
            | "fal/flux-pro-1.1-redux"
            | "fal/flux-pro-1.1-ultra-redux"
            | "fal/flux-pro-fill" => {
                serde_json::json!({ "kind": "string", "enum_values": ["1", "2", "3", "4", "5", "6"], "default": "2" })
            }
            // Veo 3.1 on fal: "1 is the most strict (blocks most content), 6 is the least strict."
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/veo3.1> (2026-12-23)
            id if id.starts_with("fal/veo-3.1") => serde_json::json!({ "kind": "string", "enum_values": ["1", "2", "3", "4", "5", "6"], "default": "4" }),
            "fal/flux-2-pro" | "fal/flux-2-max" | "fal/flux-2-flex" => {
                serde_json::json!({ "kind": "string", "enum_values": ["1", "2", "3", "4", "5"], "default": "2" })
            }
            id if id.starts_with("fal/flux-3-") || id.starts_with("fal/flux-3.1-") => serde_json::json!({ "kind": "int", "min": 0, "max": 4, "default": 2 }),
            // BFL's errors page: "0–4 | FLUX 3 Video (all modes), FLUX 3 Image, FLUX 3.1 Image, and
            // FLUX 3.1 Video", "0–5 | FLUX.2 endpoints …", "0–6 | FLUX.1-generation endpoints"; "Sending
            // a value above the endpoint's maximum returns a `422` validation error." (6 everywhere for
            // an organization with "an approved organization moderation policy".)
            // @see <https://docs.bfl.ml/api_integration/errors.md> (2026-12-23)
            // @see <https://api.bfl.ai/openapi.json> (each endpoint's safety_tolerance, 2026-12-23)
            id if id.starts_with("bfl/flux-3") => serde_json::json!({ "kind": "int", "min": 0, "max": 4, "default": 2 }),
            id if id.starts_with("bfl/flux-2-") => serde_json::json!({ "kind": "int", "min": 0, "max": 5, "default": 2 }),
            id if id.starts_with("bfl/") => serde_json::json!({ "kind": "int", "min": 0, "max": 6, "default": 2 }),
            "replicate/flux-3-image" => serde_json::json!({ "kind": "int", "min": 0, "max": 4 }),
            "replicate/flux-3.1-image" | "replicate/flux-3-video" => serde_json::json!({ "kind": "int", "min": 0, "max": 4, "default": 2 }),
            // Each model's own schema page on Replicate (2026-12-23): FLUX.2 [pro], [max] and
            // [flex] 1-5, FLUX.1 Kontext 0-6, the other FLUX.1 models 1-6.
            id if id.starts_with("replicate/flux-2-") => serde_json::json!({ "kind": "int", "min": 1, "max": 5, "default": 2 }),
            id if id.starts_with("replicate/flux-kontext-") => serde_json::json!({ "kind": "int", "min": 0, "max": 6, "default": 2 }),
            id if id.starts_with("replicate/") => serde_json::json!({ "kind": "int", "min": 1, "max": 6, "default": 2 }),
            // Google's on fal: "enum": ["1", "2", "3", "4", "5", "6"], "default": "4"
            // (fal.ai/api/openapi, google/nano-banana-3 and its siblings, 2026-12-23).
            id if id.starts_with("fal/nano-banana-") => serde_json::json!({ "kind": "string", "enum_values": ["1", "2", "3", "4", "5", "6"], "default": "4" }),
            id => panic!("{id} allowlists safety_tolerance; say how its endpoint takes it"),
        };
        // The served spec carries `values: []`-style empties only when set.
        let got: serde_json::Map<String, serde_json::Value> =
            t.as_object().cloned().unwrap_or_default().into_iter().filter(|(_, v)| !v.is_null() && v != &serde_json::json!([])).collect();
        assert_eq!(serde_json::Value::Object(got), want, "{}", m.id);
        seen += 1;
    }
    assert!(seen > 20, "only {seen}: the catalog isn't all here");
}

/// E4c: every key a vendor row allowlists is typed in `extra_params`, from
/// evidence in the repo (a drift snapshot of the vendor's schema, the row's
/// own comment quoting the vendor, or the adapter and its tests), except
/// these: values that are JSON objects or integer lists, which no extra kind
/// describes. The mock rows stay untyped: they test passthrough of any value.
#[test]
fn every_allowlisted_extra_is_typed_or_named_untyped() {
    const UNTYPED: &[(&str, &str)] = &[
        ("background_color", "an object {r, g, b} (fal Recraft V4)"),
        ("bbox_condition", "an integer list, and on Gen-2.5 an object (fal Rodin)"),
        ("color_palette", "an object (Ideogram 3.0)"),
        ("controls", "an object (Recraft)"),
        ("contentModeration", "an object (Runway)"),
        ("providerSettings", "an object (Runway)"),
        ("optimize_prompt_options", "an object (TokenHub Seedream)"),
        ("use_search_tool", "an object (TokenHub Hunyuan)"),
        ("reference_audios", "a list of objects, each {voice_id} (xAI Grok Imagine Video 1.5)"),
    ];
    let reg = registry();
    let (mut typed, mut missing) = (0, Vec::new());
    for m in reg.all().filter(|m| m.provider != "mock") {
        let served = serde_json::to_value(m).unwrap();
        for key in &m.extra_allowlist {
            if served["extra_params"][key]["kind"].is_string() {
                typed += 1;
            } else if !UNTYPED.iter().any(|(k, _)| k == key) {
                missing.push(format!("{} {key}", m.id));
            }
        }
    }
    assert!(missing.is_empty(), "allowlisted with no type:\n{}", missing.join("\n"));
    assert!(typed > 100, "only {typed}: the catalog isn't all here, or says nothing of the types");
}

/// Every model says what it does: an agent chooses from `list_models` by its
/// name, price and description.
#[test]
fn every_model_says_what_it_does() {
    let silent: Vec<String> = registry().all().filter(|m| m.description.trim().is_empty()).map(|m| m.id.clone()).collect();
    assert!(silent.is_empty(), "models with no description: {silent:?}");
}

/// D2: a param description is a whole sentence. In a YAML flow mapping a
/// plain scalar ends at ", ", so an unquoted description with a comma was cut
/// there (and the rest became a key); the twelve such lines are quoted.
#[test]
fn every_param_description_is_a_whole_sentence() {
    let reg = registry();
    let mut cut = Vec::new();
    for m in reg.all() {
        for (name, spec) in &m.params {
            let v = serde_json::to_value(spec).unwrap();
            if let Some(d) = v["description"].as_str() {
                if !d.trim_end().ends_with(['.', ')', '!', '?', '"', '\'', '\u{201d}', '\u{2019}']) {
                    cut.push(format!("{} {name}: {d:?}", m.id));
                }
            }
        }
    }
    cut.sort();
    assert!(cut.is_empty(), "{} descriptions end mid-sentence:\n{}", cut.len(), cut.join("\n"));
}

/// viduq2-pro: 540p/720p/1080p and 1-10s on img2video, start-end2video and
/// reference2video (start-end2video went from 1-8s to 1-10s by 2026-10-12).
/// img2video, where a lone first frame routes, caps the prompt at 2000
/// characters (5000 elsewhere); one limit serves every endpoint.
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q2/image-to-video.md>
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q2/start-end-to-video.md>
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q2/reference-to-video.md>, read 2026-10-12
#[test]
fn every_vidu_row_takes_whole_seconds() {
    // C5: "| `duration` | `integer` |" on every Vidu page. Declared in whole
    // seconds, a fraction is rounded before the price — never billed as 5.5 s
    // and sent as 5.
    let reg = registry();
    let vidu: Vec<_> = reg.served().into_iter().filter(|m| m.provider == "vidu" && m.media_type == MediaType::Video).collect();
    assert!(!vidu.is_empty());
    for m in &vidu {
        assert!(matches!(m.params.get("duration_seconds"), Some(ParamSpec::Int(_))), "{}: {:?}", m.id, m.params.get("duration_seconds"));
    }
}

/// vidu2.0 sends a lone first frame to img2video, whose page says "Note 1:
/// Maximum length of **2000 characters**" for `prompt` (model-drift review,
/// 2026-11-16; the row allowed 5000).
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-2-0/image-to-video.md> (2026-11-16)
#[test]
fn vidu_2_0_prompt_is_capped_at_img2video_2000() {
    let reg = registry();
    let m = reg.get("vidu/vidu2.0").expect("vidu/vidu2.0 missing");
    assert_eq!(m.prompt.max_length, Some(2000), "img2video caps the vidu2.0 prompt at 2000");
}

#[test]
fn vidu_q2_pro_duration_and_resolution_hold_on_every_endpoint() {
    let reg = registry();
    let schema = reg.get("vidu/viduq2-pro").expect("viduq2-pro missing");
    match schema.params.get("duration_seconds") {
        Some(ParamSpec::Int(f)) => {
            assert_eq!(f.min, Some(1), "viduq2-pro accepts 1s clips");
            assert_eq!(f.max, Some(10), "every viduq2-pro endpoint goes to 10s");
        }
        other => panic!("viduq2-pro duration_seconds is {other:?}"),
    }
    assert_eq!(schema.prompt.max_length, Some(2000), "img2video caps the viduq2-pro prompt at 2000");
    assert_eq!(enum_values(&reg, "vidu/viduq2-pro", "resolution"), vec!["540p".to_string(), "720p".to_string(), "1080p".to_string()], "viduq2-pro resolutions");
}

/// A Vidu Q2 clip costs what Vidu charges for each of its seconds: the first,
/// the second where it has a price of its own, and every later one. Credits are
/// $0.005.
/// @see <https://platform.vidu.com/docs/pricing.md> (2026-12-23) — "Image-to-video & First-last frame | Q2-pro | 540P | 8
///   credits for the 1st second, 10 credits for the 2nd second, +5 credits/second starting from the 3rd second"
#[test]
fn a_vidu_q2_clip_costs_what_vidu_charges_for_each_of_its_seconds() {
    let reg = registry();
    let (text, frame, reference) = (&[][..], &["first_frame"][..], &["reference"][..]);
    let mut wrong = Vec::new();
    for (id, roles, resolution, [first, second, later]) in [
        ("vidu/viduq2-turbo", frame, "540p", [6, 2, 2]),
        ("vidu/viduq2-turbo", frame, "720p", [8, 10, 10]),
        ("vidu/viduq2-turbo", frame, "1080p", [35, 10, 10]),
        ("vidu/viduq2-pro", frame, "540p", [8, 10, 5]),
        ("vidu/viduq2-pro", frame, "720p", [15, 10, 10]),
        ("vidu/viduq2-pro", frame, "1080p", [55, 15, 15]),
        ("vidu/viduq2-pro-fast", frame, "720p", [8, 2, 2]),
        ("vidu/viduq2-pro-fast", frame, "1080p", [16, 4, 4]),
        ("vidu/viduq2", text, "540p", [10, 2, 2]),
        ("vidu/viduq2", text, "720p", [15, 5, 5]),
        ("vidu/viduq2", text, "1080p", [20, 10, 10]),
        ("vidu/viduq2-pro", reference, "540p", [20, 5, 5]),
        ("vidu/viduq2-pro", reference, "720p", [30, 5, 5]),
        ("vidu/viduq2-pro", reference, "1080p", [85, 10, 10]),
    ] {
        let row = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        let Some(ParamSpec::Int(length)) = row.params.get("duration_seconds") else { panic!("{id}: no length") };
        for seconds in length.min.unwrap()..=length.max.unwrap() {
            let credits: i64 = (1..=seconds)
                .map(|second_no| match second_no {
                    1 => first,
                    2 => second,
                    _ => later,
                })
                .sum();
            let (got, want) =
                (quote_with_roles(&reg, id, serde_json::json!({ "resolution": resolution, "duration_seconds": seconds }), roles), credits as f64 * 0.005);
            if (got - want).abs() > 1e-9 {
                wrong.push(format!("{id} {roles:?} {resolution}, {seconds} s: ${got:.3}; Vidu charges {credits} credits, ${want:.3}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// ─── PixVerse: vendor facts re-read 2026-09-11 (model-drift) ────────────────

/// `generate_audio_switch` is "Supported in v5.5/v5.6/v6/c1 models"; v5 and
/// below get audio through sound_effect_* instead.
/// @see <https://docs.platform.pixverse.ai/text-to-video-generation-13016634e0.md>
/// @see <https://docs.platform.pixverse.ai/image-to-video-generation-13016633e0.md>, read 2026-09-11
#[test]
fn pixverse_generate_audio_switch_is_not_allowlisted_below_v5_5() {
    let reg = registry();
    for id in ["pixverse/v3.5", "pixverse/v4.5", "pixverse/v5"] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(
            !schema.extra_allowlist.iter().any(|k| k == "generate_audio_switch"),
            "{id} allowlists generate_audio_switch, which PixVerse supports from v5.5 up"
        );
    }
}

// ─── Kling: vendor facts re-read 2026-09-11 (model-drift) ──────────────────

// ─── Luma: vendor feature audit, 2026-11-03 ─────────────────────────────────

/// Photon (`POST /generations/image`): "format … The format of the image",
/// the ImageFormat enum `jpg | png` ("default": "jpg"). PixelGenie L9's
/// "Luma always returns JPEG" no longer holds, so the rows offer both, and
/// `format` is litegen's to send (never an extra).
/// @see <https://docs.lumalabs.ai/reference/generateimage.md> (2026-11-03)
#[test]
fn luma_photon_returns_jpeg_or_png() {
    let reg = registry();
    for id in ["luma/photon-1", "luma/photon-flash-1"] {
        let mut formats = enum_values(&reg, id, "output_format");
        formats.sort();
        assert_eq!(formats, ["jpeg", "png"], "{id}: ImageFormat jpg | png");
        let schema = reg.get(id).unwrap();
        assert!(!schema.extra_allowlist.iter().any(|k| k == "format"), "{id}: format is derived from output_format");
    }
}

// ─── Luma: vendor facts re-read 2026-09-11 (model-drift) ────────────────────

/// The three video rows that resolve to a Dream Machine model we can call
/// (luma/dream-machine is sent as ray-2).
const LUMA_DREAM_MACHINE_VIDEO: [&str; 3] = ["luma/dream-machine", "luma/ray-2", "luma/ray-flash-2"];

/// `VideoModelOutputDuration`: "5s" | "9s" — 3s is not a value, and a 3.0
/// floor let `"3s"` through to the vendor.
/// @see <https://docs.lumalabs.ai/reference/creategeneration> (read 2026-09-11)
#[test]
fn luma_video_duration_bounds_are_the_documented_values() {
    let reg = registry();
    for id in LUMA_DREAM_MACHINE_VIDEO {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        match schema.params.get("duration_seconds") {
            Some(ParamSpec::Float(f)) => {
                assert_eq!(f.min, Some(5.0), "{id}: the shortest Luma duration is 5s");
                assert_eq!(f.max, Some(9.0), "{id}: the longest Luma duration is 9s");
            }
            other => panic!("{id} duration_seconds is {other:?}"),
        }
    }
}

/// `VideoModelOutputResolution`: 540p | 720p | 1080p | 4k, for both ray-2 and
/// ray-flash-2 ("possible values for resolution: 540p, 720p, 1080p, 4k").
/// @see <https://docs.lumalabs.ai/reference/creategeneration> (read 2026-09-11)
/// @see <https://docs.lumalabs.ai/changelog/upscale>
#[test]
fn luma_video_resolutions_are_the_documented_enum() {
    let reg = registry();
    for id in LUMA_DREAM_MACHINE_VIDEO {
        let mut got = enum_values(&reg, id, "resolution");
        got.sort();
        let mut want: Vec<String> = ["540p", "720p", "1080p", "4k"].iter().map(|s| s.to_string()).collect();
        want.sort();
        assert_eq!(got, want, "{id} resolution values");
    }
}

/// `AspectRatio` is one enum for every video model:
/// 1:1, 16:9, 9:16, 4:3, 3:4, 21:9, 9:21.
/// @see <https://docs.lumalabs.ai/reference/creategeneration> (read 2026-09-11)
#[test]
fn luma_video_aspect_ratios_are_the_full_documented_enum() {
    let reg = registry();
    for id in LUMA_DREAM_MACHINE_VIDEO {
        let mut got = aspect_ratios(&reg, id);
        got.sort();
        let mut want: Vec<String> = ["1:1", "16:9", "9:16", "4:3", "3:4", "21:9", "9:21"].iter().map(|s| s.to_string()).collect();
        want.sort();
        assert_eq!(got, want, "{id} aspect ratios");
    }
}

// ─── OpenAI: gpt-image-2 size bounds, re-read 2026-09-11 (model-drift) ─────

/// gpt-image-2 `size`: max edge <= 3840, both edges multiples of 16,
/// long:short <= 3:1, and 655,360..=8,294,400 total pixels; `2160x3840`
/// (4K portrait) is a listed size. The catalog capped height at 2160, which
/// rejected that size, and floored edges at 256, where no 3:1 size reaches the
/// pixel minimum (480 is the smallest edge that can: 480x1440 = 691,200 px).
/// @see <https://developers.openai.com/api/docs/guides/image-generation> ("GPT Image 2 settings", 2026-09-11)
#[test]
fn openai_gpt_image_2_size_bounds_match_the_documented_constraints() {
    let reg = registry();
    let schema = reg.get("openai/gpt-image-2").expect("openai/gpt-image-2 missing");
    match schema.params.get("size") {
        Some(ParamSpec::Size(litegen::capabilities::schema::SizeSpec::Freeform(f))) => {
            assert_eq!(f.max_width, 3840, "max edge is 3840: {f:?}");
            assert_eq!(f.max_height, 3840, "2160x3840 is a listed size: {f:?}");
            assert_eq!(f.min_width, 480, "no edge under 480 reaches 655,360 px within 3:1: {f:?}");
            assert_eq!(f.min_height, 480, "no edge under 480 reaches 655,360 px within 3:1: {f:?}");
            assert_eq!(f.multiple_of, Some(16), "both edges must be multiples of 16: {f:?}");
        }
        other => panic!("gpt-image-2 size is {other:?}, expected a freeform Size"),
    }
}

// ─── ByteDance: vendor facts re-read 2026-09-11 (model-drift) ───────────────

/// Seedream 4.0 WxH sizes: total pixels in [921600, 16777216] and aspect
/// ratio in [1/16, 16]. Every pair in BytePlus's own 1K/2K/4K size table (and
/// the page's "valid example" 1600x600) must fit the declared box — the old
/// 4096 cap rejected every non-square 4K size.
/// @see <https://docs.byteplus.com/en/docs/ModelArk/1541523> (read 2026-09-11)
#[test]
fn bytedance_seedream_4_0_size_box_admits_every_documented_size() {
    const SIZES: [(u32, u32); 25] = [
        (1024, 1024),
        (1152, 864),
        (864, 1152),
        (1280, 720),
        (720, 1280),
        (1248, 832),
        (832, 1248),
        (1512, 648),
        (2048, 2048),
        (2304, 1728),
        (1728, 2304),
        (2848, 1600),
        (1600, 2848),
        (2496, 1664),
        (1664, 2496),
        (3136, 1344),
        (4096, 4096),
        (3520, 4704),
        (4704, 3520),
        (5504, 3040),
        (3040, 5504),
        (3328, 4992),
        (4992, 3328),
        (6240, 2656),
        (1600, 600),
    ];
    let reg = registry();
    let schema = reg.get("bytedance/seedream-4-0-250828").expect("seedream-4-0 missing");
    match schema.params.get("size") {
        Some(ParamSpec::Size(litegen::capabilities::schema::SizeSpec::Freeform(f))) => {
            for (w, h) in SIZES {
                assert!(
                    (f.min_width..=f.max_width).contains(&w) && (f.min_height..=f.max_height).contains(&h),
                    "seedream-4-0 rejects the documented size {w}x{h} (box {}..={} x {}..={})",
                    f.min_width,
                    f.max_width,
                    f.min_height,
                    f.max_height
                );
            }
        }
        other => panic!("seedream-4-0 size is {other:?}, expected a freeform box"),
    }
}

/// The Image generation API has no `seed` parameter for Seedream 4.0 (seed was
/// a Seedream 3.0 / SeedEdit 3.0 option). Advertising one promises
/// reproducibility the vendor never delivers.
/// @see <https://docs.byteplus.com/en/docs/ModelArk/1541523> (read 2026-09-11)
#[test]
fn bytedance_seedream_4_0_declares_no_seed() {
    let reg = registry();
    let schema = reg.get("bytedance/seedream-4-0-250828").expect("seedream-4-0 missing");
    assert!(!schema.params.contains_key("seed"), "seedream-4-0 advertises a seed that the Image generation API does not take");
}

/// "Seedream 5.0 pro supports up to 10 reference images. Seedream 5.0 lite,
/// 4.5, and 4.0 support up to 14 reference images."
/// @see <https://docs.byteplus.com/en/docs/ModelArk/1541523> (read 2026-09-11)
#[test]
fn bytedance_seedream_4_0_accepts_14_reference_images() {
    let reg = registry();
    let ri = reg.get("bytedance/seedream-4-0-250828").expect("seedream-4-0 missing").ref_inputs.as_ref().expect("seedream-4-0 declares no ref_inputs");
    assert_eq!(ri.max_total, 14, "Seedream 4.0 takes up to 14 reference images");
    assert_eq!(ri.roles.get("init").map(|r| r.max_count), Some(14), "the init role must allow all 14");
}

/// Seedance 1.0 pro makes "2-12 seconds" (the model list; the create-task
/// page dropped the 1.0 series' values on 2026-12-22). The field is "duration
/// `integer`" (C5): declared in whole seconds, a fraction is rounded before the
/// per-second price, never billed as 5.4 s and sent as 5.
/// @see <https://docs.byteplus.com/en/docs/modelark/model-list> (2026-12-23)
/// @see <https://docs.byteplus.com/en/docs/modelark/create-video-generation-task-api> (2026-12-23)
#[test]
fn bytedance_seedance_1_0_pro_duration_range_matches_the_api() {
    let reg = registry();
    let schema = reg.get("bytedance/doubao-seedance-1-0-pro-250528").expect("seedance-1-0-pro missing");
    match schema.params.get("duration_seconds") {
        Some(ParamSpec::Int(f)) => {
            assert_eq!(f.min, Some(2), "Seedance 1.0 pro accepts 2s");
            assert_eq!(f.max, Some(12), "Seedance 1.0 pro tops out at 12s");
            assert_eq!(f.default, Some(5), "vendor default is 5s");
        }
        other => panic!("seedance-1-0-pro duration_seconds is {other:?}"),
    }
}

/// `seed` ([-1, 2147483647]) is a documented Seedance 1.0 pro request field;
/// the catalog declared none, so a caller could not ask for a repeatable video.
/// @see <https://docs.byteplus.com/en/docs/ModelArk/1520757> (read 2026-09-11)
#[test]
fn bytedance_seedance_1_0_pro_declares_a_seed_param() {
    let reg = registry();
    let schema = reg.get("bytedance/doubao-seedance-1-0-pro-250528").expect("seedance-1-0-pro missing");
    match schema.params.get("seed") {
        Some(ParamSpec::Seed(s)) => assert_eq!(s.max, 2_147_483_647, "Seedance seed max"),
        other => panic!("seedance-1-0-pro seed is {other:?}, expected a seed param"),
    }
}

/// Both Seedance 1.0 models make 480p, 720p and 1080p (the model list's Output
/// table; the price table's 1080p column says "Not supported" against its own
/// $0.61 billing example), and litegen asks for 1080p when none is named.
/// @see <https://docs.byteplus.com/en/docs/modelark/model-list> (2026-12-23)
/// @see <https://docs.byteplus.com/en/docs/modelark/model-pricing> (2026-12-23)
#[test]
fn bytedance_seedance_1_0_resolutions_default_to_1080p() {
    let reg = registry();
    for id in ["bytedance/doubao-seedance-1-0-pro-250528", "bytedance/seedance-1-0-pro-fast-251015"] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        match schema.params.get("resolution") {
            Some(ParamSpec::String(r)) => {
                assert_eq!(r.enum_values, vec!["480p", "720p", "1080p"], "{id} resolutions");
                assert_eq!(r.default.as_deref(), Some("1080p"), "{id} resolution default");
            }
            other => panic!("{id} resolution is {other:?}, expected String"),
        }
    }
}

/// Extras are merged into the request body, where the documented field is
/// `camera_fixed`; `camerafixed` was the legacy `--camerafixed` prompt flag and
/// means nothing as a body field.
/// @see <https://docs.byteplus.com/en/docs/ModelArk/1520757> (read 2026-09-11)
#[test]
fn bytedance_seedance_1_0_pro_allowlists_the_camera_fixed_body_field() {
    let reg = registry();
    let schema = reg.get("bytedance/doubao-seedance-1-0-pro-250528").expect("seedance-1-0-pro missing");
    // PixelGenie L10: the still camera is the canonical `camera`, sent as camera_fixed.
    assert!(
        matches!(schema.params.get("camera"), Some(ParamSpec::String(c)) if c.enum_values == ["fixed", "auto"]),
        "camera fixed | auto is sent as the documented camera_fixed body field"
    );
    assert!(!schema.extra_allowlist.iter().any(|k| k == "camerafixed"), "camerafixed is not a body field");
}

// ─── Leonardo: vendor facts re-read 2026-09-11 (model-drift) ────────────────

/// Motion 2.0 has no duration parameter — the v1 image-to-video `duration`
/// lists values only for VEO3/VEO3FAST/KLING2_5 — and its resolutions are
/// 480p and 720p (RESOLUTION_480 / RESOLUTION_720) only.
/// @see <https://docs.leonardo.ai/v1.0/reference/createimagetovideogeneration> (read 2026-09-11)
/// @see <https://docs.leonardo.ai/docs/motion-20> (read 2026-09-11)
#[test]
fn leonardo_motion2_matches_the_motion_2_0_contract() {
    let reg = registry();
    let schema = reg.get("leonardo/motion2").expect("motion2 missing");
    assert!(!schema.params.contains_key("duration_seconds"), "Motion 2.0 takes no duration; advertising 4-10s promises a control that does not exist");
    assert_eq!(enum_values(&reg, "leonardo/motion2", "resolution"), vec!["480p".to_string(), "720p".to_string()], "Motion 2.0 renders at 480p or 720p only");
}

// ─── fal: vendor feature audit, 2026-11-03 ──────────────────────────────────

/// fal-ai/fast-sdxl's "format" ("enum": ["jpeg", "png"], default "jpeg") is
/// the canonical `output_format`; the row declared none.
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/fast-sdxl> (2026-11-03)
#[test]
fn fal_fast_sdxl_returns_jpeg_or_png() {
    let reg = registry();
    let mut formats = enum_values(&reg, "fal/sdxl", "output_format");
    formats.sort();
    assert_eq!(formats, ["jpeg", "png"]);
}

// ─── fal: vendor facts re-read 2026-09-11 (model-drift) ─────────────────────

/// `fal-ai/flux-pro/v1.1` (FLUX1.1 [pro]) takes `prompt`, `image_size`,
/// `num_images`, `seed`, `safety_tolerance`, `output_format`,
/// `enhance_prompt` and `sync_mode` — no `guidance_scale` and no
/// `num_inference_steps`. The catalog advertised both (FLUX.1 [pro] controls),
/// so a caller could set values the endpoint never reads.
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-pro/v1.1> (2026-09-11)
#[test]
fn fal_flux_pro_declares_no_steps_or_guidance() {
    let reg = registry();
    let schema = reg.get("fal/flux-pro").expect("fal/flux-pro missing");
    for param in ["steps", "guidance_scale"] {
        assert!(!schema.params.contains_key(param), "fal/flux-pro declares `{param}`, which fal-ai/flux-pro/v1.1 does not take");
    }
}

/// `fal-ai/flux/dev` `guidance_scale` is 1-20. The catalog allowed values down
/// to 0, which the endpoint rejects.
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux/dev> (2026-09-11)
#[test]
fn fal_flux_dev_guidance_scale_is_inside_the_endpoint_range() {
    let reg = registry();
    let schema = reg.get("fal/flux-dev").expect("fal/flux-dev missing");
    match schema.params.get("guidance_scale") {
        Some(ParamSpec::Float(f)) => {
            let min = f.min.expect("fal/flux-dev guidance_scale declares no min");
            let max = f.max.expect("fal/flux-dev guidance_scale declares no max");
            assert!(min >= 1.0, "guidance_scale min {min} is below fal's minimum of 1");
            assert!(max <= 20.0, "guidance_scale max {max} is above fal's maximum of 20");
        }
        other => panic!("fal/flux-dev guidance_scale is {other:?}, expected Float"),
    }
}

/// `fal-ai/fast-sdxl` `num_inference_steps` is 1-50 with default 25. The
/// catalog allowed up to 100 (rejected) and defaulted to 50, twice fal's
/// default step count.
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/fast-sdxl> (2026-09-11)
#[test]
fn fal_fast_sdxl_steps_match_the_endpoint() {
    let reg = registry();
    let schema = reg.get("fal/sdxl").expect("fal/sdxl missing");
    match schema.params.get("steps") {
        Some(ParamSpec::Int(i)) => {
            assert!(i.min.is_some_and(|m| m >= 1), "steps min {:?} is below fal's 1", i.min);
            assert!(i.max.is_some_and(|m| m <= 50), "steps max {:?} is above fal's 50", i.max);
            assert_eq!(i.default, Some(25), "fal-ai/fast-sdxl defaults to 25 steps");
        }
        other => panic!("fal/sdxl steps is {other:?}, expected Int"),
    }
}

/// Recraft V3 on fal caps `prompt` at 1000 characters (`maxLength: 1000`, on
/// both `fal-ai/recraft-v3` and its successor id
/// `fal-ai/recraft/v3/text-to-image`). The catalog allowed 5000.
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/recraft/v3/text-to-image> (2026-09-11)
#[test]
fn fal_recraft_v3_prompt_limit_is_1000_characters() {
    let reg = registry();
    let schema = reg.get("fal/recraft-v3").expect("fal/recraft-v3 missing");
    assert_eq!(schema.prompt.max_length, Some(1000), "fal's Recraft V3 prompt maxLength is 1000");
}

/// `fal/video` runs `fal-ai/ltx-video` (text) or `fal-ai/ltx-video/image-to-video`
/// (image). Neither input schema has a duration or frame-count field, and the
/// adapter never forwards `duration_seconds` to them, so a declared 2-10 s
/// range promised a control that does nothing.
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/ltx-video> (2026-09-11)
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/ltx-video/image-to-video> (2026-09-11)
#[test]
fn fal_video_does_not_advertise_a_duration() {
    let reg = registry();
    let schema = reg.get("fal/video").expect("fal/video missing");
    assert!(!schema.params.contains_key("duration_seconds"), "fal/video declares duration_seconds, but LTX Video on fal takes no duration");
}

// ─── Replicate: vendor facts re-read 2026-09-11 (model-drift) ───────────────

/// flux-dev and SDXL take an image with "prompt_strength … Prompt strength
/// when using img2img. 1.0 corresponds to full destruction of information in
/// image" (0–1, default 0.8): the canonical `strength`, which the adapter sends
/// as `prompt_strength` but neither row declared.
/// @see <https://replicate.com/black-forest-labs/flux-dev/api/schema> (2026-11-03)
/// @see <https://replicate.com/stability-ai/sdxl/api/schema> (2026-11-03)
#[test]
fn replicate_img2img_rows_take_a_strength() {
    let reg = registry();
    for id in ["replicate/flux-dev", "replicate/sdxl"] {
        match reg.get(id).unwrap_or_else(|| panic!("{id} missing")).params.get("strength") {
            Some(ParamSpec::Float(f)) => assert_eq!((f.min, f.max, f.default), (Some(0.0), Some(1.0), Some(0.8)), "{id}: prompt_strength 0-1, default 0.8"),
            other => panic!("{id} strength is {other:?}"),
        }
    }
}

/// `black-forest-labs/flux-pro` `aspect_ratio` enum is
/// `custom, 1:1, 16:9, 3:2, 2:3, 4:5, 5:4, 9:16, 3:4, 4:3` — no `21:9` or
/// `9:21` (flux-dev and flux-schnell have those; flux-pro does not).
/// @see <https://replicate.com/black-forest-labs/flux-pro/api/schema> (2026-09-11)
#[test]
fn replicate_flux_pro_aspect_ratios_are_in_the_flux_pro_enum() {
    const FLUX_PRO_RATIOS: [&str; 9] = ["1:1", "16:9", "3:2", "2:3", "4:5", "5:4", "9:16", "3:4", "4:3"];
    let reg = registry();
    let allowed = aspect_ratios(&reg, "replicate/flux-pro");
    assert!(!allowed.is_empty(), "replicate/flux-pro declares no aspect ratios");
    for ar in allowed {
        assert!(FLUX_PRO_RATIOS.contains(&ar.as_str()), "replicate/flux-pro allows {ar:?}, not in black-forest-labs/flux-pro's aspect_ratio enum");
    }
}

/// `black-forest-labs/flux-pro` takes guidance as `guidance`, 2-5 (default
/// 3). The catalog allowed down to 1.5.
/// @see <https://replicate.com/black-forest-labs/flux-pro/api/schema> (2026-09-11)
#[test]
fn replicate_flux_pro_guidance_is_inside_the_guidance_input_range() {
    let reg = registry();
    let schema = reg.get("replicate/flux-pro").expect("replicate/flux-pro missing");
    match schema.params.get("guidance_scale") {
        Some(ParamSpec::Float(f)) => {
            let min = f.min.expect("replicate/flux-pro guidance_scale declares no min");
            let max = f.max.expect("replicate/flux-pro guidance_scale declares no max");
            assert!(min >= 2.0, "guidance min {min} is below flux-pro's minimum of 2");
            assert!(max <= 5.0, "guidance max {max} is above flux-pro's maximum of 5");
        }
        other => panic!("replicate/flux-pro guidance_scale is {other:?}, expected Float"),
    }
}

/// `black-forest-labs/flux-pro` marks `steps` (and `interval`)
/// `"deprecated": true`, described only as "Deprecated". Advertising steps
/// offers a control the model no longer honours.
/// @see <https://replicate.com/black-forest-labs/flux-pro/api/schema> (2026-09-11)
#[test]
fn replicate_flux_pro_does_not_advertise_the_deprecated_steps() {
    let reg = registry();
    let schema = reg.get("replicate/flux-pro").expect("replicate/flux-pro missing");
    assert!(!schema.params.contains_key("steps"), "replicate/flux-pro declares steps, which black-forest-labs/flux-pro marks deprecated");
}

/// `stability-ai/stable-diffusion-3` takes step count as `steps`, 1-28. The
/// catalog allowed up to 50.
/// @see <https://replicate.com/stability-ai/stable-diffusion-3/api/schema> (2026-09-11)
#[test]
fn replicate_sd3_steps_stay_inside_the_steps_input_range() {
    let reg = registry();
    let schema = reg.get("replicate/sd3").expect("replicate/sd3 missing");
    match schema.params.get("steps") {
        Some(ParamSpec::Int(i)) => {
            assert!(i.min.is_some_and(|m| m >= 1), "steps min {:?} is below SD3's 1", i.min);
            assert!(i.max.is_some_and(|m| m <= 28), "steps max {:?} is above SD3's 28", i.max);
        }
        other => panic!("replicate/sd3 steps is {other:?}, expected Int"),
    }
}

/// `stability-ai/stable-diffusion-3` takes guidance as `cfg`, 0-20, default
/// 3.5. The catalog's default was 4.5.
/// @see <https://replicate.com/stability-ai/stable-diffusion-3/api/schema> (2026-09-11)
#[test]
fn replicate_sd3_guidance_default_is_the_cfg_default() {
    let reg = registry();
    let schema = reg.get("replicate/sd3").expect("replicate/sd3 missing");
    match schema.params.get("guidance_scale") {
        Some(ParamSpec::Float(f)) => {
            assert_eq!(f.default, Some(3.5), "SD3's cfg defaults to 3.5");
            assert!(f.min.is_some_and(|m| m >= 0.0), "cfg min {:?} is below 0", f.min);
            assert!(f.max.is_some_and(|m| m <= 20.0), "cfg max {:?} is above 20", f.max);
        }
        other => panic!("replicate/sd3 guidance_scale is {other:?}, expected Float"),
    }
}

/// `replicate/video` runs `lucataco/animate-diff` at a pinned version whose
/// input is exactly `prompt, n_prompt, seed, steps, guidance_scale,
/// motion_module, path` — there is no image input. The catalog advertised
/// image-to-video with an `init` ref, which the adapter sent as `init_image`
/// and the model ignored.
/// @see <https://replicate.com/lucataco/animate-diff/versions/beecf59c4aee8d81bf04f0381033dfa10dc16e845b4ae00d281e2fa377e48a9f> (2026-09-11)
#[test]
fn replicate_video_is_text_to_video_only() {
    let reg = registry();
    let schema = reg.get("replicate/video").expect("replicate/video missing");
    assert!(!schema.capabilities.image_to_video, "replicate/video advertises image_to_video, but AnimateDiff has no image input");
    assert!(schema.ref_inputs.is_none(), "replicate/video declares ref_inputs, but AnimateDiff has no image input");
    assert!(schema.capabilities.text_to_video);
}

/// The pinned AnimateDiff version has no duration, fps or frame-count input
/// (its clip length is fixed), and the adapter never forwards
/// `duration_seconds`, so a declared 2-10 s range promised a control that does
/// nothing.
/// @see <https://replicate.com/lucataco/animate-diff/versions/beecf59c4aee8d81bf04f0381033dfa10dc16e845b4ae00d281e2fa377e48a9f> (2026-09-11)
#[test]
fn replicate_video_does_not_advertise_a_duration() {
    let reg = registry();
    let schema = reg.get("replicate/video").expect("replicate/video missing");
    assert!(!schema.params.contains_key("duration_seconds"), "replicate/video declares duration_seconds, but AnimateDiff takes no duration");
}

/// `extra` keys are merged into the prediction's `input`, so every allowlisted
/// key must be an AnimateDiff input. `version` is not one (a different version
/// is pinned through `model_mapping`).
/// @see <https://replicate.com/lucataco/animate-diff/versions/beecf59c4aee8d81bf04f0381033dfa10dc16e845b4ae00d281e2fa377e48a9f> (2026-09-11)
#[test]
fn replicate_video_extra_allowlist_names_only_animate_diff_inputs() {
    const ANIMATE_DIFF_INPUTS: [&str; 7] = ["prompt", "n_prompt", "seed", "steps", "guidance_scale", "motion_module", "path"];
    let reg = registry();
    let schema = reg.get("replicate/video").expect("replicate/video missing");
    for key in &schema.extra_allowlist {
        assert!(ANIMATE_DIFF_INPUTS.contains(&key.as_str()), "replicate/video allowlists extra.{key}, which AnimateDiff's input does not declare");
    }
}

// ─── bytedance: 2026-09-11 drift decisions applied ──────────────────────────

/// Seedream 5.0 lite and 4.5 (the vendor's successors to the deactivated
/// Seedream 3.0) take text-to-image and up to 14 reference images, have no
/// `seed` (the Image generation API documents none), and their WxH sizes need
/// total pixels >= 3686400 (2560x1440) at an aspect ratio in [1/16, 16] — so no
/// side can be under sqrt(3686400/16) = 480, a stricter floor than 4.0's 240.
/// @see <https://docs.byteplus.com/en/docs/ModelArk/1541523> (2026-09-11)
/// @see <https://docs.byteplus.com/en/docs/ModelArk/1330310> (2026-09-11)
#[test]
fn bytedance_seedream_5_0_lite_and_4_5_are_advertised_with_their_size_floor() {
    use litegen::capabilities::schema::SizeSpec;
    let reg = registry();
    for id in ["bytedance/seedream-5-0-lite-260128", "bytedance/seedream-4-5-251128"] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing from the catalog"));
        assert!(schema.capabilities.text_to_image && schema.capabilities.image_to_image, "{id}: text-to-image and (multi-)reference image-to-image");
        assert!(!schema.params.contains_key("seed"), "{id}: the Image generation API has no seed parameter");
        match schema.params.get("size") {
            Some(ParamSpec::Size(SizeSpec::Freeform(f))) => {
                assert_eq!((f.min_width, f.min_height), (480, 480), "{id}: pixel floor 3686400 at ratio 1/16..16");
                assert_eq!((f.max_width, f.max_height), (16384, 16384), "{id}: pixel cap 16777216 at ratio 1/16..16");
            }
            other => panic!("{id} size is {other:?}, expected a freeform WxH size"),
        }
        let refs = schema.ref_inputs.as_ref().unwrap_or_else(|| panic!("{id} declares no ref_inputs"));
        assert_eq!(refs.max_total, 14, "{id}: up to 14 reference images");
    }
}

/// Each Seedream size rule is a pixel range and a ratio, not just an edge box:
/// 4.0 "Total pixels range: [`1280x720=921,600`, `4096x4096=16,777,216`]",
/// 4.5 and 5.0 lite "[`2560x1440`(3,686,400), `4096x4096`(16,777,216)]", all
/// with "Aspect ratio range: [1/16, 16]". The box alone let through the size
/// the page calls invalid ("Invalid example: `1500x1500`"), which the vendor
/// then refused. Every documented valid size must pass the declared rule, and
/// the invalid one must not.
/// @see <https://docs.byteplus.com/en/docs/ModelArk/1541523> (2026-11-03)
#[test]
fn bytedance_seedream_sizes_carry_the_vendors_pixel_range_and_ratio() {
    use litegen::capabilities::schema::SizeSpec;
    let fits = |f: &litegen::capabilities::schema::SizeSpecFreeform, w: u32, h: u32| {
        let pixels = u64::from(w) * u64::from(h);
        let aspect = f64::from(w.max(h)) / f64::from(w.min(h));
        (f.min_width..=f.max_width).contains(&w)
            && (f.min_height..=f.max_height).contains(&h)
            && f.min_pixels.is_none_or(|m| pixels >= m)
            && f.max_pixels.is_none_or(|m| pixels <= m)
            && f.max_aspect.is_none_or(|m| aspect <= m + 1e-9)
    };
    let reg = registry();
    for (id, min_pixels, valid, invalid) in [
        ("bytedance/seedream-4-0-250828", 921_600u64, &[(1280u32, 720u32), (1600, 600), (1512, 648), (6240, 2656)][..], &[(800u32, 800u32), (4097, 4097)][..]),
        ("bytedance/seedream-4-5-251128", 3_686_400, &[(2560, 1440), (3750, 1250), (2048, 2048), (6240, 2656)][..], &[(1500, 1500), (1024, 1024)][..]),
        ("bytedance/seedream-5-0-lite-260128", 3_686_400, &[(2560, 1440), (3750, 1250), (2048, 2048), (6240, 2656)][..], &[(1500, 1500), (1024, 1024)][..]),
    ] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing from the catalog"));
        let Some(ParamSpec::Size(SizeSpec::Freeform(f))) = schema.params.get("size") else {
            panic!("{id} size is not a freeform WxH size");
        };
        assert_eq!(f.min_pixels, Some(min_pixels), "{id}: the vendor's pixel floor");
        assert_eq!(f.max_pixels, Some(16_777_216), "{id}: the vendor's pixel cap, 4096x4096");
        assert_eq!(f.max_aspect, Some(16.0), "{id}: aspect ratio range [1/16, 16]");
        for &(w, h) in valid {
            assert!(fits(f, w, h), "{id} refuses the documented size {w}x{h}");
        }
        for &(w, h) in invalid {
            assert!(!fits(f, w, h), "{id} admits {w}x{h}, outside the vendor's pixel range");
        }
        // 16:1 is the widest the vendor makes; 17:1 is not.
        assert!(!fits(f, 17 * 512, 512), "{id} admits 17:1");
    }
}

/// "output_format `string` `Default: jpeg` · values: `png`, `jpeg` ·
/// supported models: Seedream 5.0 lite". The other Seedream rows must not
/// promise it: their endpoint ignores the field.
/// @see <https://docs.byteplus.com/en/docs/ModelArk/1541523> (2026-11-03)
#[test]
fn bytedance_only_seedream_5_0_lite_takes_an_output_format() {
    let reg = registry();
    let lite = reg.get("bytedance/seedream-5-0-lite-260128").expect("seedream-5-0-lite missing");
    match lite.params.get("output_format") {
        Some(ParamSpec::String(s)) => {
            assert_eq!(s.enum_values, vec!["png".to_string(), "jpeg".to_string()], "png or jpeg");
            assert_eq!(s.default.as_deref(), Some("jpeg"), "the vendor's default is jpeg");
        }
        other => panic!("seedream-5-0-lite output_format is {other:?}, expected png|jpeg"),
    }
    for id in ["bytedance/seedream-4-0-250828", "bytedance/seedream-4-5-251128"] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing from the catalog"));
        assert!(!schema.params.contains_key("output_format"), "{id}: output_format is a Seedream 5.0 lite field");
    }
}

/// Seedream 5.0 pro and 5.0 flash on the same Image generation API (new
/// 2026-11-03): "Seedream 5.0 pro and Seedream 5.0 flash support up to 10
/// reference images"; WxH "Total pixels range: [`1280x720`(921,600),
/// `2048x2048x1.1025`(4,624,220)]" and "Aspect ratio range: [1/16, 16]";
/// `output_format` png | jpeg; no `seed` (the page documents none). Prices:
/// "dola-seedream-5-0-flash-260915 | Free | $0.018" and pro "More than 2.61
/// million pixels (higher than 1.5K): $0.09" for the default 2K.
/// @see <https://docs.byteplus.com/en/docs/modelark/image-generation-api> (2026-11-03)
/// @see <https://docs.byteplus.com/en/docs/ModelArk/1544106> (2026-11-03)
#[test]
fn bytedance_seedream_5_0_pro_and_flash_are_carried_with_their_documented_contract() {
    use litegen::capabilities::schema::SizeSpec;
    let reg = registry();
    for (id, price) in [("bytedance/dola-seedream-5-0-pro-260628", 0.09), ("bytedance/dola-seedream-5-0-flash-260915", 0.018)] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(schema.capabilities.text_to_image && schema.capabilities.image_to_image, "{id}");
        let Some(ParamSpec::Size(SizeSpec::Freeform(f))) = schema.params.get("size") else { panic!("{id} size") };
        assert_eq!((f.min_pixels, f.max_pixels, f.max_aspect), (Some(921_600), Some(4_624_220), Some(16.0)), "{id}");
        assert_eq!((f.min_width, f.max_width), (240, 8601), "{id}: the pixel rule's extremes");
        assert_eq!(schema.ref_inputs.as_ref().unwrap().max_total, 10, "{id}: up to 10 references");
        let mut formats = enum_values(&reg, id, "output_format");
        formats.sort();
        assert_eq!(formats, ["jpeg", "png"], "{id}");
        assert!(!schema.params.contains_key("seed"), "{id}");
        assert!((schema.pricing.base_cost_usd - price).abs() < 1e-9, "{id}");
    }
}

/// Seedance 1.0 Pro Fast, the vendor's successor to the deactivated Seedance
/// 1.0 Lite: text-to-video and first-frame image-to-video only (no
/// first-and-last-frame mode), duration [2, 12] s, resolution 480p/720p/1080p.
/// @see <https://docs.byteplus.com/en/docs/ModelArk/1520757> (2026-09-11)
#[test]
fn bytedance_seedance_1_0_pro_fast_is_first_frame_only() {
    let id = "bytedance/seedance-1-0-pro-fast-251015";
    let reg = registry();
    let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing from the catalog"));
    assert!(schema.capabilities.text_to_video && schema.capabilities.image_to_video);
    let roles = &schema.ref_inputs.as_ref().expect("seedance-1-0-pro-fast declares no ref_inputs").roles;
    assert!(roles.contains_key("first_frame"), "first-frame image-to-video is supported");
    assert!(!roles.contains_key("last_frame"), "1.0 pro fast has no first-and-last-frame mode; a last_frame role promises one");
    match schema.params.get("duration_seconds") {
        // "duration `integer`" (C5): whole seconds.
        Some(ParamSpec::Int(f)) => assert_eq!((f.min, f.max), (Some(2), Some(12)), "duration [2, 12]"),
        other => panic!("{id} duration_seconds is {other:?}"),
    }
    assert_eq!(enum_values(&reg, id, "resolution"), ["480p", "720p", "1080p"]);
}

/// The Seedance 2.x rows (2.0 mini since 2026-09-11, the rest since
/// 2026-12-23), one create-task contract: text-to-video, first / first-and-last
/// -frame image-to-video, or reference images ("Omni reference-to-video:
/// Dreamina-Seedance-2.6 and Dreamina-Seedance-2.5: 30 images; 2.6-flash,
/// 2.5-flash: 10 images; 2.0 series: 9 images"). Resolutions "Seedance-2.6:
/// Default `720p`; Options `720p`, `1080p`, `4k`" and so on; duration "Range
/// `[4, 30]`" on 2.5 and 2.6, "`[4, 15]`" on 2.0; `seed` "[-1, 2147483647]", with
/// no model list since 2026-12-22; `generate_audio` "Default true". With a frame
/// 2.5 and 2.6 take only `adaptive` as `ratio`. Prices: the 5 s, 16:9 billing
/// examples ("$1.264 per video" at 720p, …), from the token rates.
/// @see <https://docs.byteplus.com/en/docs/modelark/create-video-generation-task-api> (2026-12-23)
/// @see <https://docs.byteplus.com/en/docs/modelark/model-pricing> (2026-12-23)
#[test]
fn bytedance_seedance_2_x_rows_are_carried_with_their_documented_contract() {
    use litegen::capabilities::FramesSetShape;
    let reg = registry();
    let shaped = Some(FramesSetShape::WithoutReferences);
    for (id, max_s, resolutions, references, frames_set_shape, price) in [
        ("bytedance/dreamina-seedance-2-0-mini-260615", 15, &["480p", "720p"][..], 9, None, 0.378),
        ("bytedance/dreamina-seedance-2-0-fast-260128", 15, &["480p", "720p"], 9, None, 0.6048),
        ("bytedance/dreamina-seedance-2-0-260128", 15, &["480p", "720p", "1080p", "4k"], 9, None, 0.756),
        ("bytedance/dreamina-seedance-2-6-261215", 30, &["720p", "1080p", "4k"], 30, shaped, 1.2636),
        ("bytedance/dreamina-seedance-2-6-flash-261215", 30, &["480p", "720p", "1080p"], 10, shaped, 0.5076),
        ("bytedance/dreamina-seedance-2-5-260628", 30, &["480p", "720p", "1080p", "4k"], 30, shaped, 1.1556),
        ("bytedance/dreamina-seedance-2-5-flash-261115", 30, &["480p", "720p"], 10, shaped, 0.756),
    ] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing from the catalog"));
        assert!(schema.capabilities.text_to_video && schema.capabilities.image_to_video, "{id}");
        let refs = schema.ref_inputs.as_ref().unwrap_or_else(|| panic!("{id} declares no ref_inputs"));
        let mut roles: Vec<(&str, u32)> = refs.roles.iter().map(|(k, r)| (k.as_str(), r.max_count)).collect();
        roles.sort_unstable();
        assert_eq!((roles, refs.max_total), (vec![("first_frame", 1), ("last_frame", 1), ("reference", references)], references), "{id}");
        assert_eq!(enum_values(&reg, id, "resolution"), resolutions, "{id}");
        assert_eq!(schema.string_default("resolution"), Some("720p"), "{id}: the vendor's default");
        match schema.params.get("duration_seconds") {
            // "duration `integer`" (C5): whole seconds.
            Some(ParamSpec::Int(f)) => assert_eq!((f.min, f.max, f.default), (Some(4), Some(max_s), Some(5)), "{id}"),
            other => panic!("{id} duration_seconds is {other:?}"),
        }
        match schema.params.get("aspect_ratio") {
            Some(ParamSpec::AspectRatio(a)) => {
                assert_eq!((a.allowed.len(), a.frames_set_shape), (6, frames_set_shape), "{id}");
                assert!(a.default.is_none(), "{id}: none named leaves `adaptive`");
            }
            other => panic!("{id} aspect_ratio is {other:?}"),
        }
        assert!(matches!(schema.params.get("seed"), Some(ParamSpec::Seed(s)) if s.max == 2_147_483_647), "{id}: seed");
        assert!(matches!(schema.params.get("audio"), Some(ParamSpec::Bool(b)) if b.default == Some(true)), "{id}: generate_audio");
        assert!(!schema.params.contains_key("camera"), "{id}: `camera_fixed` is for Seedance-1.0-pro and -fast");
        assert!((schema.pricing.base_cost_usd - price).abs() < 1e-9, "{id}: {}", schema.pricing.base_cost_usd);
    }
}

/// Every Seedance model takes an image with no prompt ("Text (optional) +
/// image") and needs one for text-to-video, and BytePlus only recommends a
/// prompt length ("no more than 500 Chinese characters or 1,000 English words";
/// images "300 Chinese characters or 600 English words"), so no ByteDance row
/// caps it: the 3000 characters they used to allow is under both.
/// @see <https://docs.byteplus.com/en/docs/modelark/create-video-generation-task-api> (2026-12-23)
/// @see <https://docs.byteplus.com/en/docs/modelark/image-generation-api> (2026-12-23)
#[test]
fn bytedance_rows_take_prompts_as_byteplus_does() {
    let reg = registry();
    let mut rows = 0;
    for m in reg.all().filter(|m| m.provider == "bytedance") {
        rows += 1;
        assert_eq!(m.prompt.max_length, None, "{}: BytePlus documents no prompt limit", m.id);
        let video = m.media_type == litegen::capabilities::MediaType::Video;
        assert_eq!((m.prompt.required, m.prompt.required_for_text_to_video), (!video, video), "{}", m.id);
    }
    assert!(rows >= 15, "only {rows} rows");
}

/// Seedream 5.5 (new 2026-10-28) on the same Image generation API: up to 10
/// reference images; WxH "Total pixel range: [`1280x720` (921,600), `2880x2880`
/// (8,294,400)]" at "[1/16, 16]"; "Seedream-5.5: Default `png`; Options `png`,
/// `jpeg`"; `background` "Default `auto`; Options `auto`, `transparent`,
/// `opaque`", which 5.0 pro and flash take for one alpha input image only, so
/// their rows don't. "$0.035" for the default 2K image, "$0.008" an input image.
/// @see <https://docs.byteplus.com/en/docs/modelark/image-generation-api> (2026-12-23)
/// @see <https://docs.byteplus.com/en/docs/modelark/model-pricing> (2026-12-23)
#[test]
fn bytedance_seedream_5_5_is_carried_with_its_documented_contract() {
    use litegen::capabilities::schema::SizeSpec;
    let reg = registry();
    let id = "bytedance/dola-seedream-5-5-261028";
    let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
    assert!(schema.capabilities.text_to_image && schema.capabilities.image_to_image);
    let Some(ParamSpec::Size(SizeSpec::Freeform(f))) = schema.params.get("size") else { panic!("{id} size") };
    assert_eq!((f.min_pixels, f.max_pixels, f.max_aspect), (Some(921_600), Some(8_294_400), Some(16.0)));
    assert_eq!((f.min_width, f.max_width, f.min_height, f.max_height), (240, 11520, 240, 11520), "the pixel rule's extremes");
    assert_eq!(schema.ref_inputs.as_ref().unwrap().max_total, 10);
    assert_eq!(enum_values(&reg, id, "output_format"), ["png", "jpeg"]);
    assert_eq!(schema.string_default("output_format"), Some("png"), "5.5's default, unlike its siblings' jpeg");
    assert_eq!(enum_values(&reg, id, "background"), ["transparent", "opaque"]);
    assert_eq!(schema.string_default("background"), None, "none named leaves `auto`");
    assert!(!schema.params.contains_key("seed"));
    assert!((schema.pricing.base_cost_usd - 0.035).abs() < 1e-9);
    for sibling in ["bytedance/dola-seedream-5-0-pro-260628", "bytedance/dola-seedream-5-0-flash-260915"] {
        assert!(!reg.get(sibling).unwrap().params.contains_key("background"), "{sibling}");
    }
}

// ─── kling: 2026-09-11 drift decisions applied ──────────────────────────────

/// Kling Image 2.1 on POST /v1/images/generations (`model_name` kling-v2-1):
/// text + image input, eight aspect ratios including 21:9, prompt at most
/// 2500 characters. `image_fidelity` and `human_fidelity`: "Only kling-v2-1
/// supports this parameter" (2026-10-12; they were kling-v1/v1-5 only before
/// those retired), so 2.1 allowlists both and Image 3.0 neither.
/// @see https://kling.ai/document-api/api/image/2-1/image-generation.md (2026-10-12)
/// @see https://kling.ai/document-api/guides/capability-map/image.md (2026-09-11)
#[test]
fn kling_image_2_1_matches_the_image_2_1_contract() {
    let reg = registry();
    let schema = reg.get("kling/kling-v2-1").expect("kling/kling-v2-1 missing");
    assert!(schema.capabilities.text_to_image && schema.capabilities.image_to_image);
    assert_eq!(schema.prompt.max_length, Some(2500), "Image 2.1 prompt limit");
    let mut got = aspect_ratios(&reg, "kling/kling-v2-1");
    got.sort();
    let mut want: Vec<String> = ["16:9", "9:16", "1:1", "4:3", "3:4", "3:2", "2:3", "21:9"].iter().map(|s| s.to_string()).collect();
    want.sort();
    assert_eq!(got, want, "Image 2.1 aspect ratios");
    let v3 = reg.get("kling/kling-v3").expect("kling/kling-v3 missing");
    for key in ["image_fidelity", "human_fidelity"] {
        assert!(schema.extra_allowlist.iter().any(|k| k == key), "kling-v2-1 supports {key}");
        assert!(!v3.extra_allowlist.iter().any(|k| k == key), "{key} is kling-v2-1 only");
    }
}

/// Kling 2.5 Turbo and 2.6 on the legacy text2video / image2video endpoints:
/// text and image input, 5 or 10 s (advertised as a 5-10 range), text2video
/// aspect ratios 16:9 | 9:16 | 1:1. cfg_scale ("kling-v2.x models do not
/// support this parameter") and camera_control ("Not Supported") must not be
/// allowlisted; `sound` (native audio) is a 2.6 capability only.
/// @see https://kling.ai/document-api/api/video/2-6/text-to-video.md (2026-10-30):
///   "`settings.aspect_ratio` … `16:9`, `9:16`, `1:1`", "`settings.duration` …
///   `5`, `10`" (the cfg_scale and camera_control quotes are from the legacy
///   video/1-6 and video/2-1 pages, read 2026-09-11 and since unpublished)
/// @see https://kling.ai/document-api/guides/capability-map/video.md (2026-10-30)
#[test]
fn kling_v2_5_turbo_and_v2_6_video_match_the_capability_map() {
    let reg = registry();
    for id in ["kling/video-kling-v2-5-turbo", "kling/video-kling-v2-6"] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(schema.capabilities.text_to_video && schema.capabilities.image_to_video, "{id}: text and image input");
        match schema.params.get("duration_seconds") {
            Some(ParamSpec::Float(f)) => {
                assert_eq!(f.min, Some(5.0), "{id}: 5 or 10 s");
                assert_eq!(f.max, Some(10.0), "{id}: 5 or 10 s");
            }
            other => panic!("{id} duration_seconds is {other:?}"),
        }
        let mut got = aspect_ratios(&reg, id);
        got.sort();
        let mut want: Vec<String> = ["16:9", "9:16", "1:1"].iter().map(|s| s.to_string()).collect();
        want.sort();
        assert_eq!(got, want, "{id} aspect ratios");
        for key in ["cfg_scale", "camera_control"] {
            assert!(!schema.extra_allowlist.iter().any(|k| k == key), "{id} allowlists {key}, which Kling 2.5 Turbo / 2.6 do not support");
        }
        // The capability map's "Resolution | 720P, 1080P" is the canonical
        // `resolution`, sent as the legacy `mode` (std = 720p, pro = 1080p);
        // `mode` is litegen's to send, never an extra (2026-11-03).
        let mut res = enum_values(&reg, id, "resolution");
        res.sort();
        assert_eq!(res, ["1080p", "720p"], "{id}: 720p or 1080p");
        assert!(!schema.extra_allowlist.iter().any(|k| k == "mode"), "{id}: mode is derived from resolution");
    }
    // PixelGenie L10: native audio is the canonical `audio`, sent as `sound`.
    let has_sound = |id: &str| matches!(reg.get(id).unwrap().params.get("audio"), Some(ParamSpec::Bool(_)));
    assert!(has_sound("kling/video-kling-v2-6"), "Kling 2.6 documents native audio (sound)");
    assert!(!has_sound("kling/video-kling-v2-5-turbo"), "Kling 2.5 Turbo has no native audio");
}

// ─── hunyuan: 2026-09-11 drift decisions applied ────────────────────────────

/// SubmitHunyuanToVideoJob generates "根据输入的文本或图片" (from text or an
/// image): Prompt is its only required member and Image is optional, so the
/// row is text- and image-to-video and must not require a first frame.
/// @see <https://raw.githubusercontent.com/TencentCloud/tencentcloud-sdk-go/master/tencentcloud/vclm/v20240523/client.go> (2026-09-11)
/// @see <https://raw.githubusercontent.com/TencentCloud/tencentcloud-cli/master/tccli/services/vclm/v20240523/api.json> (2026-09-11)
#[test]
fn hunyuan_video_is_text_and_image_to_video() {
    let reg = registry();
    let schema = reg.get("hunyuan/hunyuan-video").expect("hunyuan-video missing");
    assert!(schema.capabilities.text_to_video, "SubmitHunyuanToVideoJob takes a prompt alone");
    assert!(schema.capabilities.image_to_video, "SubmitHunyuanToVideoJob takes an optional Image");
    let first = schema.ref_inputs.as_ref().and_then(|r| r.roles.get("first_frame")).expect("hunyuan-video declares no first_frame role");
    assert!(!first.required && first.min_count == 0, "Image is optional");
    assert_eq!(first.max_count, 1, "Image is a single image");
}

/// `SubmitHunyuanToVideoJob.Prompt`: "最多支持200个 utf-8 字符" (at most 200 characters).
/// @see <https://raw.githubusercontent.com/TencentCloud/tencentcloud-sdk-go/master/tencentcloud/vclm/v20240523/models.go> (2026-09-11)
#[test]
fn hunyuan_video_prompt_limit_matches_submit_hunyuan_to_video_job() {
    let reg = registry();
    let schema = reg.get("hunyuan/hunyuan-video").expect("hunyuan-video missing");
    assert_eq!(schema.prompt.max_length, Some(200), "SubmitHunyuanToVideoJob caps Prompt at 200 characters");
}

/// `SubmitHunyuanToVideoJob.Resolution`: "目前仅支持720p视频分辨率，默认720p" (720p only).
/// @see <https://raw.githubusercontent.com/TencentCloud/tencentcloud-sdk-go/master/tencentcloud/vclm/v20240523/models.go> (2026-09-11)
#[test]
fn hunyuan_video_resolution_is_720p_only() {
    let reg = registry();
    assert_eq!(enum_values(&reg, "hunyuan/hunyuan-video", "resolution"), vec!["720p".to_string()], "SubmitHunyuanToVideoJob supports 720p only");
}

/// The adapter merges every allowlisted extra key into the request verbatim,
/// and Tencent fails an undefined parameter (UnknownParameter).
/// SubmitHunyuanToVideoJob takes exactly these five.
/// @see <https://raw.githubusercontent.com/TencentCloud/tencentcloud-sdk-go/master/tencentcloud/vclm/v20240523/models.go> (2026-09-11)
#[test]
fn hunyuan_video_extra_allowlist_names_only_submit_hunyuan_to_video_job_parameters() {
    const PARAMS: [&str; 5] = ["Prompt", "Image", "Resolution", "LogoAdd", "LogoParam"];
    let reg = registry();
    let schema = reg.get("hunyuan/hunyuan-video").expect("hunyuan-video missing");
    for key in &schema.extra_allowlist {
        assert!(PARAMS.contains(&key.as_str()), "hunyuan-video allowlists {key:?}, which is not a SubmitHunyuanToVideoJob parameter");
    }
}

// ─── leonardo: vendor feature audit, 2026-11-03 ─────────────────────────────

/// Motion 2.0 on `POST /generations-image-to-video`: the body's `seed` and
/// `negativePrompt`, which Leonardo's model list documents for `motion_2.0` as
/// "seed {"type":"number","minimum":0,"maximum":2147483637}" and
/// "negative_prompt {"type":"string","maxLength":1000}". The row declared
/// neither.
/// @see <https://docs.leonardo.ai/v1.0/reference/createimagetovideogeneration> (2026-11-03)
#[test]
fn leonardo_motion2_takes_a_seed_and_a_negative_prompt() {
    let reg = registry();
    let schema = reg.get("leonardo/motion2").expect("motion2 missing");
    match schema.params.get("seed") {
        Some(ParamSpec::Seed(s)) => assert_eq!((s.min, s.max), (0, 2147483637)),
        other => panic!("motion2 seed is {other:?}"),
    }
    match schema.params.get("negative_prompt") {
        Some(ParamSpec::String(s)) => assert_eq!(s.max_length, Some(1000)),
        other => panic!("motion2 negative_prompt is {other:?}"),
    }
}

/// Diffusion XL on `POST /generations`: "guidance_scale … Must be between 1
/// and 20" ("7 is recommended") and "num_inference_steps … Must be between 10
/// and 60. Default is 15" are the canonical `guidance_scale` and `steps`; the
/// row declared neither.
/// @see <https://docs.leonardo.ai/v1.0/reference/creategeneration> (2026-11-03)
#[test]
fn leonardo_diffusion_xl_takes_guidance_and_steps() {
    let reg = registry();
    let schema = reg.get("leonardo/diffusion-xl").expect("diffusion-xl missing");
    match (schema.params.get("guidance_scale"), schema.params.get("steps")) {
        (Some(ParamSpec::Float(g)), Some(ParamSpec::Int(st))) => {
            assert_eq!((g.min, g.max, g.default), (Some(1.0), Some(20.0), Some(7.0)), "guidance 1-20, 7 recommended");
            assert_eq!((st.min, st.max, st.default), (Some(10), Some(60), Some(15)), "steps 10-60, default 15");
        }
        other => panic!("diffusion-xl guidance_scale / steps are {other:?}"),
    }
}

// ─── leonardo: 2026-09-11 drift decisions applied ───────────────────────────

/// Veo 3.1 (`VEO3_1`): "duration ... Set to 4, 6, or 8", "resolution ... Set
/// to RESOLUTION_720 and RESOLUTION_1080".
/// @see <https://docs.leonardo.ai/v1.0/docs/veo-31> (read 2026-09-11)
#[test]
fn leonardo_veo3_1_matches_the_veo_3_1_contract() {
    let reg = registry();
    let schema = reg.get("leonardo/veo3.1").expect("veo3.1 missing");
    assert!(schema.capabilities.image_to_video);
    assert_eq!(enum_values(&reg, "leonardo/veo3.1", "resolution"), vec!["720p".to_string(), "1080p".to_string()], "Veo 3.1 renders at 720p or 1080p");
    // "duration {"type":"integer","enum":[4,6,8],"default":8}" (Leonardo's v2
    // model list, 2026-11-03): 5 and 7 s were advertised and then refused.
    match schema.params.get("duration_seconds") {
        Some(ParamSpec::Float(f)) => {
            assert_eq!(f.values, vec![4.0, 6.0, 8.0], "Veo 3.1: 4, 6 or 8 s, nothing between");
            assert_eq!(f.default, Some(8.0), "Veo 3.1 defaults to 8 s");
        }
        other => panic!("veo3.1 duration_seconds is {other:?}"),
    }
}

/// Kling 2.5 Turbo (`KLING2_5`): "resolution ... Set to RESOLUTION_1080",
/// "duration ... Set to 5 or 10"; Leonardo's model schema caps its prompt at
/// 2500 characters.
/// @see <https://docs.leonardo.ai/v1.0/docs/kling-2-5-turbo> (read 2026-09-11)
/// @see <https://docs.leonardo.ai/reference/creategeneration> — Kling2_5GenerationRequest, prompt maxLength 2500 (read 2026-09-11)
#[test]
fn leonardo_kling2_5_matches_the_kling_2_5_turbo_contract() {
    let reg = registry();
    let schema = reg.get("leonardo/kling2.5").expect("kling2.5 missing");
    assert!(schema.capabilities.image_to_video);
    assert_eq!(enum_values(&reg, "leonardo/kling2.5", "resolution"), vec!["1080p".to_string()], "Kling 2.5 Turbo is 1080p only");
    assert_eq!(schema.prompt.max_length, Some(2500), "Kling 2.5 Turbo prompt limit");
    match schema.params.get("duration_seconds") {
        Some(ParamSpec::Float(f)) => {
            assert_eq!(f.min, Some(5.0), "Kling 2.5 Turbo: 5 or 10 s");
            assert_eq!(f.max, Some(10.0), "Kling 2.5 Turbo: 5 or 10 s");
        }
        other => panic!("kling2.5 duration_seconds is {other:?}"),
    }
}

// ─── vidu: 2026-09-11 drift decisions applied ───────────────────────────────

/// viduq3-turbo is in the `model` values of text2video, img2video and
/// start-end2video, so it advertises both modes and the first and last frame
/// roles, and each of those operations takes "1 - 16" (img2video,
/// start-end2video) or "available range: 1–16" (text2video) seconds. On
/// reference2video Vidu documents viduq3-turbo only as "Subjects-Reference to
/// Video", where `subjects` is "Required"; the `images` form the adapter sends
/// names `viduq3` alone ("Accepted values: `viduq3`"). So the row offers no
/// `reference` role.
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q3/reference-to-video.md> (2026-11-09)
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q3/text-to-video.md> (2026-11-09)
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q3/image-to-video.md> (2026-11-09)
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q3/start-end-to-video.md> (2026-11-09)
#[test]
fn vidu_q3_turbo_serves_every_endpoint_the_adapter_routes_to() {
    let reg = registry();
    let schema = reg.get("vidu/viduq3-turbo").expect("vidu/viduq3-turbo missing");
    assert!(schema.capabilities.text_to_video, "viduq3-turbo is a text2video model");
    assert!(schema.capabilities.image_to_video, "viduq3-turbo is an img2video model");
    let roles = &schema.ref_inputs.as_ref().expect("vidu/viduq3-turbo declares no ref_inputs").roles;
    for role in ["first_frame", "last_frame"] {
        assert!(roles.contains_key(role), "vidu/viduq3-turbo is missing the {role} role");
    }
    assert!(!roles.contains_key("reference"), "reference2video documents only the subjects form for viduq3-turbo");
    match schema.params.get("duration_seconds") {
        Some(ParamSpec::Int(f)) => {
            assert_eq!(f.min, Some(1), "text2video, img2video and start-end2video take viduq3-turbo from 1s");
            assert_eq!(f.max, Some(16), "q3 models go to 16s");
        }
        other => panic!("viduq3-turbo duration_seconds is {other:?}"),
    }
    assert_eq!(
        enum_values(&reg, "vidu/viduq3-turbo", "resolution"),
        vec!["540p".to_string(), "720p".to_string(), "1080p".to_string()],
        "viduq3-turbo resolutions"
    );
}

/// viduq3-pro's text2video, img2video and start-end2video operations all take
/// a prompt of up to 20000 characters.
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q3/text-to-video.md> (2026-10-12)
#[test]
fn vidu_q3_pro_prompt_limit_is_the_documented_20000() {
    let reg = registry();
    let schema = reg.get("vidu/viduq3-pro").expect("vidu/viduq3-pro missing");
    assert_eq!(schema.prompt.max_length, Some(20000), "viduq3-pro prompt is up to 20000 characters");
}

/// viduq3-pro is accepted by text2video, img2video and start-end2video, but
/// by neither reference2video `model` list, so it must not declare a
/// `reference` role (the adapter sends any reference ref to reference2video).
/// @see <https://platform.vidu.com/docs/reference-to-video.md>
/// @see <https://platform.vidu.com/docs/start-end-to-video.md>, read 2026-09-11
#[test]
fn vidu_q3_pro_has_no_reference_to_video_mode() {
    let reg = registry();
    let schema = reg.get("vidu/viduq3-pro").expect("vidu/viduq3-pro missing");
    assert!(schema.capabilities.text_to_video, "viduq3-pro is a text2video model");
    assert!(schema.capabilities.image_to_video, "viduq3-pro is an img2video model");
    let roles = &schema.ref_inputs.as_ref().expect("vidu/viduq3-pro declares no ref_inputs").roles;
    assert!(roles.contains_key("first_frame") && roles.contains_key("last_frame"));
    assert!(!roles.contains_key("reference"), "vidu/viduq3-pro declares a reference role; reference2video does not accept viduq3-pro");
    match schema.params.get("duration_seconds") {
        Some(ParamSpec::Int(f)) => {
            assert_eq!(f.min, Some(1), "viduq3-pro accepts 1s clips");
            assert_eq!(f.max, Some(16), "q3 models go to 16s");
        }
        other => panic!("viduq3-pro duration_seconds is {other:?}"),
    }
}

/// q3 models take `audio` (native audio-video, default true) and do not take
/// `bgm` ("BGM does not available in q3 models").
/// @see <https://platform.vidu.com/docs/text-to-video.md>
/// @see <https://platform.vidu.com/docs/image-to-video.md>, read 2026-09-11
#[test]
fn vidu_q3_models_allowlist_audio_but_not_bgm() {
    let reg = registry();
    for id in ["vidu/viduq3-turbo", "vidu/viduq3-pro"] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        // PixelGenie L10: Vidu's own `audio` is the canonical `audio` (default on for q3).
        assert!(matches!(schema.params.get("audio"), Some(ParamSpec::Bool(b)) if b.default == Some(true)), "{id} is missing audio");
        assert!(!schema.extra_allowlist.iter().any(|k| k == "bgm"), "{id} allowlists bgm, which q3 models do not support");
    }
}

/// viduq2-pro-fast is only in img2video's and start-end2video's `model`
/// values: no text-to-video, no reference role, a required start frame, and
/// no aspect_ratio (neither endpoint takes one). 720p / 1080p only, and 1-10s
/// (start-end2video went from 1-8s to 1-10s by 2026-10-12).
/// @see <https://platform.vidu.com/docs/image-to-video.md>
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q2/start-end-to-video.md>, read 2026-10-12
#[test]
fn vidu_q2_pro_fast_is_image_to_video_only() {
    let reg = registry();
    let schema = reg.get("vidu/viduq2-pro-fast").expect("vidu/viduq2-pro-fast missing");
    assert!(!schema.capabilities.text_to_video, "text2video does not accept viduq2-pro-fast");
    assert!(schema.capabilities.image_to_video);
    let ri = schema.ref_inputs.as_ref().expect("vidu/viduq2-pro-fast declares no ref_inputs");
    let first = ri.roles.get("first_frame").expect("viduq2-pro-fast declares no first_frame role");
    assert!(first.required && first.min_count == 1, "both viduq2-pro-fast endpoints need the start frame: {first:?}");
    assert!(!ri.roles.contains_key("reference"), "reference2video does not accept viduq2-pro-fast");
    assert!(aspect_ratios(&reg, "vidu/viduq2-pro-fast").is_empty(), "img2video / start-end2video take no aspect_ratio");
    assert_eq!(enum_values(&reg, "vidu/viduq2-pro-fast", "resolution"), vec!["720p".to_string(), "1080p".to_string()], "viduq2-pro-fast resolutions (no 540p)");
    match schema.params.get("duration_seconds") {
        Some(ParamSpec::Int(f)) => {
            assert_eq!(f.min, Some(1), "viduq2-pro-fast accepts 1s clips");
            assert_eq!(f.max, Some(10), "start-end2video takes viduq2-pro-fast to 10s");
        }
        other => panic!("viduq2-pro-fast duration_seconds is {other:?}"),
    }
}

// ─── pixverse: 2026-09-11 drift decisions applied ───────────────────────────

/// V6 and C1 (PixVerse's two recommended models) serve text/, img/ and
/// transition/generate with "v6/c1 : 1~15" second durations, the extended
/// aspect-ratio list "16:9, 4:3, 1:1, 3:4, 9:16, 2:3, 3:2, 21:9", and
/// `generate_audio_switch` ("Supported in v5.5/v5.6/v6/c1 models").
/// @see <https://docs.platform.pixverse.ai/text-to-video-generation-13016634e0.md>
/// @see <https://docs.platform.pixverse.ai/capability-matrix-2144288m0.md>, read 2026-09-11
#[test]
fn pixverse_v6_and_c1_are_carried_with_their_documented_contract() {
    let reg = registry();
    for id in ["pixverse/v6", "pixverse/c1"] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(schema.capabilities.text_to_video, "{id} serves text/generate");
        assert!(schema.capabilities.image_to_video, "{id} serves img/generate");
        // "duration: type: integer, minimum: 1, maximum: 15" (C5): declared in
        // whole seconds, a fraction is rounded before the per-second price —
        // the adapter used to truncate 5.5 s to 5 after billing 5.5 (2026-11-03).
        match schema.params.get("duration_seconds") {
            Some(ParamSpec::Int(f)) => {
                assert_eq!(f.min, Some(1), "{id} takes 1-15s");
                assert_eq!(f.max, Some(15), "{id} takes 1-15s");
            }
            other => panic!("{id} duration_seconds is {other:?}"),
        }
        let ratios = aspect_ratios(&reg, id);
        for ar in ["2:3", "3:2", "21:9"] {
            assert!(ratios.contains(&ar.to_string()), "{id} does not advertise {ar:?}, a v6/c1 aspect ratio");
        }
        // PixelGenie L10: generate_audio_switch is the canonical `audio` (default off).
        assert!(matches!(schema.params.get("audio"), Some(ParamSpec::Bool(b)) if b.default == Some(false)), "{id} is missing audio (generate_audio_switch)");
    }
}

/// PixVerse V6 Max (new 2026-11-03): "V6 Max (`v6-max`) supports text-to-video
/// and image-to-video only" — no first-and-last-frame transition and no
/// references ("V6 Max is not supported by this endpoint") — with the
/// capability map's "1-15 seconds", "360p / 540p / 720p / 1080p", "16:9 /
/// 9:16 / 4:3 / 3:4 / 1:1 / 2:3 / 3:2 / 21:9" and "optional native audio".
/// Priced per second: 9 credits at 540p, so the default 5 s clip is $0.20.
/// @see <https://docs.platform.pixverse.ai/pixverse-api-pricing-2394995m0.md> (2026-12-23)
/// @see <https://docs.platform.pixverse.ai/model-capability-map-2394982m0.md> (2026-12-23)
/// @see <https://docs.platform.pixverse.ai/reference-to-video-fusion-43051214e0.md> (2026-12-23)
#[test]
fn pixverse_v6_max_is_carried_with_its_documented_contract() {
    let id = "pixverse/v6-max";
    let reg = registry();
    let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
    assert!(schema.capabilities.text_to_video && schema.capabilities.image_to_video);
    match schema.params.get("duration_seconds") {
        Some(ParamSpec::Int(d)) => assert_eq!((d.min, d.max, d.default), (Some(1), Some(15), Some(5))),
        other => panic!("{id} duration_seconds is {other:?}"),
    }
    let roles: Vec<&str> = schema.ref_inputs.as_ref().unwrap().roles.keys().map(String::as_str).collect();
    assert_eq!(roles, ["first_frame"], "no last frame on V6 Max");
    assert_eq!(aspect_ratios(&reg, id).len(), 8);
    assert!(matches!(schema.params.get("audio"), Some(ParamSpec::Bool(_))), "optional native audio");
    assert!((schema.pricing.base_cost_usd - 0.2).abs() < 1e-9);
}

/// `generate_multi_clip_switch`: "Set true for multiple clips on v6-max, v6 or
/// v5.5. For c1 and v7, describe shots in the prompt. For other models, omit
/// this field or use false."
/// @see <https://docs.platform.pixverse.ai/text-to-video-13016634e0.md> (2026-12-23)
/// @see <https://docs.platform.pixverse.ai/image-to-video-13016633e0.md> (2026-12-23)
#[test]
fn pixverse_multi_clip_switch_is_allowlisted_on_v6_not_c1() {
    let reg = registry();
    let has = |id: &str| reg.get(id).unwrap_or_else(|| panic!("{id} missing")).extra_allowlist.iter().any(|k| k == "generate_multi_clip_switch");
    for id in ["pixverse/v6", "pixverse/v6-max", "pixverse/v5.5"] {
        assert!(has(id), "{id} supports generate_multi_clip_switch");
    }
    for id in ["pixverse/v7", "pixverse/c1", "pixverse/v5.6", "pixverse/v5"] {
        assert!(!has(id), "{id} allowlists generate_multi_clip_switch, which PixVerse documents for v6-max, v6 and v5.5 only");
    }
}

// ─── minimax: 2026-09-11 drift decisions applied ────────────────────────────

/// MiniMax-Hailuo-2.3-Fast is in the image-to-video `model` enum only (not
/// text-to-video, not first & last frame), and the i2v request requires
/// `first_frame_image`. It takes 768P / 1080P (6 or 10 s, 10 s at 768P only)
/// and `fast_pretreatment`.
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-i2v.md>
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-t2v.md>, read 2026-09-11
#[test]
fn minimax_hailuo_2_3_fast_is_image_to_video_only() {
    let reg = registry();
    let id = "minimax/MiniMax-Hailuo-2.3-Fast";
    let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
    assert!(!schema.capabilities.text_to_video, "{id} advertises text-to-video; the t2v model enum has no MiniMax-Hailuo-2.3-Fast");
    assert!(schema.capabilities.image_to_video);
    let ri = schema.ref_inputs.as_ref().unwrap_or_else(|| panic!("{id} declares no ref_inputs"));
    let first = ri.roles.get("first_frame").unwrap_or_else(|| panic!("{id} declares no first_frame role"));
    assert!(first.required && first.min_count == 1 && first.max_count == 1, "first_frame_image is required, exactly one image: {first:?}");
    assert!(!ri.roles.contains_key("last_frame"), "{id} declares a last_frame role, but fl2v only accepts MiniMax-Hailuo-02");
    assert_eq!(enum_values(&reg, id, "resolution"), vec!["768P".to_string(), "1080P".to_string()], "{id} resolutions");
    match schema.params.get("duration_seconds") {
        Some(ParamSpec::Float(f)) => {
            assert_eq!(f.min, Some(6.0), "{id} takes 6 or 10 s");
            assert_eq!(f.max, Some(10.0), "{id} takes 6 or 10 s");
        }
        other => panic!("{id} duration_seconds is {other:?}"),
    }
    assert!(schema.extra_allowlist.iter().any(|k| k == "fast_pretreatment"), "{id} extra_allowlist is missing fast_pretreatment: {:?}", schema.extra_allowlist);
}

// ─── recraft: 2026-09-11 drift decisions applied ────────────────────────────

/// The three vector (SVG) models are carried, and none declares a pixel
/// `size`: for vector models the Appendix lists aspects only (`w:h`, no WxH),
/// which an enumerated WxH size cannot express.
/// @see <https://www.recraft.ai/docs/api-reference/appendix.md> ("List of supported image sizes"), read 2026-09-11
#[test]
fn recraft_vector_models_are_carried_without_a_pixel_size() {
    let reg = registry();
    for id in ["recraft/recraftv4_1_vector", "recraft/recraftv4_1_pro_vector", "recraft/recraftv2_vector"] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(schema.capabilities.text_to_image, "{id} is a text-to-image model");
        assert!(!schema.params.contains_key("size"), "{id} declares a size; Recraft vector models take aspect ratios only");
        assert!(matches!(schema.params.get("seed"), Some(ParamSpec::Seed(_))), "{id} declares no seed param (random_seed applies to all models)");
        assert!(schema.tags.iter().any(|t| t == "vector"), "{id} is not tagged vector");
    }
}

/// Per-generation rules for the vector models: V4.1 Vector / Pro Vector take
/// 10000-char prompts, no negative_prompt ("V2 / V3 models") and no curated
/// style (styles via style_id); V2 Vector takes 1000-char prompts,
/// negative_prompt, and the V2 Vector curated styles (default `Vector art`).
/// @see <https://www.recraft.ai/docs/api-reference/appendix.md> ("Maximum prompt length")
/// @see <https://www.recraft.ai/docs/api-reference/endpoints.md> (Generate image → Parameters)
/// @see <https://www.recraft.ai/docs/api-reference/styles.md> ("Recraft V2 Vector"), read 2026-09-11
#[test]
fn recraft_vector_models_follow_their_generation_rules() {
    let reg = registry();
    for id in ["recraft/recraftv4_1_vector", "recraft/recraftv4_1_pro_vector"] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(schema.prompt.max_length, Some(10000), "{id} prompt max_length");
        assert!(!schema.params.contains_key("negative_prompt"), "{id} declares negative_prompt, a V2 / V3 parameter");
        assert!(!schema.params.contains_key("style"), "{id} advertises a curated `style`");
        assert!(schema.extra_allowlist.iter().any(|k| k == "style_id"), "{id} must allowlist style_id, its only style input");
    }
    let id = "recraft/recraftv2_vector";
    let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
    assert_eq!(schema.prompt.max_length, Some(1000), "{id} prompt max_length");
    assert!(schema.params.contains_key("negative_prompt"), "{id} should declare negative_prompt");
    let styles = enum_values(&reg, id, "style");
    for s in ["Vector art", "Icon", "Line art"] {
        assert!(styles.contains(&s.to_string()), "{id} does not offer the {s:?} style");
    }
    match schema.params.get("style") {
        Some(ParamSpec::String(s)) => {
            assert_eq!(s.default.as_deref(), Some("Vector art"), "{id} default style")
        }
        other => panic!("{id} style is {other:?}"),
    }
}

// ─── openai: 2026-09-11 drift decisions applied ─────────────────────────────

/// GPT Image 2.5 Sunburst and Flare (snapshots `*-2026-09-08`): both take
/// images/generations and images/edits (inpainting a listed feature), add the
/// `xhigh` and `max` quality settings on top of GPT Image 2's
/// `low|medium|high|auto` (default `auto`), and share gpt-image-2's custom
/// sizes (both edges multiples of 16, neither above 3840).
/// @see <https://developers.openai.com/api/docs/models/gpt-image-2.5-sunburst> (2026-09-11)
/// @see <https://developers.openai.com/api/docs/models/gpt-image-2.5-flare> (2026-09-11)
/// @see <https://developers.openai.com/api/docs/guides/image-generation> ("Size and quality options", 2026-09-11)
#[test]
fn openai_gpt_image_2_5_models_advertise_xhigh_and_max_quality() {
    let reg = registry();
    for id in ["openai/gpt-image-2.5-sunburst", "openai/gpt-image-2.5-flare"] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing from the catalog"));
        assert!(
            schema.capabilities.text_to_image && schema.capabilities.image_to_image && schema.capabilities.inpainting,
            "{id}: images/generations plus images/edits (with mask inpainting)"
        );
        assert_eq!(enum_values(&reg, id, "quality"), ["auto", "low", "medium", "high", "xhigh", "max"], "{id}: the GPT Image 2.5 quality settings");
        match schema.params.get("size") {
            Some(ParamSpec::Size(litegen::capabilities::schema::SizeSpec::Freeform(f))) => {
                assert_eq!(f.multiple_of, Some(16), "{id}: edges are multiples of 16");
                assert_eq!((f.max_width, f.max_height), (3840, 3840), "{id}: neither edge may exceed 3840");
            }
            other => panic!("{id} size is {other:?}, expected a freeform WxH size"),
        }
        assert_eq!(schema.prompt.max_length, Some(32000), "{id}: 32000 characters for the GPT image models");
    }
}

/// GPT Image 2.6 Sunburst and Flare (model-drift run, 2026-11-16): both pages
/// list images/generations and images/edits "Supported" and no "Supported
/// features" (the 2.5 pages list inpainting), so they edit with images but no
/// mask; quality "`low`, `medium`, `high`, `xhigh`, and `max`" (and the
/// reference's `auto`); `complexity` "`low`, `medium`, and `high`"; and the
/// calculator's 2.6 medium image at 1024x1024 is 1,449 output tokens at "$30
/// per million billable tokens" = $0.04347.
/// @see <https://developers.openai.com/api/docs/models/gpt-image-2.6-sunburst.md> (2026-11-16)
/// @see <https://developers.openai.com/api/docs/models/gpt-image-2.6-flare.md> (2026-11-16)
/// @see <https://developers.openai.com/api/docs/guides/image-generation.md> (2026-11-16)
#[test]
fn openai_gpt_image_2_6_models_are_carried_with_their_documented_contract() {
    let reg = registry();
    for id in ["openai/gpt-image-2.6-sunburst", "openai/gpt-image-2.6-flare"] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing from the catalog"));
        assert!(schema.capabilities.text_to_image && schema.capabilities.image_to_image, "{id}: generations and edits");
        assert!(!schema.capabilities.inpainting, "{id}: no mask is documented for 2.6");
        assert_eq!(enum_values(&reg, id, "quality"), ["auto", "low", "medium", "high", "xhigh", "max"], "{id}");
        assert_eq!(enum_values(&reg, id, "output_format"), ["png", "webp", "jpeg"], "{id}: raster formats only");
        // "For transparent backgrounds, use a supported model such as GPT Image 2.6
        // Sunburst or Flare and set `output_format` to `png` or `webp`" (the
        // `background` of both endpoints' schemas, 2026-12-23).
        assert_eq!(enum_values(&reg, id, "background"), ["transparent", "opaque"], "{id}");
        let ri = schema.ref_inputs.as_ref().unwrap_or_else(|| panic!("{id} declares no ref_inputs"));
        assert!(!ri.roles.contains_key("mask"), "{id}: no mask role");
        assert_eq!((ri.max_total, ri.roles.get("reference").map(|r| r.max_count)), (16, Some(15)), "{id}: 16 images");
        let served = serde_json::to_value(schema).unwrap();
        assert_eq!(served["extra_params"]["complexity"]["enum_values"], serde_json::json!(["low", "medium", "high"]), "{id}");
        assert!(schema.extra_allowlist.iter().any(|k| k == "complexity"), "{id}: complexity passes through");
        assert!((schema.pricing.base_cost_usd - 0.0435).abs() < 1e-9, "{id}: 1,449 tokens x $30/1M");
        assert_eq!(schema.prompt.max_length, Some(32000), "{id}");
    }
}

/// OpenAI's own table (the image guide's "Calculating costs": "Estimated output
/// tokens and Standard cost per image, excluding inputs and partial images"),
/// at 1024 × 1024 and at "1536 × 1024 or 1024 × 1536", which cost less: the
/// rows charged those two 1.5 times the square, near twice OpenAI's price.
/// @see <https://developers.openai.com/api/docs/guides/image-generation.md> (2026-12-23)
#[test]
fn gpt_image_prices_are_openais_published_table() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    const TABLE: &[(&str, &str, f64, f64)] = &[
        ("gpt-image-2", "low", 0.00588, 0.00474),
        ("gpt-image-2", "medium", 0.05268, 0.04116),
        ("gpt-image-2", "high", 0.21072, 0.16464),
        ("gpt-image-2.5", "low", 0.00588, 0.00474),
        ("gpt-image-2.5", "medium", 0.01317, 0.01029),
        ("gpt-image-2.5", "high", 0.05268, 0.04116),
        ("gpt-image-2.5", "xhigh", 0.09366, 0.07377),
        ("gpt-image-2.5", "max", 0.21072, 0.16464),
        ("gpt-image-2.6", "low", 0.02472, 0.01992),
        ("gpt-image-2.6", "medium", 0.04347, 0.03396),
        ("gpt-image-2.6", "high", 0.05268, 0.04116),
        ("gpt-image-2.6", "xhigh", 0.09366, 0.07377),
        ("gpt-image-2.6", "max", 0.21072, 0.16464),
    ];
    let reg = registry();
    let price = |id: &str, quality: &str, size: &str| {
        let req = serde_json::json!({ "model": id, "prompt": "x", "size": size, "quality": quality });
        let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        unit_price_usd(m, &PriceFacts::new(m, &base, &req))
    };
    let (mut rows, mut wrong) = (0, Vec::new());
    for m in reg.all().filter(|m| m.provider == "openai") {
        let family = m.id.trim_start_matches("openai/").trim_end_matches("-sunburst").trim_end_matches("-flare").to_string();
        for (_, quality, square, oblong) in TABLE.iter().filter(|(f, ..)| *f == family) {
            rows += 1;
            for (size, want) in [("1024x1024", square), ("1536x1024", oblong), ("1024x1536", oblong)] {
                let got = price(&m.id, quality, size);
                // The rows round OpenAI's figures to a hundredth of a cent or so.
                if (got - want).abs() > want * 0.005 + 0.00015 {
                    wrong.push(format!("{} {quality} {size}: {got:.5}, OpenAI's table says {want}", m.id));
                }
            }
        }
    }
    assert_eq!(rows, 3 + 2 * 5 + 2 * 5, "every OpenAI row's qualities are in the table");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Past the table, GPT Image 2.5 and 2.6 are priced as the calculator on that
/// page prices a square: tokens grow with 2,000,000 plus the pixels, not with
/// the pixels alone, so 2048x2048 is 2.03 times 1024x1024, not 4. A wide image
/// costs OpenAI less than the square with its pixels, so no size is under-billed.
/// @see <https://developers.openai.com/api/docs/guides/image-generation.md> ("Calculating costs", 2026-12-23)
#[test]
fn a_larger_gpt_image_2_5_or_2_6_is_priced_as_openais_calculator_prices_a_square() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    // What the calculator answers for each size at `medium`, in tokens at $30 per 1M.
    const TOKENS: &[(&str, &str, f64, bool)] = &[
        ("2.5", "2048x2048", 892.0, true),
        ("2.5", "2880x2880", 1483.0, true),
        ("2.5", "2048x1152", 367.0, false),
        ("2.5", "3840x2160", 865.0, false),
        ("2.6", "2048x2048", 2944.0, true),
        ("2.6", "2880x2880", 4894.0, true),
        ("2.6", "2048x1152", 1212.0, false),
        ("2.6", "3840x2160", 2855.0, false),
    ];
    let reg = registry();
    for (family, size, tokens, square) in TOKENS {
        for kind in ["sunburst", "flare"] {
            let id = format!("openai/gpt-image-{family}-{kind}");
            let m = reg.get(&id).unwrap_or_else(|| panic!("{id} missing"));
            let req = serde_json::json!({ "model": id, "prompt": "x", "size": size, "quality": "medium" });
            let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
            let got = unit_price_usd(m, &PriceFacts::new(m, &base, &req));
            let want = tokens * 30.0 / 1e6;
            assert!(got > want * 0.995, "{id} {size}: {got:.5} is below OpenAI's {want:.5}");
            // A 16:9 image is billed as its square: at most 1.75 times OpenAI's figure.
            assert!(got < want * if *square { 1.005 } else { 1.75 }, "{id} {size}: {got:.5}, OpenAI's is {want:.5}");
        }
    }
}

/// Vendors that bill by the token bill the text they are sent. A short prompt
/// is a hundredth of a cent, in a row's base price. The longest a row takes
/// can cost more than its image, so each such row charges the tokens past a
/// prompt's first 1,000 at the rate its vendor's page gives for text input, in
/// USD per 1M tokens:
///
/// - OpenAI: "gpt-image-2.6-sunburst | Text | $5.00", and the same for each other
///   model of its table.
/// - Google, "Input price": "$1.50 (text/image/video)" for Nano Banana 3 and 2.1,
///   "$0.50 (text/image)", "$0.25 (text/image/video)", "$0.30 (text / image)" and,
///   for 3 Pro Image, "$2.00 (text/image)".
/// - MiniMax: "Input Text $ / M tokens … $2.30" for both H3-Image models.
/// - fal, for the models it resells: GPT Image "Text tokens (per 1M): $5.00 input",
///   Nano Banana 3 and 2.1 "$1.764 input", Lite "$0.3125 input", MAI-Image-2.7 "$5 per
///   million text input tokens" and its Flash "$1.75", MiniMax H3 Image "$2.30 per 1M
///   input text tokens" and "$23 per 10 million", and Gemini Omni Flash 1.2 "input
///   tokens at a rate of $1.50 per million tokens (tokens of text / image / video)".
///
/// @see <https://developers.openai.com/api/docs/pricing.md> (2026-12-26)
/// @see <https://aistudio.google.com/docs/pricing> (2026-12-26)
/// @see <https://platform.minimax.io/docs/pricing/overview.md> (2026-12-26)
/// @see <https://fal.ai/models/{endpoint}/llms.txt> (2026-12-26), each row's `docs_url`
#[test]
fn a_model_billed_by_the_token_charges_for_a_long_prompt() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    const PER_MILLION: &[(&str, f64)] = &[
        ("openai/gpt-image-2", 5.0),
        ("openai/gpt-image-2.5-sunburst", 5.0),
        ("openai/gpt-image-2.5-flare", 5.0),
        ("openai/gpt-image-2.6-sunburst", 5.0),
        ("openai/gpt-image-2.6-flare", 5.0),
        ("google/gemini-nano-banana-3", 1.5),
        ("google/gemini-nano-banana-2.1", 1.5),
        ("google/gemini-3.1-flash-image", 0.5),
        ("google/gemini-3.1-flash-lite-image", 0.25),
        ("google/gemini-3-pro-image", 2.0),
        ("google/gemini-2.5-flash-image", 0.3),
        ("minimax/MiniMax-H3-Image", 2.3),
        ("minimax/MiniMax-H3-Image-Highspeed", 2.3),
        ("fal/gpt-image-2", 5.0),
        ("fal/gpt-image-2.5-sunburst", 5.0),
        ("fal/gpt-image-2.5-flare", 5.0),
        ("fal/gpt-image-2.6-sunburst", 5.0),
        ("fal/gpt-image-2.6-flare", 5.0),
        ("fal/nano-banana-3", 1.764),
        ("fal/nano-banana-2.1", 1.764),
        ("fal/nano-banana-lite", 0.3125),
        ("fal/mai-image-2.7", 5.0),
        ("fal/mai-image-2.7-flash", 1.75),
        ("fal/minimax-h3-image", 2.3),
        ("fal/minimax-h3-image-highspeed", 2.3),
        ("fal/gemini-omni-flash-1.2", 1.5),
        ("fal/gemini-omni-flash-1.2-extend-video", 1.5),
        ("fal/gemini-omni-flash-1.2-edit-video", 1.5),
    ];
    let reg = registry();
    let price = |m: &litegen::capabilities::ModelSchema, bytes: usize, asked: &serde_json::Value| {
        let mut req = serde_json::json!({ "model": m.id, "prompt": "a".repeat(bytes) });
        req.as_object_mut().unwrap().extend(asked.as_object().unwrap().clone());
        let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
        unit_price_usd(m, &PriceFacts::new(m, &base, &req))
    };
    let mut wrong = Vec::new();
    for (id, rate) in PER_MILLION {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        // On top of whatever the rest of the request comes to.
        let resolution = m.string_default("resolution").map(str::to_string);
        for asked in [serde_json::json!({}), serde_json::json!({ "resolution": resolution, "quality": "low", "size": "1536x1024" })] {
            let more = price(m, 12_000, &asked) - price(m, 4_000, &asked);
            if (more - 2_000.0 * rate / 1e6).abs() > 1e-9 {
                wrong.push(format!("{id} {asked}: 2,000 tokens more cost ${more:.7}, at ${rate} per 1M ${:.7}", 2_000.0 * rate / 1e6));
            }
        }
        let long = price(m, 4_000, &serde_json::json!({})) - price(m, 1, &serde_json::json!({}));
        assert!(long.abs() < 1e-12, "{id}: the first 1,000 are in its base price");
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // Any other free text such a row takes would be a way past the rule: what
    // the fact counts (`negative_prompt`, a `system_prompt`), or a label no
    // model reads.
    const COUNTED_OR_UNREAD: &[&str] = &["negative_prompt", "extra.system_prompt", "extra.user", "extra.safety_identifier"];
    for (id, _) in PER_MILLION {
        use litegen::capabilities::ParamSpec;
        let m = reg.get(id).unwrap();
        let extras = m.extra_params.iter().map(|(k, spec)| (format!("extra.{k}"), spec));
        for (name, spec) in m.params.iter().map(|(k, spec)| (k.clone(), spec)).chain(extras) {
            let free = match spec {
                ParamSpec::String(s) => s.enum_values.is_empty() && s.pattern.is_none(),
                ParamSpec::Layout(_) | ParamSpec::AnimationList(_) => true,
                _ => false,
            };
            assert!(!free || COUNTED_OR_UNREAD.contains(&name.as_str()), "{id} takes text in {name}, which its price doesn't count");
        }
        assert!(m.extra_allowlist.iter().all(|k| m.extra_params.contains_key(k)), "{id}: an extra with no type may hold any text");
    }
    // No other row counts a prompt, and none of OpenAI's and Google's own does without.
    for m in reg.all().filter(|m| m.provider != "mock") {
        let counts = m.pricing.variable_pricing.iter().any(|r| r.per_item.as_deref() == Some("prompt_tokens_over_1000"));
        let listed = PER_MILLION.iter().any(|(id, _)| *id == m.id);
        assert_eq!(counts, listed, "{}", m.id);
        let by_the_token = ["openai", "google"].contains(&m.provider.as_str()) && m.prompt.max_length != Some(0);
        assert!(listed || !by_the_token, "{} is billed by the token: what does its text cost?", m.id);
    }
}

/// OpenAI and Google bill the images a request sends as well as the
/// one it gets, by the token, and the rows charged for the second only: an
/// edit with 16 images cost the operator some 15 times what it was sold for.
///
/// - OpenAI publishes the rate ("$8.00" per 1M image input tokens) and no count
///   (its calculator "estimates output costs only"). fal's page for the same
///   models works out "about $0.008" an image to 1024x1024 and "about $0.012" at
///   3840x2160, and the quote can't see which: $0.012, as on fal's rows. Nobody
///   names a price for a mask.
/// - Google counts 1,120 tokens an image on Gemini 3 ("`unspecified` (Default) |
///   1120"), at each model's input rate, and "560 tokens or $0.0011 per image"
///   on 3 Pro Image. 2.5 Flash Image counts 258 a tile of 768x768: four of them.
///
/// @see <https://developers.openai.com/api/docs/pricing.md> (2026-12-23)
/// @see <https://fal.ai/models/openai/gpt-image-2.5/flare/edit> (2026-12-23)
/// @see <https://aistudio.google.com/docs/media-resolution> (2026-12-23)
/// @see <https://aistudio.google.com/docs/pricing> (2026-12-23)
#[test]
fn a_model_billed_by_the_token_charges_for_the_images_it_is_sent() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    /// The row, one image's price, and a mask's.
    const EACH: &[(&str, f64, f64)] = &[
        ("openai/gpt-image-2", 0.012, 0.0),
        ("openai/gpt-image-2.5-sunburst", 0.012, 0.0),
        ("openai/gpt-image-2.5-flare", 0.012, 0.0),
        ("openai/gpt-image-2.6-sunburst", 0.012, 0.0),
        ("openai/gpt-image-2.6-flare", 0.012, 0.0),
        ("google/gemini-nano-banana-3", 0.00168, 0.00168),
        ("google/gemini-nano-banana-2.1", 0.00168, 0.0),
        ("google/gemini-3.1-flash-image", 0.00056, 0.0),
        ("google/gemini-3.1-flash-lite-image", 0.00028, 0.0),
        ("google/gemini-3-pro-image", 0.0011, 0.0),
        ("google/gemini-2.5-flash-image", 0.00031, 0.0),
    ];
    let reg = registry();
    let mut priced: Vec<&str> = EACH.iter().map(|(id, ..)| *id).collect();
    // An upscale takes exactly one image, whose price is in its base.
    let mut billed: Vec<&str> = reg
        .all()
        .filter(|m| ["openai", "google"].contains(&m.provider.as_str()) && m.ref_inputs.is_some() && !m.id.ends_with("-upscale"))
        .map(|m| m.id.as_str())
        .collect();
    priced.sort_unstable();
    billed.sort_unstable();
    assert_eq!(billed, priced, "every row of the two that takes images");

    for (id, each, mask) in EACH {
        let m = reg.get(id).unwrap();
        let price = |roles: &[&str], params: serde_json::Value| {
            let refs: Vec<_> = roles.iter().map(|role| serde_json::json!({ "type": "url", "value": "https://x/a.png", "role": role })).collect();
            let base: litegen::types::BaseGenerationRequest =
                serde_json::from_value(serde_json::json!({ "model": id, "prompt": "x", "reference_images": refs })).unwrap();
            unit_price_usd(m, &PriceFacts::new(m, &base, &params))
        };
        let refs = m.ref_inputs.as_ref().unwrap();
        let several = if refs.roles.contains_key("reference") { ["init", "reference", "reference"] } else { ["init"; 3] };
        // At any size, quality or tier: the output's price moves, an input's doesn't.
        for params in
            [serde_json::json!({}), serde_json::json!({ "size": "1536x1024", "quality": "low" }), serde_json::json!({ "quality": "high", "resolution": "2K" })]
        {
            let (none, one, three) = (price(&[], params.clone()), price(&several[..1], params.clone()), price(&several, params.clone()));
            assert!((one - none - each).abs() < 1e-9, "{id} {params}: one image adds {}", one - none);
            assert!((three - none - 3.0 * each).abs() < 1e-9, "{id} {params}: three images add {}", three - none);
            if refs.roles.contains_key("mask") {
                let masked = price(&["init", "mask"], params.clone());
                assert!((masked - one - mask).abs() < 1e-9, "{id} {params}: a mask adds {}", masked - one);
            }
        }
        // A box litegen draws as the mask is sent as one.
        if m.params.contains_key("region") && *mask > 0.0 {
            let boxed = price(&["init"], serde_json::json!({ "region": { "x": 0.1, "y": 0.1, "w": 0.5, "h": 0.5 } }));
            assert!((boxed - price(&["init"], serde_json::json!({})) - mask).abs() < 1e-9, "{id}: a region adds its mask");
        }
    }
}

// ─── bfl: 2026-09-11 drift decisions applied ────────────────────────────────

/// FLUX.2 [max] (`POST /v1/flux-2-max`) takes the same `Flux2Inputs` body as
/// FLUX.2 [pro]: text-to-image plus `input_image` editing, and `disable_pup`
/// to turn off the prompt upsampling [pro] and [max] apply by default.
/// @see <https://api.bfl.ai/openapi.json> (/v1/flux-2-max, 2026-09-11)
#[test]
fn bfl_flux_2_max_is_advertised_with_the_flux2_request_shape() {
    let id = "bfl/flux-2-max";
    let reg = registry();
    let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing from the catalog"));
    assert!(schema.capabilities.text_to_image && schema.capabilities.image_to_image, "{id}: generate or edit");
    assert!(schema.ref_inputs.as_ref().is_some_and(|r| r.roles.contains_key("init")), "{id}: the edit base is sent as `input_image`");
    assert!(schema.extra_allowlist.iter().any(|k| k == "disable_pup"), "{id}: Flux2Inputs documents disable_pup");
    assert!(matches!(schema.params.get("size"), Some(ParamSpec::Size(_))), "{id}: FLUX.2 takes width/height");
}

/// FLUX.2 [klein] 9B (`POST /v1/flux-2-klein-9b`) takes `Flux2KleinInputs`:
/// "like Pro but max 4 images", and without `disable_pup` ([klein] "does not
/// include prompt upsampling").
/// @see <https://api.bfl.ai/openapi.json> (/v1/flux-2-klein-9b, 2026-09-11)
/// @see <https://docs.bfl.ml/flux_2/flux2_overview.md> (2026-09-11)
#[test]
fn bfl_flux_2_klein_9b_is_advertised_without_prompt_upsampling_controls() {
    let id = "bfl/flux-2-klein-9b";
    let reg = registry();
    let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing from the catalog"));
    assert!(schema.capabilities.text_to_image && schema.capabilities.image_to_image, "{id}: generate or edit");
    assert!(!schema.extra_allowlist.iter().any(|k| k == "disable_pup"), "{id}: Flux2KleinInputs has no disable_pup");
    let refs = schema.ref_inputs.as_ref().unwrap_or_else(|| panic!("{id} declares no ref_inputs"));
    assert!(refs.max_total <= 4, "{id}: [klein] takes at most 4 input images");
}

// ─── bfl: vendor feature audit, 2026-11-03 ──────────────────────────────────

/// FLUX.1 [dev] (`POST /v1/flux-dev`): "steps … Number of steps for the image
/// generation process" (1–50, default 28) and "guidance … Guidance scale for
/// image generation" (1.5–5, default 3) are the canonical `steps` and
/// `guidance_scale`, not extras; "image_prompt … Optional base64 encoded image
/// to use as a prompt for generation" is a Redux reference.
/// @see <https://docs.bfl.ml/api-reference/models/generate-an-image-with-flux1-%5Bdev%5D> (2026-11-03)
#[test]
fn bfl_flux_dev_declares_steps_guidance_and_a_redux_reference() {
    let id = "bfl/flux-dev";
    let reg = registry();
    let schema = reg.get(id).expect("flux-dev missing");
    match (schema.params.get("steps"), schema.params.get("guidance_scale")) {
        (Some(ParamSpec::Int(s)), Some(ParamSpec::Float(g))) => {
            assert_eq!((s.min, s.max, s.default), (Some(1), Some(50), Some(28)), "steps 1-50, default 28");
            assert_eq!((g.min, g.max, g.default), (Some(1.5), Some(5.0), Some(3.0)), "guidance 1.5-5, default 3");
        }
        other => panic!("{id} steps / guidance_scale are {other:?}"),
    }
    for k in ["steps", "guidance"] {
        assert!(!schema.extra_allowlist.iter().any(|a| a == k), "{id}: {k} is a declared param, not an extra");
    }
    let refs = schema.ref_inputs.as_ref().expect("flux-dev declares no ref_inputs");
    assert_eq!(refs.roles.get("redux").map(|r| r.max_count), Some(1), "{id}: one image_prompt");
    assert!(schema.capabilities.image_to_image, "{id}: an image prompt is image-to-image");
}

/// FLUX 1.1 [pro] Ultra: "image_prompt … Optional image to remix in base64
/// format", with "image_prompt_strength … Blend between the prompt and the
/// image prompt" (0–1, default 0.1). The blend is the vendor's own extra, not
/// `strength`: there 1 keeps less of the image, here more.
/// @see <https://docs.bfl.ml/api-reference/models/generate-an-image-with-flux11-%5Bpro%5D-ultra-mode> (2026-11-03)
#[test]
fn bfl_flux_ultra_takes_an_image_prompt_to_remix() {
    let id = "bfl/flux-pro-1.1-ultra";
    let reg = registry();
    let schema = reg.get(id).expect("flux-pro-1.1-ultra missing");
    let refs = schema.ref_inputs.as_ref().expect("ultra declares no ref_inputs");
    assert_eq!(refs.roles.get("redux").map(|r| r.max_count), Some(1), "{id}: one image_prompt");
    assert!(schema.capabilities.image_to_image, "{id}: an image prompt is image-to-image");
    assert!(schema.extra_allowlist.iter().any(|a| a == "image_prompt_strength"), "{id}: the blend passes through");
}

/// FLUX.2: "Reference multiple images simultaneously - up to 8 via API".
/// [pro] and [max] take `input_image` … `input_image_8` ("Path to the eighth
/// input image"), [klein] 9B and 4B `input_image` … `input_image_4`. Each row
/// took one.
/// @see <https://docs.bfl.ml/flux_2/flux2_image_editing.md> (2026-11-03)
/// @see <https://docs.bfl.ml/api-reference/models/generate-or-edit-an-image-with-flux2-%5Bpro%5D> (2026-11-03)
#[test]
fn bfl_flux_2_rows_take_every_input_image_the_api_does() {
    let reg = registry();
    for (id, n) in [("bfl/flux-2-pro", 8), ("bfl/flux-2-max", 8), ("bfl/flux-2-klein-9b", 4), ("bfl/flux-2-klein-4b", 4)] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        let refs = schema.ref_inputs.as_ref().unwrap_or_else(|| panic!("{id} declares no ref_inputs"));
        assert_eq!(refs.max_total, n, "{id}: {n} input images");
        assert_eq!(refs.roles.get("init").map(|r| r.max_count), Some(n), "{id}: the init role takes all {n}");
    }
}

// ─── ideogram: Ideogram 4.5, 2026-11-03 ──────────────────────────────────────

/// Ideogram 4.5 (`POST /v2/image/generate/ideogram-4-5`, multipart): prompt,
/// `images` ("max 5 … The first image is the one being edited"), `mask`,
/// `size` ("Without source images, an exact size must be one of the supported
/// 1K/2K presets"; with them "both sides a multiple of 32 … at most 2048x2048
/// pixels"), `background`, `quality` ("Defaults to `medium` with source
/// images and `high` without. `very_low` … requires source images"), `seed`.
/// Price (rendered): Generate Low / Medium / High $0.03 / $0.06 / $0.10, and
/// "with source images" Very Low / Low / Medium / High $0.008 / $0.03 /
/// $0.06 / $0.22, 1K and 2K alike.
/// @see <https://developer.ideogram.ai/v2/api-reference/images/generate/ideogram-4-5.md> (2026-11-03)
/// @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (ResolutionV4, 2026-11-03)
/// @see <https://ideogram.ai/pricing/?pricing_tab=api> (rendered 2026-11-03)
#[test]
fn ideogram_4_5_is_carried_with_its_documented_contract() {
    use litegen::capabilities::schema::SizeSpec;
    let reg = registry();
    let id = "ideogram/ideogram-4-5";
    let m = reg.get(id).expect("ideogram/ideogram-4-5 missing");
    assert_eq!(m.docs_url.as_deref(), Some("https://developer.ideogram.ai/v2/api-reference/images/generate/ideogram-4-5"));
    assert!(m.capabilities.text_to_image && m.capabilities.image_to_image);
    assert!((m.pricing.base_cost_usd - 0.10).abs() < 1e-9, "text-to-image defaults to high");
    match m.params.get("quality") {
        Some(ParamSpec::String(q)) => {
            assert_eq!(q.enum_values, ["very_low", "low", "medium", "high"]);
            assert!(q.default.is_none(), "the vendor's default differs by mode, so none is declared");
        }
        other => panic!("{id} quality: {other:?}"),
    }
    assert_eq!(enum_values(&reg, id, "background"), ["transparent", "opaque"]);
    match m.params.get("size") {
        Some(ParamSpec::Size(SizeSpec::Enum(s))) => {
            assert_eq!(s.values.len(), 32, "ResolutionV4's presets with both sides a multiple of 32");
            assert!(s.values.contains(&(1024, 1024)) && s.values.contains(&(2048, 2048)) && s.values.contains(&(1440, 2880)));
            assert!(s.values.iter().all(|(w, h)| w % 32 == 0 && h % 32 == 0 && (*w as u64) * (*h as u64) <= 2048 * 2048));
        }
        other => panic!("{id} size: {other:?}"),
    }
    let refs = m.ref_inputs.as_ref().expect("refs");
    assert_eq!(refs.roles.get("init").map(|r| r.max_count), Some(1));
    assert_eq!(refs.roles.get("reference").map(|r| r.max_count), Some(4), "five images in all");
    assert!(refs.roles.contains_key("mask"));
    assert_eq!(m.extra_allowlist, ["magic_prompt", "enable_copyright_detection"]);
}

// ─── ideogram: Ideogram 4.6 and the v2 image tools, 2026-12-23 ───────────────

/// What litegen quotes for `id` with these params and an image of each role.
fn quote_with_roles(reg: &CapabilityRegistry, id: &str, params: serde_json::Value, roles: &[&str]) -> f64 {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
    let mut req = serde_json::json!({ "model": id, "prompt": "x" });
    req.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
    req["reference_images"] =
        roles.iter().enumerate().map(|(i, role)| serde_json::json!({ "type": "url", "value": format!("https://e.com/{i}.png"), "role": role })).collect();
    let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
    unit_price_usd(m, &PriceFacts::new(m, &base, &req))
}

/// Ideogram 4.6 (`POST /v2/image/generate/ideogram-4-6`, multipart), 4.5's
/// request with wider limits: `quality` "Defaults to `medium`" in both modes
/// and `very_low` is made from text too; `size` "auto_2k" and "auto_4k" (the
/// tiers) or an exact one, "both sides a multiple of 32 and at least 256px, no
/// side longer than 8192px, a total of at most 4096x4096 pixels, and an aspect
/// ratio of at most 6:1".
///
/// "Output over 2048x2048 pixels is billed at the 4K rate.": Very Low / Low /
/// Medium / High $0.008 / $0.03 / $0.06 / $0.10, and Low / Medium / High $0.06 /
/// $0.12 / $0.20 at 4K; with source images High is $0.22, and at 4K Medium
/// $0.20 and High $0.60.
/// @see <https://developer.ideogram.ai/v2/api-reference/images/generate/ideogram-4-6.md> (2026-12-23)
/// @see <https://ideogram.ai/api/usage-pricing/catalog> (2026-12-23)
#[test]
fn ideogram_4_6_is_carried_with_its_documented_contract() {
    use litegen::capabilities::schema::SizeSpec;
    use serde_json::json as j;
    let reg = registry();
    let id = "ideogram/ideogram-4-6";
    let m = reg.get(id).expect("ideogram/ideogram-4-6 missing");
    assert_eq!(m.docs_url.as_deref(), Some("https://developer.ideogram.ai/v2/api-reference/images/generate/ideogram-4-6"));
    assert!(m.capabilities.text_to_image && m.capabilities.image_to_image && m.capabilities.inpainting);
    assert_eq!(m.prompt.max_length, Some(10000));
    assert_eq!(enum_values(&reg, id, "quality"), ["very_low", "low", "medium", "high"]);
    assert_eq!(m.string_default("quality"), Some("medium"), "\"Defaults to `medium`.\"");
    assert_eq!(enum_values(&reg, id, "resolution"), ["2K", "4K"]);
    match m.params.get("size") {
        Some(ParamSpec::Size(SizeSpec::Freeform(s))) => {
            assert_eq!((s.min_width, s.max_width, s.min_height, s.max_height), (256, 8192, 256, 8192));
            assert_eq!((s.multiple_of, s.max_pixels, s.max_aspect), (Some(32), Some(4096 * 4096), Some(6.0)));
        }
        other => panic!("{id} size: {other:?}"),
    }
    let refs = m.ref_inputs.as_ref().expect("refs");
    assert_eq!((refs.roles["init"].max_count, refs.roles["reference"].max_count, refs.roles["mask"].max_count), (1, 4, 1), "five images and a mask");
    assert_eq!(m.extra_allowlist, ["magic_prompt", "enable_copyright_detection"]);
    let edit = &["init"][..];
    for (params, roles, usd) in [
        (j!({}), &[][..], 0.06),
        (j!({}), edit, 0.06),
        (j!({ "quality": "very_low" }), &[][..], 0.008),
        (j!({ "quality": "low" }), edit, 0.03),
        (j!({ "quality": "high" }), &[][..], 0.10),
        (j!({ "quality": "high" }), edit, 0.22),
        (j!({ "quality": "low", "resolution": "4K" }), &[][..], 0.06),
        (j!({ "resolution": "4K" }), &[][..], 0.12),
        (j!({ "resolution": "4K" }), edit, 0.20),
        (j!({ "quality": "high", "resolution": "4K" }), &[][..], 0.20),
        (j!({ "quality": "high", "resolution": "4K" }), edit, 0.60),
        // An exact size bills by its pixels: 2048x2048 is 2K, any more is 4K.
        (j!({ "quality": "high", "size": "2048x2048" }), edit, 0.22),
        (j!({ "size": "4096x2048" }), &[][..], 0.12),
        (j!({ "quality": "high", "size": "4096x4096" }), edit, 0.60),
    ] {
        let got = quote_with_roles(&reg, id, params.clone(), roles);
        assert!((got - usd).abs() < 1e-9, "{id} {params} with {roles:?}: {got} (want {usd})");
    }
}

/// Remix (`POST /v2/image/remix/{ideogram-4-6,ideogram-4-5}`): `image` "The
/// image to transform.", `reference_images` "max 4", `quality` low | medium |
/// high (default high), `image_weight` (litegen's `strength`), and `size`:
/// "source" "keeps the source image's shape at 2K. "source_4k" keeps it at 4K."
/// on 4.6, a 4.5 preset on 4.5; no seed and no `magic_prompt`.
///
/// Price: Low / Medium / High $0.03 / $0.06 / $0.10, High $0.22 "with
/// reference images"; 4.6 at 4K $0.06 / $0.12 / $0.20, with them Medium $0.20
/// and High $0.60.
/// @see <https://developer.ideogram.ai/v2/api-reference/images/remix/ideogram-4-6.md> (2026-12-23)
/// @see <https://ideogram.ai/api/usage-pricing/catalog> (2026-12-23)
#[test]
fn ideogram_remix_rows_are_carried_with_their_documented_contract() {
    use litegen::capabilities::schema::SizeSpec;
    use serde_json::json as j;
    let reg = registry();
    for (id, tiers) in [("ideogram/ideogram-4-6-remix", &["2K", "4K"][..]), ("ideogram/ideogram-4-5-remix", &[][..])] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(m.capabilities.image_to_image && !m.capabilities.text_to_image && !m.capabilities.inpainting, "{id}");
        assert_eq!(enum_values(&reg, id, "quality"), ["low", "medium", "high"], "{id}");
        assert_eq!(m.string_default("quality"), Some("high"), "{id}");
        assert_eq!(enum_values(&reg, id, "resolution"), tiers, "{id}");
        assert!(
            matches!(m.params.get("strength"), Some(ParamSpec::Float(s)) if (s.min, s.max, s.default) == (Some(0.0), Some(1.0), None)),
            "{id}: Ideogram picks one when none is sent"
        );
        assert!(!m.params.contains_key("seed") && m.extra_allowlist == ["enable_copyright_detection"], "{id}");
        let roles = &m.ref_inputs.as_ref().unwrap().roles;
        assert_eq!((roles["init"].required, roles["init"].max_count, roles["reference"].max_count), (true, 1, 4), "{id}");
        match (m.params.get("size"), tiers.is_empty()) {
            (Some(ParamSpec::Size(SizeSpec::Freeform(s))), false) => assert_eq!((s.multiple_of, s.max_pixels), (Some(32), Some(4096 * 4096)), "{id}"),
            (Some(ParamSpec::Size(SizeSpec::Enum(s))), true) => assert_eq!(s.values.len(), 32, "{id}: 4.5's presets"),
            other => panic!("{id} size: {other:?}"),
        }
        let guided = &["init", "reference"][..];
        for (params, roles, usd) in
            [(j!({}), &["init"][..], 0.10), (j!({}), guided, 0.22), (j!({ "quality": "low" }), guided, 0.03), (j!({ "quality": "medium" }), guided, 0.06)]
        {
            let got = quote_with_roles(&reg, id, params.clone(), roles);
            assert!((got - usd).abs() < 1e-9, "{id} {params} with {roles:?}: {got} (want {usd})");
        }
        if tiers.is_empty() {
            continue;
        }
        for (params, roles, usd) in [
            (j!({ "resolution": "4K" }), &["init"][..], 0.20),
            (j!({ "resolution": "4K" }), guided, 0.60),
            (j!({ "quality": "medium", "resolution": "4K" }), guided, 0.20),
            (j!({ "quality": "low", "size": "4096x2048" }), guided, 0.06),
        ] {
            let got = quote_with_roles(&reg, id, params.clone(), roles);
            assert!((got - usd).abs() < 1e-9, "{id} {params} with {roles:?}: {got} (want {usd})");
        }
    }
}

/// Transparent output (`POST /v2/image/generate/ideogram-4-transparent` and
/// `…-3-transparent`): "delivered as PNGs with alpha", `rendering_speed` turbo |
/// default | quality as litegen's `quality`. 4.0 has tiers ("1k", "2k", "4k";
/// its "8k" is past litegen's scale) and 17 ratios; 3.0 has 15 ("Omitting the
/// field … uses `1x1`"), a negative prompt and `upscale_factor`.
///
/// Price: 4.0 $0.03 / $0.06 / $0.10, at 4K $0.19 / $0.22 / $0.26; 3.0 $0.04 /
/// $0.07 / $0.10, and $0.12 or $0.16 more upscaled 2x or 4x.
/// @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (2026-12-23)
/// @see <https://ideogram.ai/api/usage-pricing/catalog> (2026-12-23)
#[test]
fn ideogram_transparent_rows_are_carried_with_their_documented_contract() {
    use serde_json::json as j;
    let reg = registry();
    let (v4, v3) = ("ideogram/ideogram-4-transparent", "ideogram/ideogram-3-transparent");
    for (id, ratios) in [(v4, 17), (v3, 15)] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(m.capabilities.text_to_image && m.ref_inputs.is_none(), "{id}: from text only");
        assert_eq!(enum_values(&reg, id, "quality"), ["turbo", "default", "quality"], "{id}");
        assert_eq!(enum_values(&reg, id, "background"), ["transparent"], "{id}: always");
        assert_eq!(aspect_ratios(&reg, id).len(), ratios, "{id}");
    }
    assert_eq!(enum_values(&reg, v4, "resolution"), ["1K", "2K", "4K"]);
    assert!(!reg.get(v4).unwrap().params.contains_key("negative_prompt"));
    let three = reg.get(v3).unwrap();
    assert!(three.params.contains_key("negative_prompt") && !three.params.contains_key("resolution"));
    assert!(matches!(three.params.get("aspect_ratio"), Some(ParamSpec::AspectRatio(a)) if a.default.as_deref() == Some("1:1")));
    for (id, params, usd) in [
        (v4, j!({}), 0.06),
        (v4, j!({ "resolution": "2K", "quality": "quality" }), 0.10),
        (v4, j!({ "resolution": "4K" }), 0.22),
        (v4, j!({ "resolution": "4K", "quality": "turbo" }), 0.19),
        (v4, j!({ "resolution": "4K", "quality": "quality" }), 0.26),
        (v3, j!({}), 0.07),
        (v3, j!({ "quality": "turbo", "extra": { "upscale_factor": "x1" } }), 0.04),
        (v3, j!({ "quality": "turbo", "extra": { "upscale_factor": "x2" } }), 0.16),
        (v3, j!({ "quality": "quality", "extra": { "upscale_factor": "x4" } }), 0.26),
    ] {
        let got = quote_with_roles(&reg, id, params.clone(), &[]);
        assert!((got - usd).abs() < 1e-9, "{id} {params}: {got} (want {usd})");
    }
}

/// Ideogram Vector 1 (`POST /v2/svg/generate/ideogram-vector-1`, "SVG artwork
/// from a prompt and up to 5 image references"; `…/svg/vectorize/…`, "Converts
/// an image to SVG"), Remove Background (`…/image/remove-background/
/// ideogram-1`) and 3.0's Replace Background (a prompt, no mask).
///
/// Price: SVG $0.13 / $0.16 / $0.20, High $0.32 from image references;
/// "Convert an image to SVG" $0.10; "Remove the background from an image."
/// $0.01; "All Ideogram 3.0 endpoints use the selected model rate.", $0.03 /
/// $0.06 / $0.09.
/// @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (2026-12-23)
/// @see <https://ideogram.ai/api/usage-pricing/catalog> (2026-12-23)
#[test]
fn ideogram_vector_and_background_rows_are_carried_with_their_documented_contract() {
    use litegen::capabilities::ModelTask;
    use serde_json::json as j;
    let reg = registry();
    let row = |id: &str| reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
    let vector = row("ideogram/ideogram-vector-1");
    assert!(vector.capabilities.text_to_image && vector.capabilities.image_to_image);
    assert_eq!(vector.prompt.max_length, Some(9500));
    assert_eq!(aspect_ratios(&reg, "ideogram/ideogram-vector-1").len(), 17);
    assert_eq!(vector.ref_inputs.as_ref().map(|r| r.max_total), Some(5));
    let trace = row("ideogram/ideogram-vector-1-vectorize");
    assert_eq!((trace.prompt.max_length, trace.ref_inputs.as_ref().map(|r| r.max_total)), (Some(0), Some(1)));
    assert_eq!(trace.extra_allowlist, ["mode", "shape_density", "color_variety", "use_gradient"]);
    let swap = row("ideogram/ideogram-3-replace-background");
    assert_eq!((swap.task, swap.prompt.max_length), (ModelTask::BackgroundSwap, Some(4000)));
    assert_eq!(enum_values(&reg, "ideogram/ideogram-3-replace-background", "quality"), ["turbo", "default", "quality"]);
    for id in ["ideogram/ideogram-vector-1", "ideogram/ideogram-vector-1-vectorize"] {
        assert!(row(id).tags.iter().any(|t| t == "vector"), "{id}");
    }
    for (id, params, roles, usd) in [
        ("ideogram/ideogram-vector-1", j!({}), &[][..], 0.16),
        ("ideogram/ideogram-vector-1", j!({ "quality": "low" }), &["init"][..], 0.13),
        ("ideogram/ideogram-vector-1", j!({ "quality": "high" }), &[][..], 0.20),
        ("ideogram/ideogram-vector-1", j!({ "quality": "high" }), &["init", "reference"][..], 0.32),
        ("ideogram/ideogram-vector-1-vectorize", j!({}), &["init"][..], 0.10),
        ("ideogram/ideogram-3-replace-background", j!({}), &["init"][..], 0.06),
        ("ideogram/ideogram-3-replace-background", j!({ "quality": "turbo" }), &["init"][..], 0.03),
        ("ideogram/ideogram-3-replace-background", j!({ "quality": "quality" }), &["init"][..], 0.09),
    ] {
        let got = quote_with_roles(&reg, id, params.clone(), roles);
        assert!((got - usd).abs() < 1e-9, "{id} {params} with {roles:?}: {got} (want {usd})");
    }
}

/// Seedream 5.5 through Ideogram (`POST /v2/image/generate/seedream-5-5`):
/// `prompt` "up to 3000 characters", `images` "max 10", tiers 1K | 1.5K | 2K
/// ("Defaults to 2K."), or an exact size of "0.92 MP and 4.62 MP" within 16:1.
/// The catalog's `seedream_5_5_generation` entries: $0.02 up to 2.61 MP, $0.035
/// above, and $0.008 for each input image ($0.115 for ten, above).
/// @see <https://developer.ideogram.ai/v2/api-reference/images/generate/seedream-5-5.md> (2026-12-23)
/// @see <https://ideogram.ai/api/usage-pricing/catalog> (2026-12-23)
#[test]
fn ideogram_seedream_5_5_is_carried_with_its_documented_contract() {
    use litegen::capabilities::schema::SizeSpec;
    use serde_json::json as j;
    let reg = registry();
    let id = "ideogram/seedream-5-5";
    let m = reg.get(id).expect("ideogram/seedream-5-5 missing");
    assert_eq!((m.prompt.max_length, m.ref_inputs.as_ref().map(|r| r.max_total)), (Some(3000), Some(10)));
    assert_eq!(enum_values(&reg, id, "resolution"), ["1K", "1.5K", "2K"]);
    assert_eq!(enum_values(&reg, id, "background"), ["transparent", "opaque"]);
    assert!(!m.params.contains_key("seed"), "its body has no seed");
    match m.params.get("size") {
        Some(ParamSpec::Size(SizeSpec::Freeform(s))) => {
            assert_eq!((s.min_width, s.max_width, s.min_pixels, s.max_pixels, s.max_aspect), (256, 16383, Some(921_600), Some(4_620_000), Some(16.0)))
        }
        other => panic!("{id} size: {other:?}"),
    }
    for (params, images, usd) in [
        (j!({}), 0, 0.035),
        (j!({ "resolution": "1K" }), 0, 0.02),
        (j!({ "resolution": "1.5K" }), 3, 0.044),
        (j!({}), 10, 0.115),
        (j!({ "size": "1440x1440" }), 0, 0.02),
        (j!({ "size": "2560x1440" }), 1, 0.043),
    ] {
        let got = quote_with_roles(&reg, id, params.clone(), &vec!["reference"; images]);
        assert!((got - usd).abs() < 1e-9, "{id} {params} with {images} images: {got} (want {usd})");
    }
}

// ─── replicate: FLUX 3 Image, 2026-11-03 ─────────────────────────────────────

/// FLUX 3 Image on Replicate (`black-forest-labs/flux-3-image`, an official
/// model served versionless): `images` ("Up to 10 reference images"),
/// `resolution` 768sq … 4k (default 1k), 15 aspect ratios or auto,
/// `output_format` webp / jpg / png, `grounding`, `safety_tolerance` 0–4,
/// `output_quality`; no width/height, no seed. Replicate doubled every tier by
/// 2026-11-16: "$0.048 per output image [image_output_count] when target
/// resolution equals 1k", $0.041 at 768sq, $0.07 at 1.5k, $0.10 at 2k, $0.607
/// at 4k (BFL's own rates for FLUX 3 Image).
/// @see <https://replicate.com/black-forest-labs/flux-3-image/api/schema> (2026-11-16)
#[test]
fn replicate_flux_3_image_is_carried_with_its_documented_contract() {
    let reg = registry();
    let id = "replicate/flux-3-image";
    let m = reg.get(id).expect("replicate/flux-3-image missing");
    assert_eq!(m.docs_url.as_deref(), Some("https://replicate.com/black-forest-labs/flux-3-image/api/schema"));
    assert!(m.capabilities.text_to_image && m.capabilities.image_to_image);
    assert!((m.pricing.base_cost_usd - 0.048).abs() < 1e-9, "1k");
    for (tier, usd) in [("0.75K", 0.041), ("1.5K", 0.07), ("2K", 0.10), ("4K", 0.607)] {
        let rule = m.pricing.variable_pricing.iter().find(|r| r.when.get("resolution") == Some(&serde_json::json!(tier)));
        assert!(rule.and_then(|r| r.usd).is_some_and(|p| (p - usd).abs() < 1e-9), "{tier} is ${usd}");
    }
    assert_eq!(enum_values(&reg, id, "resolution"), ["0.75K", "1K", "1.5K", "2K", "4K"]);
    assert_eq!(aspect_ratios(&reg, id), ["21:9", "2:1", "16:9", "3:2", "7:5", "4:3", "5:4", "1:1", "4:5", "3:4", "5:7", "2:3", "9:16", "1:2", "9:21"]);
    assert_eq!(enum_values(&reg, id, "output_format"), ["png", "webp", "jpeg"]);
    for k in ["seed", "size", "steps", "guidance_scale"] {
        assert!(!m.params.contains_key(k), "{id} declares no {k}");
    }
    let refs = m.ref_inputs.as_ref().expect("refs");
    assert_eq!((refs.max_total, refs.roles.get("init").map(|r| r.max_count)), (10, Some(10)));
    for k in ["grounding", "safety_tolerance", "output_quality"] {
        assert!(m.extra_allowlist.iter().any(|a| a == k), "{k} passes through");
    }
}

// ─── vidu: Q4 Preview, 2026-11-03 ────────────────────────────────────────────

/// Vidu Q4 Preview ("Next-gen flagship for expressive audio & video") on all
/// four endpoints: image-to-video (`images` "Only 1 image is accepted"),
/// reference-to-video ("supports uploading 1 to 15 images"), and since
/// 2026-12 text-to-video and start-end-to-video. Duration "3 - 16" (default
/// 5); resolution `540p` / `720p` / `1080p` / `2K` / `4K` (default 720p);
/// aspect ratio on text and references `1:1` / `9:16` / `16:9` / `3:4` /
/// `4:3`; `audio` (default true) on all four; prompts up to 20000 characters.
/// Price: 9 / 16 / 16 / 32 / 64 credits a second by resolution since
/// 2026-12-08, at Vidu's "1 | 0.005" USD a credit.
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q4-preview/image-to-video.md> (2026-12-23)
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q4-preview/reference-to-video.md> (2026-12-23)
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q4-preview/text-to-video.md> (2026-12-23)
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q4-preview/start-end-to-video.md> (2026-12-23)
/// @see <https://platform.vidu.com/docs/pricing.md> (2026-12-23)
#[test]
fn vidu_q4_preview_is_carried_with_its_documented_contract() {
    let reg = registry();
    let id = "vidu/viduq4-preview";
    let m = reg.get(id).expect("vidu/viduq4-preview missing");
    assert!(m.capabilities.image_to_video && m.capabilities.text_to_video, "text, an image, two frames or references");
    assert_eq!(m.docs_url.as_deref(), Some("https://platform.vidu.com/docs/api-reference/video-models/vidu-q4-preview/image-to-video"));
    assert_eq!(m.prompt.max_length, Some(20000));
    match m.params.get("duration_seconds") {
        Some(ParamSpec::Int(d)) => assert_eq!((d.min, d.max, d.default), (Some(3), Some(16), Some(5))),
        other => panic!("{id} duration: {other:?}"),
    }
    assert_eq!(enum_values(&reg, id, "resolution"), ["540p", "720p", "1080p", "2K", "4K"]);
    let mut ratios = aspect_ratios(&reg, id);
    ratios.sort();
    assert_eq!(ratios, ["16:9", "1:1", "3:4", "4:3", "9:16"]);
    let refs = m.ref_inputs.as_ref().expect("refs");
    assert_eq!(refs.roles.get("first_frame").map(|r| r.max_count), Some(1));
    assert_eq!(refs.roles.get("reference").map(|r| r.max_count), Some(15));
    assert_eq!(refs.roles.get("last_frame").map(|r| (r.max_count, r.needs_first_frame)), Some((1, true)), "start-end-to-video");
    assert!(m.params.contains_key("audio"), "audio on every endpoint");
    assert!((m.pricing.base_cost_usd - 0.40).abs() < 1e-9, "720p, 5 s: 16 x 5 credits");
}

/// The Vidu models carried since 2026-11-03 (skipped 2026-09-11 as
/// "optional"), each on the endpoints its own operation documents and the
/// modes Vidu prices, at $0.005 a credit:
/// - viduq3: reference2video ("The viduq3 series models support uploading 1
///   to 7 images"), 3–16 s, 540p / 720p / 1080p, audio; 7 / 12 / 15 credits/s.
/// - viduq3-mix: reference2video (1 to 7 images), "available options: 3-15",
///   720p / 1080p, no audio switch; 24 / 29 credits/s.
/// - viduq3-pro-fast: img2video, 1–16 s, 720p / 1080p (start-end2video has
///   no price), audio; 12 / 15 credits/s.
/// - viduq2: text2video, 1–10 s, 540p / 720p / 1080p, audio; 10 / 15 / 20
///   credits the first second + 2 / 5 / 10 a second after.
/// - viduq2-turbo: img2video + start-end, 2–8 s (img2video's resolutions are
///   given "viduq2-turbo (2-8s)"), 540p / 720p / 1080p, audio on img2video.
/// - viduq1-classic: img2video + start-end, 5 s, 1080p; 80 credits.
///
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q3/reference-to-video.md> (2026-11-03)
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q3/image-to-video.md> (2026-11-03)
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q2/text-to-video.md> (2026-11-03)
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q2/image-to-video.md> (2026-11-03)
/// @see <https://platform.vidu.com/docs/api-reference/video-models/vidu-q1/image-to-video.md> (2026-11-03)
/// @see <https://platform.vidu.com/docs/pricing.md> (2026-11-03)
#[test]
fn vidu_models_skipped_as_optional_are_carried_with_their_documented_contracts() {
    let reg = registry();
    for (id, t2v, roles, (dmin, dmax), res, prompt, audio, price) in [
        ("vidu/viduq3", false, &["reference"][..], (3, 16), &["540p", "720p", "1080p"][..], 5000, true, 0.30),
        ("vidu/viduq3-mix", false, &["reference"][..], (3, 15), &["720p", "1080p"][..], 5000, false, 0.60),
        ("vidu/viduq3-pro-fast", false, &["first_frame"][..], (1, 16), &["720p", "1080p"][..], 20000, true, 0.30),
        ("vidu/viduq2", true, &[][..], (1, 10), &["540p", "720p", "1080p"][..], 5000, true, 0.175),
        ("vidu/viduq2-turbo", false, &["first_frame", "last_frame"][..], (2, 8), &["540p", "720p", "1080p"][..], 2000, true, 0.24),
        ("vidu/viduq1-classic", false, &["first_frame", "last_frame"][..], (5, 5), &["1080p"][..], 2000, true, 0.40),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(m.docs_url.as_deref().is_some_and(|u| u.starts_with("https://platform.vidu.com/docs/api-reference/video-models/")), "{id}");
        assert_eq!((m.capabilities.text_to_video, m.capabilities.image_to_video), (t2v, !t2v), "{id} modes");
        let mut got: Vec<&str> = m.ref_inputs.as_ref().map(|r| r.roles.keys().map(String::as_str).collect()).unwrap_or_default();
        got.sort();
        let mut want = roles.to_vec();
        want.sort();
        assert_eq!(got, want, "{id} roles");
        match m.params.get("duration_seconds") {
            Some(ParamSpec::Int(d)) => assert_eq!((d.min, d.max, d.default), (Some(dmin), Some(dmax), Some(5)), "{id} duration"),
            other => panic!("{id} duration: {other:?}"),
        }
        assert_eq!(enum_values(&reg, id, "resolution"), res, "{id}");
        assert_eq!(m.prompt.max_length, Some(prompt), "{id} prompt");
        assert_eq!(m.params.contains_key("audio"), audio, "{id} audio");
        assert!((m.pricing.base_cost_usd - price).abs() < 1e-9, "{id}: ${price}");
    }
}

// ─── bfl: FLUX.2 [flex], 2026-11-03 ──────────────────────────────────────────

/// FLUX.2 [flex] (`POST /v1/flux-2-flex`, `Flux2FlexInputs`): "Quality with
/// control", "Adjustable steps & guidance" — `steps` (1–50, default 50) and
/// `guidance` (1.5–10, default 5) — "Up to 8 (API)" references
/// (`input_image` … `input_image_8`), `prompt_upsampling`. Priced per
/// megapixel: the pricing page's firstMpPrice 5 and mpPrice 5 credits ($0.05
/// the first and each further megapixel).
/// @see <https://api.bfl.ai/openapi.json> (/v1/flux-2-flex, 2026-11-03)
/// @see <https://docs.bfl.ml/flux_2/flux2_overview.md> (2026-11-03)
/// @see <https://docs.bfl.ml/quick_start/pricing> (2026-11-03)
#[test]
fn bfl_flux_2_flex_is_carried_with_its_documented_contract() {
    let reg = registry();
    let m = reg.get("bfl/flux-2-flex").expect("bfl/flux-2-flex missing");
    assert_eq!(m.docs_url.as_deref(), Some("https://docs.bfl.ml/api-reference/models/generate-or-edit-an-image-with-flux2-%5Bflex%5D"));
    assert!(m.capabilities.text_to_image && m.capabilities.image_to_image);
    assert!((m.pricing.base_cost_usd - 0.05).abs() < 1e-9, "$0.05 for the first megapixel");
    match (m.params.get("steps"), m.params.get("guidance_scale")) {
        (Some(ParamSpec::Int(s)), Some(ParamSpec::Float(g))) => {
            assert_eq!((s.min, s.max, s.default), (Some(1), Some(50), Some(50)), "steps");
            assert_eq!((g.min, g.max, g.default), (Some(1.5), Some(10.0), Some(5.0)), "guidance");
        }
        other => panic!("steps / guidance_scale: {other:?}"),
    }
    let refs = m.ref_inputs.as_ref().expect("flex takes references");
    assert_eq!((refs.max_total, refs.roles.get("init").map(|r| r.max_count)), (8, Some(8)));
    assert!(m.extra_allowlist.iter().any(|k| k == "prompt_upsampling"), "prompt_upsampling passes through");
    assert_eq!(enum_values(&reg, "bfl/flux-2-flex", "output_format"), ["png", "webp", "jpeg"]);
}

// ─── bfl: FLUX 3 Image and FLUX 3 Image Klein, 2026-11-03 ───────────────────

/// FLUX 3 Image (`POST /v1/flux-3-image`, 2026-10-01) and FLUX 3 Image Klein
/// (`POST /v1/flux-3-image-klein`, 2026-10-15) generate and edit at one
/// endpoint each: "Same request as FLUX 3 Image: `prompt`, `images`,
/// `aspect_ratio`, `resolution` …". References are one `images` list, "one to
/// 10 total"; 15 aspect ratios (or `auto`, the default); `resolution` is the
/// price tier ("Per image, by `resolution`"; 1k when omitted). Both refuse a
/// field they lack (`additionalProperties: false`): FLUX 3 Image has no seed,
/// steps or output_format, and takes `grounding`; Klein adds "`seed`, `steps`,
/// and `output_format`" (jpeg | png) and its width/height "start at 64 pixels"
/// (up to 6256, 16,822,272 px). A custom size is "billed at the smallest
/// `resolution` with at least as many pixels. Anything above `2k` (about 4MP)
/// is billed as `4k`" (price ranges). Prices: the page's rates in credits,
/// "1 credit = $0.01 USD".
/// @see <https://docs.bfl.ml/api-reference/utility/generate-an-image-with-flux-3> (2026-11-03)
/// @see <https://docs.bfl.ml/api-reference/utility/generate-an-image-with-flux-3-klein> (2026-11-03)
/// @see <https://docs.bfl.ml/flux_3/flux3_image_klein.md> (2026-11-03)
/// @see <https://docs.bfl.ml/release-notes> (October 1, 15 and 22, 2026)
/// @see <https://docs.bfl.ml/quick_start/pricing> (2026-11-03)
#[test]
fn bfl_flux_3_image_and_klein_are_carried_with_their_documented_contract() {
    use litegen::capabilities::schema::SizeSpec;
    let reg = registry();
    let ratios = ["21:9", "2:1", "16:9", "3:2", "7:5", "4:3", "5:4", "1:1", "4:5", "3:4", "5:7", "2:3", "9:16", "1:2", "9:21"];
    // (id, its endpoint's API page, the 1k price, the other tiers' prices)
    for (id, page, base, tiers) in [
        ("bfl/flux-3-image", "generate-an-image-with-flux-3", 0.048, [("0.75K", 0.041), ("1.5K", 0.07), ("2K", 0.10), ("4K", 0.607)]),
        ("bfl/flux-3-image-klein", "generate-an-image-with-flux-3-klein", 0.009, [("0.75K", 0.008), ("1.5K", 0.011), ("2K", 0.014), ("4K", 0.036)]),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.docs_url.as_deref(), Some(format!("https://docs.bfl.ml/api-reference/utility/{page}").as_str()), "{id}");
        assert!(m.capabilities.text_to_image && m.capabilities.image_to_image, "{id}: generate or edit");
        assert!((m.pricing.base_cost_usd - base).abs() < 1e-9, "{id}: the 1k default is ${base}");
        for (tier, usd) in tiers {
            let rule = m.pricing.variable_pricing.iter().find(|r| r.when.get("resolution") == Some(&serde_json::json!(tier)));
            assert!(rule.and_then(|r| r.usd).is_some_and(|p| (p - usd).abs() < 1e-9), "{id}: {tier} is ${usd}");
        }
        let refs = m.ref_inputs.as_ref().unwrap_or_else(|| panic!("{id} declares no ref_inputs"));
        assert_eq!((refs.max_total, refs.roles.get("init").map(|r| r.max_count)), (10, Some(10)), "{id}: one to 10 images");
        assert_eq!(aspect_ratios(&reg, id), ratios, "{id}");
        assert!(m.extra_allowlist.iter().any(|a| a == "safety_tolerance"), "{id}: safety_tolerance passes through");
        assert!(!m.params.contains_key("guidance_scale"), "{id}: no guidance");
    }
    let image = reg.get("bfl/flux-3-image").unwrap();
    for k in ["seed", "steps", "output_format"] {
        assert!(!image.params.contains_key(k), "FLUX 3 Image declares no {k}");
    }
    // "Exact output width in pixels, [256, 6256]"; "width x height at most
    // 16822272 pixels"; "at aspect ratios up to 8:1" (the 4 MP limit with
    // references is the adapter's to refuse).
    match image.params.get("size") {
        Some(ParamSpec::Size(SizeSpec::Freeform(s))) => {
            assert_eq!((s.min_width, s.max_width, s.min_height, s.max_height), (256, 6256, 256, 6256), "width/height");
            assert_eq!((s.max_pixels, s.max_aspect, s.multiple_of), (Some(16_822_272), Some(8.0), None), "16.8 MP, up to 8:1");
        }
        other => panic!("FLUX 3 Image size: {other:?}"),
    }
    assert!(image.extra_allowlist.iter().any(|a| a == "grounding"), "grounding passes through");
    let klein = reg.get("bfl/flux-3-image-klein").unwrap();
    assert!(!klein.extra_allowlist.iter().any(|a| a == "grounding"), "Klein has no grounding");
    match (klein.params.get("seed"), klein.params.get("steps"), klein.params.get("size")) {
        (Some(ParamSpec::Seed(seed)), Some(ParamSpec::Int(steps)), Some(ParamSpec::Size(SizeSpec::Freeform(s)))) => {
            assert_eq!((seed.min, seed.max), (0, 4_294_967_295), "seed");
            assert_eq!((steps.min, steps.max, steps.default), (Some(1), Some(16), Some(16)), "steps 1-16, default 16");
            assert_eq!((s.min_width, s.max_width, s.min_height, s.max_height), (64, 6256, 64, 6256), "width/height");
            assert_eq!((s.max_pixels, s.max_aspect, s.multiple_of), (Some(16_822_272), Some(8.0), None), "16.8 MP, up to 8:1");
        }
        other => panic!("Klein seed / steps / size: {other:?}"),
    }
    assert_eq!(enum_values(&reg, "bfl/flux-3-image-klein", "output_format"), ["png", "jpeg"], "jpeg | png, no webp");
    // Bounding boxes: "Write a description using `<id>` to name each element,
    // then append a JSON array of rows" — litegen's `layout`, object and
    // text boxes, on both rows (text-to-image, as litegen's layout is).
    for id in ["bfl/flux-3-image", "bfl/flux-3-image-klein"] {
        match reg.get(id).unwrap().params.get("layout") {
            Some(ParamSpec::Layout(l)) => {
                assert_eq!(l.kinds, [litegen::capabilities::LayoutKind::Object, litegen::capabilities::LayoutKind::Text], "{id}");
                assert!(!l.single_word_text, "{id}: a text box may hold a line");
            }
            other => panic!("{id} layout: {other:?}"),
        }
    }
}

// ─── replicate: 2026-09-11 drift decisions applied ──────────────────────────

/// `black-forest-labs/flux-1.1-pro` input: `aspect_ratio` enum `custom | 1:1 |
/// 16:9 | 3:2 | 2:3 | 4:5 | 5:4 | 9:16 | 3:4 | 4:3` (no 21:9 / 9:21; `custom`
/// only unlocks width/height, which the adapter never sends), no guidance or
/// steps input, and its only image input is `image_prompt` (Redux), which the
/// adapter does not send — so text-to-image only.
/// @see <https://replicate.com/black-forest-labs/flux-1.1-pro/api/schema> (2026-09-11)
#[test]
fn replicate_flux_1_1_pro_matches_the_model_input_schema() {
    const FLUX_1_1_PRO_RATIOS: [&str; 9] = ["1:1", "16:9", "3:2", "2:3", "4:5", "5:4", "9:16", "3:4", "4:3"];
    let id = "replicate/flux-1.1-pro";
    let reg = registry();
    let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing from the catalog"));
    assert!(schema.capabilities.text_to_image, "{id}: text-to-image");
    assert!(!schema.capabilities.image_to_image && schema.ref_inputs.is_none(), "{id}: the adapter's `image` input is not in this model's schema");
    let allowed = aspect_ratios(&reg, id);
    assert!(!allowed.is_empty(), "{id} declares no aspect ratios");
    for ar in &allowed {
        assert!(FLUX_1_1_PRO_RATIOS.contains(&ar.as_str()), "{id} allows {ar:?}, not in flux-1.1-pro's aspect_ratio enum");
    }
    for param in ["guidance_scale", "steps", "negative_prompt"] {
        assert!(!schema.params.contains_key(param), "{id} declares `{param}`, which black-forest-labs/flux-1.1-pro does not take");
    }
}

// ─── fal: 2026-09-11 drift decisions applied ────────────────────────────────

/// `fal-ai/flux-2` (FLUX.2 [dev]) input: `guidance_scale` 0-20 (default
/// 2.5), `num_inference_steps` 4-50 (default 28), and `image_size` width and
/// height 512-2048. Since 2026-11-04 images go to its /edit twin,
/// `fal-ai/flux-2/edit` (`image_urls`, "A maximum of 4 images").
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-2> (2026-09-11)
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-2/edit> (2026-11-04)
#[test]
fn fal_flux_2_matches_the_endpoint_input_schema() {
    let id = "fal/flux-2";
    let reg = registry();
    let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing from the catalog"));
    assert!(schema.capabilities.text_to_image && schema.capabilities.image_to_image, "{id}: text at fal-ai/flux-2, images at fal-ai/flux-2/edit");
    assert_eq!(schema.ref_inputs.as_ref().map(|r| r.max_total), Some(4), "{id}: \"A maximum of 4 images\"");
    match schema.params.get("guidance_scale") {
        Some(ParamSpec::Float(f)) => assert_eq!((f.min, f.max, f.default), (Some(0.0), Some(20.0), Some(2.5)), "{id}: guidance_scale 0-20, default 2.5"),
        other => panic!("{id} guidance_scale is {other:?}, expected Float"),
    }
    match schema.params.get("steps") {
        Some(ParamSpec::Int(i)) => assert_eq!((i.min, i.max, i.default), (Some(4), Some(50), Some(28)), "{id}: num_inference_steps 4-50, default 28"),
        other => panic!("{id} steps is {other:?}, expected Int"),
    }
    match schema.params.get("size") {
        Some(ParamSpec::Size(litegen::capabilities::schema::SizeSpec::Freeform(f))) => {
            assert_eq!((f.min_width, f.max_width, f.min_height, f.max_height), (512, 2048, 512, 2048), "{id}: width and height between 512 and 2048");
        }
        other => panic!("{id} size is {other:?}, expected a freeform WxH size"),
    }
}

// ─── kling: 2026-09-11 drift decisions applied ──────────────────────────────

/// Kling Image 3.0 on POST /v1/images/generations (`model_name` kling-v3):
/// text + image input, eight aspect ratios including 21:9, 1K/2K via
/// `resolution`, prompt at most 2500 characters. Character / face feature
/// reference (`image_reference`) is "Not Supported" on Image 3.0, and
/// `image_fidelity` / `human_fidelity` are kling-v1/v1-5 only.
/// That endpoint is on the Image 2.1 page; Image 3.0's own page documents only
/// the current design since 2026-12-01 (POST /image-generation/kling-3.0).
/// @see https://kling.ai/document-api/api/image/2-1/image-generation.md (2026-12-23)
/// @see https://kling.ai/document-api/guides/capability-map/image.md (2026-12-23)
#[test]
fn kling_image_3_0_matches_the_image_3_0_contract() {
    let reg = registry();
    let schema = reg.get("kling/kling-v3").expect("kling/kling-v3 missing");
    assert!(schema.capabilities.text_to_image && schema.capabilities.image_to_image);
    assert_eq!(schema.prompt.max_length, Some(2500), "Image 3.0 prompt limit");
    let mut got = aspect_ratios(&reg, "kling/kling-v3");
    got.sort();
    let mut want: Vec<String> = ["16:9", "9:16", "1:1", "4:3", "3:4", "3:2", "2:3", "21:9"].iter().map(|s| s.to_string()).collect();
    want.sort();
    assert_eq!(got, want, "Image 3.0 aspect ratios");
    let refs = schema.ref_inputs.as_ref().expect("Image 3.0 takes a reference image");
    assert_eq!(refs.max_total, 1, "`image` is a single image");
    assert_eq!(enum_values(&reg, "kling/kling-v3", "resolution"), ["1K", "2K"], "resolution selects 1k/2k");
    for key in ["image_reference", "image_fidelity", "human_fidelity"] {
        assert!(!schema.extra_allowlist.iter().any(|k| k == key), "kling/kling-v3 allowlists {key}, which Image 3.0 does not support");
    }
}

/// Kling's current Image design (`POST /image-generation/<model>`, 2026-12-23):
/// Image 4.0 ("`2k`, `4k`, `8k`", default 2k, ratio default `auto`; 8k is not
/// offered: past litegen's 4K scale and maybe its 64 MiB result cap), and Image
/// 3.0 Omni ("`1k`, `2k`, `4k`") and O1 ("`1k`, `2k`"), ratio default 16:9. All
/// take the eight ratios and "a maximum of 10 images and elements combined",
/// and none has a negative prompt field. Prompts: 21,000 characters in any
/// language on 4.0, 2,500 on the others. "$0.063 / image", "$0.028 / image".
/// @see <https://kling.ai/document-api/api/image/4-0/image-generation.md> (2026-12-23)
/// @see <https://kling.ai/document-api/api/image/3-0-omni/image-omni.md> (2026-12-23)
/// @see <https://kling.ai/document-api/api/image/o1/image-generation.md> (2026-12-23)
/// @see <https://kling.ai/document-api/pricing/base/image.md> (2026-12-23)
#[test]
fn kling_current_image_rows_are_carried_with_their_documented_contract() {
    let reg = registry();
    for (id, tiers, tier_default, ratio_default, prompt, price) in [
        ("kling/kling-v4", &["2K", "4K"][..], "2K", None, 21000, 0.063),
        ("kling/kling-v3-omni", &["1K", "2K", "4K"], "1K", Some("16:9"), 2500, 0.028),
        ("kling/kling-image-o1", &["1K", "2K"], "1K", Some("16:9"), 2500, 0.028),
    ] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(schema.capabilities.text_to_image && schema.capabilities.image_to_image, "{id}");
        assert_eq!(aspect_ratios(&reg, id), ["16:9", "9:16", "1:1", "4:3", "3:4", "3:2", "2:3", "21:9"], "{id}");
        assert_eq!(schema.string_default("aspect_ratio"), ratio_default, "{id}: the vendor's default ratio");
        assert_eq!(enum_values(&reg, id, "resolution"), tiers, "{id}");
        assert_eq!(schema.string_default("resolution"), Some(tier_default), "{id}");
        let refs = schema.ref_inputs.as_ref().unwrap_or_else(|| panic!("{id} takes reference images"));
        assert_eq!((refs.max_total, refs.roles.get("init").map(|r| r.max_count)), (10, Some(10)), "{id}");
        assert_eq!(schema.prompt.max_length, Some(prompt), "{id}");
        assert!(!schema.params.contains_key("negative_prompt") && schema.extra_allowlist.is_empty(), "{id}");
        assert!((schema.pricing.base_cost_usd - price).abs() < 1e-9, "{id}");
    }
}

/// Kling video models on the current design:
/// - Kling 3.0 Turbo: "`settings.duration` | int | … `3` … `15`",
///   "`settings.resolution` … `720p`, `1080p`", "`settings.aspect_ratio` …
///   `16:9`, `9:16`, `1:1`"; image-to-video "`contents[].type` … `prompt`,
///   `first_frame`" (no last frame); its prompt item "cannot exceed 2500
///   characters"; no `settings.audio` (priced only "With Native Audio").
/// - Kling 4.0: duration `3` … `30` (default 10), resolution `720p`, `1080p`
///   and, since 2026-11-19, `4k` (default 1080p), aspect ratio `21:9`, `16:9`,
///   `9:16`, `1:1`, `4:3`, `3:4`, frames first / middle / last (the middle frame
///   is not carried), up to 10 reference images on `/omni-video`, a prompt of
///   "up to 11,000 characters" for non-English input; no `settings.audio`.
/// - Kling 4.0 Flash (new 2026-11-04): 4.0 at `720p` only, `3` … `20` s, from a
///   first frame only.
/// - Kling 4.5 Preview (new 2026-12-15): `480p`, `1080p`, `3` … `45` s (default
///   30), first and last frame or, since 2026-12-25, "up to 9 reference images",
///   "up to 22,000 characters" for non-English input, $0.246 a second at 1080p.
///
/// @see <https://kling.ai/document-api/api/video/3-0-turbo/text-to-video.md> (2026-12-23)
/// @see <https://kling.ai/document-api/api/video/4-0/text-to-video.md> (2026-12-23)
/// @see <https://kling.ai/document-api/api/video/4-0-flash/text-to-video.md> (2026-12-23)
/// @see <https://kling.ai/document-api/api/video/4-5-preview/text-to-video.md> (2026-12-23)
/// @see <https://kling.ai/document-api/api/video/4-5-preview/image-to-video.md> (2026-12-27)
/// @see <https://kling.ai/document-api/pricing/base/video.md> (2026-12-23)
#[test]
fn kling_3_0_turbo_and_4_x_are_carried_with_their_documented_contract() {
    let reg = registry();
    let wide = &["16:9", "1:1", "21:9", "3:4", "4:3", "9:16"][..];
    for (id, (min, max, default), res, res_default, ratios, roles, prompt, price) in [
        ("kling/video-kling-v3-turbo", (3, 15, 5), &["1080p", "720p"][..], "720p", &["16:9", "1:1", "9:16"][..], &["first_frame"][..], 2500, 0.56),
        ("kling/video-kling-v4", (3, 30, 10), &["1080p", "4k", "720p"][..], "1080p", wide, &["first_frame", "last_frame", "reference"][..], 11000, 2.35),
        ("kling/video-kling-v4-flash", (3, 20, 10), &["720p"][..], "720p", wide, &["first_frame", "reference"][..], 11000, 0.94),
        ("kling/video-kling-v4-5-preview", (3, 45, 30), &["1080p", "480p"][..], "1080p", wide, &["first_frame", "last_frame", "reference"][..], 22000, 7.38),
    ] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(schema.capabilities.text_to_video && schema.capabilities.image_to_video, "{id}");
        match schema.params.get("duration_seconds") {
            Some(ParamSpec::Int(d)) => assert_eq!((d.min, d.max, d.default), (Some(min), Some(max), Some(default)), "{id}"),
            other => panic!("{id} duration_seconds is {other:?}"),
        }
        let mut got = enum_values(&reg, id, "resolution");
        got.sort();
        assert_eq!(got, res, "{id}");
        match schema.params.get("resolution") {
            Some(ParamSpec::String(r)) => assert_eq!(r.default.as_deref(), Some(res_default), "{id}: the vendor's default"),
            other => panic!("{id} resolution is {other:?}"),
        }
        let mut got = aspect_ratios(&reg, id);
        got.sort();
        assert_eq!(got, ratios, "{id}");
        let mut got: Vec<&str> = schema.ref_inputs.as_ref().unwrap().roles.keys().map(String::as_str).collect();
        got.sort();
        assert_eq!(got, roles, "{id}");
        assert_eq!(schema.prompt.max_length, Some(prompt), "{id}");
        assert!(!schema.params.contains_key("audio"), "{id}: no settings.audio switch");
        assert!(!schema.params.contains_key("negative_prompt"), "{id}");
        assert!((schema.pricing.base_cost_usd - price).abs() < 1e-9, "{id}: the default request's price");
    }
    // "a maximum of two images in total", or up to nine references.
    let refs = reg.get("kling/video-kling-v4-5-preview").unwrap().ref_inputs.as_ref().unwrap();
    assert_eq!((refs.max_total, refs.roles["reference"].max_count), (9, 9));
}

/// Kling 4.0's "`settings.dynamic_range` | string | No | `sdr` | `sdr`, `hdr`"
/// (2026-11-19) is its row's one allowlisted extra; Flash and 4.5 Preview, "SDR"
/// in the capability map, have none.
/// @see <https://kling.ai/document-api/api/video/4-0/text-to-video.md> (2026-12-23)
/// @see <https://kling.ai/document-api/guides/capability-map/video.md> (2026-12-23)
#[test]
fn kling_4_0_alone_offers_hdr() {
    let reg = registry();
    let v4 = reg.get("kling/video-kling-v4").expect("kling/video-kling-v4 missing");
    assert_eq!(v4.extra_allowlist, ["dynamic_range"]);
    match v4.extra_params.get("dynamic_range") {
        Some(ParamSpec::String(s)) => assert_eq!((s.enum_values.as_slice(), s.default.as_deref()), (&["sdr".to_string(), "hdr".to_string()][..], Some("sdr"))),
        other => panic!("dynamic_range is {other:?}"),
    }
    for id in ["kling/video-kling-v4-flash", "kling/video-kling-v4-5-preview"] {
        assert!(reg.get(id).unwrap_or_else(|| panic!("{id} missing")).extra_allowlist.is_empty(), "{id}");
    }
}

/// Kling 3.0 Omni and O1 on `POST /omni-video/<model>` (carried since
/// 2026-12-23): text, first / first-and-last frames, and reference images ("the
/// total number of reference images and multi-image elements must not exceed
/// 7"). 3.0 Omni: 3-15 s, `720p`, `1080p`, `4k`, `settings.audio` native | off,
/// `multi_shot`, a prompt "should not exceed 3072 characters". O1: 3-10 s,
/// `720p`, `1080p`, no sound of its own, 2500 characters. "When there is no first
/// frame or reference video, the current parameter [aspect_ratio] is
/// required.": a first frame sets the shape, references or not.
/// @see <https://kling.ai/document-api/api/video/3-0-omni/video-omni.md> (2026-12-23)
/// @see <https://kling.ai/document-api/api/video/o1/video-omni.md> (2026-12-23)
/// @see <https://kling.ai/document-api/pricing/base/video.md> (2026-12-23)
#[test]
fn kling_omni_and_o1_video_are_carried_with_their_documented_contract() {
    let reg = registry();
    for (id, max, res, audio, prompt, extras) in [
        ("kling/video-kling-v3-omni", 15, &["720p", "1080p", "4k"][..], true, 3072, &["multi_shot"][..]),
        ("kling/video-kling-o1", 10, &["720p", "1080p"], false, 2500, &[]),
    ] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(schema.capabilities.text_to_video && schema.capabilities.image_to_video, "{id}");
        match schema.params.get("duration_seconds") {
            Some(ParamSpec::Int(d)) => assert_eq!((d.min, d.max, d.default), (Some(3), Some(max), Some(5)), "{id}"),
            other => panic!("{id} duration_seconds is {other:?}"),
        }
        assert_eq!(enum_values(&reg, id, "resolution"), res, "{id}");
        assert_eq!(schema.string_default("resolution"), Some("720p"), "{id}");
        match schema.params.get("aspect_ratio") {
            Some(ParamSpec::AspectRatio(a)) => {
                assert_eq!((a.allowed.as_slice(), a.default.as_deref()), (&["16:9".to_string(), "9:16".into(), "1:1".into()][..], Some("16:9")), "{id}")
            }
            other => panic!("{id} aspect_ratio is {other:?}"),
        }
        let refs = schema.ref_inputs.as_ref().unwrap();
        let mut roles: Vec<(&str, u32)> = refs.roles.iter().map(|(k, r)| (k.as_str(), r.max_count)).collect();
        roles.sort_unstable();
        assert_eq!((roles, refs.max_total), (vec![("first_frame", 1), ("last_frame", 1), ("reference", 7)], 7), "{id}");
        assert_eq!(schema.params.contains_key("audio"), audio, "{id}");
        assert_eq!(schema.prompt.max_length, Some(prompt), "{id}");
        assert_eq!(schema.extra_allowlist, extras, "{id}");
        assert!((schema.pricing.base_cost_usd - 0.42).abs() < 1e-9, "{id}: $0.084 x 5");
    }
}

/// Kling's current API design (2026-11-03): the text-to-video body is
/// `prompt` ("The prompt can include positive and negative descriptions"),
/// `settings` and `options`, and image-to-video's is `contents`, `settings`
/// and `options` — no negative prompt anywhere, so no video row declares one;
/// Kling 3.0's only allowlisted extra is `settings.multi_shot` (multi-shot is
/// written in the prompt, "shot n, m, words;", so the legacy `shot_type` and
/// `multi_prompt` are gone).
/// @see <https://kling.ai/document-api/api/video/2-6/text-to-video.md> (2026-11-03)
/// @see <https://kling.ai/document-api/api/video/3-0-omni/text-to-video.md> (2026-11-03)
#[test]
fn kling_video_rows_match_the_current_api_design() {
    let reg = registry();
    for id in ["kling/video-kling-v2-5-turbo", "kling/video-kling-v2-6", "kling/video-kling-v3"] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(!schema.params.contains_key("negative_prompt"), "{id}: the current body has no negative prompt");
        let want: &[&str] = if id.ends_with("v3") { &["multi_shot"] } else { &[] };
        assert_eq!(schema.extra_allowlist, want, "{id}");
    }
}

/// Kling 3.0 on the legacy text2video / image2video endpoints (both
/// `model_name` enums list kling-v3): text and image input, 3-15 s,
/// 16:9 | 9:16 | 1:1, mode std | pro | 4k, native audio (`sound`),
/// first + last frame. Camera control is "Not Supported" and cfg_scale is not
/// documented for 3.0, so neither is allowlisted.
/// @see https://kling.ai/document-api/api/video/3-0-omni/text-to-video.md (2026-10-30):
///   "`settings.duration` … `3`, `4`, … `15`", "`settings.aspect_ratio` …
///   `16:9`, `9:16`, `1:1`" (the camera quote is from the legacy video/1-6 page,
///   read 2026-09-11 and since unpublished)
/// @see https://kling.ai/document-api/guides/capability-map/video.md (2026-10-30)
#[test]
fn kling_v3_video_matches_the_capability_map() {
    let reg = registry();
    let id = "kling/video-kling-v3";
    let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
    assert!(schema.capabilities.text_to_video && schema.capabilities.image_to_video, "{id}: text and image input");
    match schema.params.get("duration_seconds") {
        Some(ParamSpec::Float(f)) => {
            assert_eq!(f.min, Some(3.0), "{id}: 3~15 s");
            assert_eq!(f.max, Some(15.0), "{id}: 3~15 s");
        }
        other => panic!("{id} duration_seconds is {other:?}"),
    }
    let mut got = aspect_ratios(&reg, id);
    got.sort();
    let mut want: Vec<String> = ["16:9", "9:16", "1:1"].iter().map(|s| s.to_string()).collect();
    want.sort();
    assert_eq!(got, want, "{id} aspect ratios");
    assert!(matches!(schema.params.get("audio"), Some(ParamSpec::Bool(_))), "{id}: Kling 3.0 documents sound (canonical audio)");
    // "Kling 3.0 | … | 720P, 1080P, 4K" is the canonical `resolution`, sent as
    // the legacy `mode` (std | pro | 4k), never an extra (2026-11-03).
    let mut res = enum_values(&reg, id, "resolution");
    res.sort();
    assert_eq!(res, ["1080p", "4k", "720p"], "{id}: 720p, 1080p or 4k");
    assert!(!schema.extra_allowlist.iter().any(|k| k == "mode"), "{id}: mode is derived from resolution");
    for key in ["cfg_scale", "camera_control"] {
        assert!(!schema.extra_allowlist.iter().any(|k| k == key), "{id} allowlists {key}, which Kling 3.0 does not support");
    }
    // "Maximum length: 3072 characters (recommended: ≤ 2500)." (2026-12-23)
    assert_eq!(schema.prompt.max_length, Some(3072), "{id}: the prompt limit, not the recommendation");
    let refs = schema.ref_inputs.as_ref().expect("Kling 3.0 takes frames");
    assert!(refs.roles.contains_key("first_frame"), "{id}: first frame");
    assert!(refs.roles.contains_key("last_frame"), "{id}: First/Last Frame is Supported");
}

// ─── leonardo: 2026-09-11 drift decisions applied ───────────────────────────

/// Veo 3.1 Fast (`VEO3_1FAST`): the v1 Veo 3.1 guide covers it — "model ...
/// Set to VEO3_1, VEO3_1FAST", "duration ... Set to 4, 6, or 8", "resolution
/// ... Set to RESOLUTION_720 and RESOLUTION_1080"; Leonardo's model schema
/// caps its prompt at 9999 characters.
/// @see <https://docs.leonardo.ai/v1.0/docs/veo-31> (read 2026-09-11)
/// @see <https://docs.leonardo.ai/reference/creategeneration> — Veo3_1FastGenerate001GenerationRequest, prompt maxLength 9999 (read 2026-09-11)
#[test]
fn leonardo_veo3_1_fast_matches_the_veo_3_1_fast_contract() {
    let reg = registry();
    let schema = reg.get("leonardo/veo3.1-fast").expect("veo3.1-fast missing");
    assert!(schema.capabilities.image_to_video);
    assert_eq!(
        enum_values(&reg, "leonardo/veo3.1-fast", "resolution"),
        vec!["720p".to_string(), "1080p".to_string()],
        "Veo 3.1 Fast renders at 720p or 1080p on the v1 API"
    );
    assert_eq!(schema.prompt.max_length, Some(9999), "Veo 3.1 Fast prompt limit");
    // "duration {"type":"integer","enum":[4,6,8],"default":8}" (Leonardo's v2
    // model list, 2026-11-03): 5 and 7 s were advertised and then refused.
    match schema.params.get("duration_seconds") {
        Some(ParamSpec::Float(f)) => {
            assert_eq!(f.values, vec![4.0, 6.0, 8.0], "Veo 3.1 Fast: 4, 6 or 8 s, nothing between");
            assert_eq!(f.default, Some(8.0), "Veo 3.1 Fast defaults to 8 s");
        }
        other => panic!("veo3.1-fast duration_seconds is {other:?}"),
    }
}

// ─── ideogram: vendor feature audit, 2026-11-03 ─────────────────────────────

/// Ideogram 3.0 (`POST /v1/ideogram-v3/generate`): "resolution … The
/// resolutions supported for Ideogram 3.0" (69 WxH values) is the canonical
/// `size`, and "aspect_ratio … Cannot be combined with resolution". No 3.0
/// row declared a size, so the adapter's `resolution` mapping was unreachable.
/// @see <https://developer.ideogram.ai/openapi/ideogram-api-v1.json> (2026-11-03)
#[test]
fn ideogram_v3_rows_take_the_documented_resolutions_as_size() {
    use litegen::capabilities::schema::SizeSpec;
    const RESOLUTION_V3: &str = "512x1536 576x1408 576x1472 576x1536 640x1344 640x1408 640x1472 640x1536 \
        704x1152 704x1216 704x1280 704x1344 704x1408 704x1472 736x1312 768x1088 768x1216 768x1280 768x1344 \
        800x1280 832x960 832x1024 832x1088 832x1152 832x1216 832x1248 864x1152 896x960 896x1024 896x1088 \
        896x1120 896x1152 960x832 960x896 960x1024 960x1088 1024x832 1024x896 1024x960 1024x1024 1088x768 \
        1088x832 1088x896 1088x960 1120x896 1152x704 1152x832 1152x864 1152x896 1216x704 1216x768 1216x832 \
        1248x832 1280x704 1280x768 1280x800 1312x736 1344x640 1344x704 1344x768 1408x576 1408x640 1408x704 \
        1472x576 1472x640 1472x704 1536x512 1536x576 1536x640";
    let mut want: Vec<String> = RESOLUTION_V3.split_whitespace().map(str::to_string).collect();
    want.sort();
    assert_eq!(want.len(), 69);
    let reg = registry();
    for id in ["ideogram/ideogram-v3", "ideogram/ideogram-v3-turbo", "ideogram/ideogram-v3-quality"] {
        let schema = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        match schema.params.get("size") {
            Some(ParamSpec::Size(SizeSpec::Enum(e))) => {
                let mut got: Vec<String> = e.values.iter().map(|(w, h)| format!("{w}x{h}")).collect();
                got.sort();
                assert_eq!(got, want, "{id}: the ResolutionV3 enum");
            }
            other => panic!("{id} size is {other:?}, expected the 3.0 resolution enum"),
        }
    }
}

/// 4.5 Precise Edit: "`reference_images` (files, optional) — Optional images
/// to guide the edit (max 4 …). They are never edited themselves … A request
/// with a `mask` can include at most three, because the mask takes up one
/// reference slot." The row took none. Image + mask + references ≤ 5 holds the
/// slot rule for a mask the caller sends (a drawn one is the adapter's check).
/// @see <https://developer.ideogram.ai/v2/api-reference/images/precise-edit/ideogram-4-5.md> (2026-11-03)
#[test]
fn ideogram_precise_edit_takes_up_to_four_guiding_references() {
    let reg = registry();
    // 4.6 takes 4.5's request (…/precise-edit/ideogram-4-6.md, 2026-12-23).
    for id in ["ideogram/ideogram-4-5-precise-edit", "ideogram/ideogram-4-6-precise-edit"] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        let ri = m.ref_inputs.as_ref().unwrap_or_else(|| panic!("{id} declares no ref_inputs"));
        assert_eq!(ri.roles.get("reference").map(|r| (r.required, r.max_count)), Some((false, 4)), "{id}: up to 4 guiding images");
        assert_eq!(ri.max_total, 5, "{id}: the image, and a mask and the references sharing 4 slots");
        match &ri.provider_format {
            litegen::capabilities::schema::RefProviderFormat::Multipart(mp) => {
                assert_eq!(mp.field_map.get("reference").map(String::as_str), Some("reference_images"), "{id}")
            }
            other => panic!("{id}: refs go as {other:?}"),
        }
    }
}

// ─── ideogram: 2026-09-11 drift decisions applied ───────────────────────────

/// Ideogram 4.0 is text-to-image only on `POST /v1/ideogram-v4/generate`:
/// the request has `text_prompt`, `resolution`, `rendering_speed` and
/// `enable_copyright_detection` — no aspect_ratio, seed, negative prompt,
/// style or reference-image field. Its `resolution` is the `ResolutionV4`
/// enum ("The 1K and 2K resolutions supported for Ideogram 4.0"), which we
/// advertise as the `size` enum. The three rows mirror the 3.0 speed tiers
/// (FLASH "currently return[s] a 400" on 4.0, so it has no row).
/// @see <https://developer.ideogram.ai/openapi.json> (post_generate_image_v4, ResolutionV4), read 2026-09-11
#[test]
fn ideogram_v4_rows_match_the_v4_generate_contract() {
    use litegen::capabilities::schema::SizeSpec;
    const RESOLUTION_V4: [(u32, u32); 38] = [
        (2048, 2048),
        (1440, 2880),
        (2880, 1440),
        (1664, 2496),
        (2496, 1664),
        (1792, 2240),
        (2240, 1792),
        (1440, 2560),
        (2560, 1440),
        (1600, 2560),
        (2560, 1600),
        (1728, 2304),
        (2304, 1728),
        (1296, 3168),
        (3168, 1296),
        (1152, 2944),
        (2944, 1152),
        (1248, 3328),
        (3328, 1248),
        (1280, 3072),
        (3072, 1280),
        (1024, 3072),
        (3072, 1024),
        (1024, 1024),
        (896, 1120),
        (1120, 896),
        (864, 1152),
        (1152, 864),
        (832, 1248),
        (1248, 832),
        (800, 1280),
        (1280, 800),
        (720, 1280),
        (1280, 720),
        (720, 1440),
        (1440, 720),
        (512, 1536),
        (1536, 512),
    ];
    let mut theirs = RESOLUTION_V4.to_vec();
    theirs.sort();
    let reg = registry();
    for id in ["ideogram/ideogram-v4", "ideogram/ideogram-v4-turbo", "ideogram/ideogram-v4-quality"] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing from the catalog"));
        assert!(m.capabilities.text_to_image, "{id} must be text-to-image");
        assert!(!m.capabilities.image_to_image, "{id}: v4 generate takes no reference images");
        assert!(m.ref_inputs.is_none(), "{id}: v4 generate takes no reference images");
        for absent in ["aspect_ratio", "seed", "negative_prompt", "style"] {
            assert!(!m.params.contains_key(absent), "{id} advertises {absent}, which v4 generate lacks");
        }
        let mut ours = match m.params.get("size") {
            Some(ParamSpec::Size(SizeSpec::Enum(e))) => e.values.clone(),
            other => panic!("{id} size is {other:?}, expected the ResolutionV4 enum"),
        };
        ours.sort();
        assert_eq!(ours, theirs, "{id} sizes differ from Ideogram's ResolutionV4 enum");
        for key in &m.extra_allowlist {
            assert!(["enable_copyright_detection"].contains(&key.as_str()), "{id} allowlists {key:?}, not a v4 generate field");
        }
    }
}

// ─── fal: 2026-09-11 drift decisions applied ────────────────────────────────

/// `fal/ltx-2.3` is text- and image-to-video over fal-ai/ltx-2.3/{text,image}-to-video.
/// Both request schemas: prompt maxLength 5000; duration enum [6, 8, 10]
/// (default 6 — expressed as the 6–10 range); resolution enum [1080p, 1440p,
/// 2160p]; aspect_ratio 16:9 | 9:16 (image-to-video adds `auto`); fps enum
/// [24, 25, 48, 50]; no seed.
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/ltx-2.3/text-to-video>, read 2026-09-11
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/ltx-2.3/image-to-video>, read 2026-09-11
#[test]
fn fal_ltx_2_3_matches_the_ltx_2_3_endpoint_schemas() {
    let reg = registry();
    let id = "fal/ltx-2.3";
    let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing from the catalog"));
    assert!(m.capabilities.text_to_video && m.capabilities.image_to_video, "{id} capabilities");
    assert_eq!(m.prompt.max_length, Some(5000), "{id} prompt maxLength is 5000");
    match m.params.get("duration_seconds") {
        Some(ParamSpec::Float(d)) => {
            assert_eq!((d.min, d.max, d.default), (Some(6.0), Some(10.0), Some(6.0)), "{id} duration is 6 | 8 | 10, default 6");
        }
        other => panic!("{id} duration_seconds is {other:?}"),
    }
    assert_eq!(enum_values(&reg, id, "resolution"), ["1080p", "1440p", "2160p"], "{id} resolution enum");
    let mut ars = aspect_ratios(&reg, id);
    ars.sort();
    assert_eq!(ars, ["16:9", "9:16"], "{id} aspect ratios (both endpoints)");
    match m.params.get("fps") {
        Some(ParamSpec::Int(f)) => assert_eq!((f.min, f.max), (Some(24), Some(50)), "{id} fps is 24 | 25 | 48 | 50"),
        other => panic!("{id} fps is {other:?}"),
    }
    assert!(!m.params.contains_key("seed"), "{id}: neither LTX-2.3 endpoint takes a seed");
    let ri = m.ref_inputs.as_ref().expect("start frame ref input");
    assert_eq!(ri.max_total, 1);
    let init = ri.roles.get("init").expect("init role");
    assert!(!init.required, "{id} is text-to-video without a start frame");
}

// ─── minimax: 2026-09-11 drift decisions applied ────────────────────────────

/// MiniMax-H3 does text-to-video, first/last-frame image-to-video and
/// reference-to-video; "`480P` / `768P` / `2K` resolution, 4–15s duration"
/// (480P since 2026-12, "served by RunningHub"); prompt ≤ 7000 characters.
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-v2-create.md> (2026-12-23)
#[test]
fn minimax_h3_matches_the_v2_create_contract() {
    let reg = registry();
    let schema = reg.get("minimax/MiniMax-H3").expect("minimax/MiniMax-H3 missing");
    assert!(schema.capabilities.text_to_video && schema.capabilities.image_to_video);
    assert_eq!(enum_values(&reg, "minimax/MiniMax-H3", "resolution"), vec!["480P", "768P", "2K"]);
    match schema.params.get("duration_seconds") {
        Some(ParamSpec::Int(d)) => assert_eq!((d.min, d.max), (Some(4), Some(15))),
        other => panic!("MiniMax-H3 duration_seconds is {other:?}, expected an integer 4-15"),
    }
    assert_eq!(schema.prompt.max_length, Some(7000));
    let roles = &schema.ref_inputs.as_ref().expect("MiniMax-H3 takes image inputs").roles;
    assert_eq!(roles.get("first_frame").map(|r| r.max_count), Some(1));
    assert_eq!(roles.get("last_frame").map(|r| r.max_count), Some(1));
    assert_eq!(roles.get("reference").map(|r| r.max_count), Some(9), "reference images ≤ 9");
    // Text-to-video rejects `adaptive`, and one list serves every mode.
    let ratios = aspect_ratios(&reg, "minimax/MiniMax-H3");
    assert!(!ratios.is_empty() && !ratios.iter().any(|r| r == "adaptive"), "{ratios:?}");
}

/// MiniMax-H3-Max: "Supports text-to-video, image-to-video (first / last
/// frame), and reference-to-video (reference image / video / audio); `480P` /
/// `768P` / `1080P` resolution, **`2K` is not supported**; 5–15s duration",
/// and "up to 50,000 characters for `MiniMax-H3-Max`".
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-v2-create.md> (2026-12-23)
#[test]
fn minimax_h3_max_has_no_2k_no_4s_and_takes_references() {
    let reg = registry();
    let schema = reg.get("minimax/MiniMax-H3-Max").expect("minimax/MiniMax-H3-Max missing");
    assert!(schema.capabilities.text_to_video && schema.capabilities.image_to_video);
    assert_eq!(schema.prompt.max_length, Some(50_000));
    assert_eq!(enum_values(&reg, "minimax/MiniMax-H3-Max", "resolution"), vec!["480P", "768P", "1080P"]);
    match schema.params.get("duration_seconds") {
        Some(ParamSpec::Int(d)) => assert_eq!((d.min, d.max), (Some(5), Some(15))),
        other => panic!("MiniMax-H3-Max duration_seconds is {other:?}, expected an integer 5-15"),
    }
    let roles = &schema.ref_inputs.as_ref().expect("MiniMax-H3-Max takes first/last frames").roles;
    assert!(roles.contains_key("first_frame") && roles.contains_key("last_frame"));
    assert_eq!(roles.get("reference").map(|r| r.max_count), Some(9), "reference images ≤ 9, as on H3");
}

// ─── PixVerse, MiniMax and Vidu: model-drift run, 2026-12-23 ────────────────

/// PixVerse V7 on text/, img/ and fusion/ (never transition/, whose `model`
/// enum is c1, v6, v5.6, v5). text/ and img/ give it "3–60 seconds" in their
/// tables and "V7: 1–60" in their schemas, and fusion/ "3–60" in both, so the
/// row starts at 3. "480p, 720p, 1080p, `2k` (lowercase)"; eight ratios;
/// "V7: up to 30 images"; the prompt is "Optional for V7" with an image only.
/// The same rate with or without sound: 16 credits a second at 720p, 225
/// credits to the dollar.
/// @see <https://docs.platform.pixverse.ai/text-to-video-13016634e0.md> (2026-12-23)
/// @see <https://docs.platform.pixverse.ai/image-to-video-13016633e0.md> (2026-12-23)
/// @see <https://docs.platform.pixverse.ai/reference-to-video-fusion-43051214e0.md> (2026-12-23)
/// @see <https://docs.platform.pixverse.ai/pixverse-api-pricing-2394995m0.md> (2026-12-23)
#[test]
fn pixverse_v7_is_carried_with_its_documented_contract() {
    let reg = registry();
    let id = "pixverse/v7";
    let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
    assert!(m.capabilities.text_to_video && m.capabilities.image_to_video);
    match m.params.get("duration_seconds") {
        Some(ParamSpec::Int(d)) => assert_eq!((d.min, d.max, d.default), (Some(3), Some(60), Some(5))),
        other => panic!("{id} duration_seconds is {other:?}"),
    }
    assert_eq!(enum_values(&reg, id, "resolution"), ["480p", "720p", "1080p", "2k"]);
    let mut ratios = aspect_ratios(&reg, id);
    ratios.sort();
    assert_eq!(ratios, ["16:9", "1:1", "21:9", "2:3", "3:2", "3:4", "4:3", "9:16"], "`auto` is Fusion's alone");
    assert!(!m.prompt.required && m.prompt.required_for_text_to_video, "text and references need a prompt, an image does not");
    // "For models other than V7, both switches default to `false`": V7's own default is not stated.
    assert!(matches!(m.params.get("audio"), Some(ParamSpec::Bool(b)) if b.default.is_none()), "{:?}", m.params.get("audio"));
    let refs = m.ref_inputs.as_ref().expect("images");
    assert_eq!(refs.roles.get("first_frame").map(|r| r.max_count), Some(1));
    assert_eq!(refs.roles.get("reference").map(|r| r.max_count), Some(30));
    assert!(!refs.roles.contains_key("last_frame"), "transition/ takes no v7");
    assert!((m.pricing.base_cost_usd - 80.0 / 225.0).abs() < 1e-6, "720p, 5 s: 80 credits");
}

/// PixVerse V5.6 and V5.5, held back until pixverse.rs refused their 10 s
/// clip at 1080p: "5, 8, or 10 seconds | 360p, 540p, 720p, 1080p; 10 seconds
/// is unavailable at 1080p", five ratios, sound on or off (default off).
/// transition/ takes V5.6 only; fusion/ takes 1–7 images on both. Fixed
/// credits a clip: 5 s at 540p, silent, 35 and 45.
/// @see <https://docs.platform.pixverse.ai/image-to-video-13016633e0.md> (2026-12-23)
/// @see <https://docs.platform.pixverse.ai/first-and-last-frame-video-43051213e0.md> (2026-12-23)
/// @see <https://docs.platform.pixverse.ai/reference-to-video-fusion-43051214e0.md> (2026-12-23)
/// @see <https://docs.platform.pixverse.ai/pixverse-api-pricing-2394995m0.md> (2026-12-23)
#[test]
fn pixverse_v5_6_and_v5_5_are_carried_with_their_documented_contract() {
    let reg = registry();
    for (id, credits, last_frame) in [("pixverse/v5.6", 35.0, true), ("pixverse/v5.5", 45.0, false)] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(m.capabilities.text_to_video && m.capabilities.image_to_video, "{id}");
        match m.params.get("duration_seconds") {
            Some(ParamSpec::Int(d)) => assert_eq!((d.values.clone(), d.default), (vec![5, 8, 10], Some(5)), "{id}"),
            other => panic!("{id} duration_seconds is {other:?}"),
        }
        assert_eq!(enum_values(&reg, id, "resolution"), ["360p", "540p", "720p", "1080p"], "{id}");
        let mut ratios = aspect_ratios(&reg, id);
        ratios.sort();
        assert_eq!(ratios, ["16:9", "1:1", "3:4", "4:3", "9:16"], "{id}");
        assert!(matches!(m.params.get("audio"), Some(ParamSpec::Bool(b)) if b.default == Some(false)), "{id}");
        let refs = m.ref_inputs.as_ref().expect("images");
        assert_eq!(refs.roles.contains_key("last_frame"), last_frame, "{id}");
        assert_eq!(refs.roles.get("reference").map(|r| r.max_count), Some(7), "{id}");
        assert!((m.pricing.base_cost_usd - credits / 225.0).abs() < 1e-6, "{id}: {}", m.pricing.base_cost_usd);
    }
}

/// fusion/ takes reference images on V6 and C1 too ("`c1` / `v6` standard
/// image mode … | 1–7"), at the model's own rate; V6 Max "is not supported by
/// this endpoint", and v5 and v4.5 need each image typed as subject or
/// background, which litegen does not ask for.
/// @see <https://docs.platform.pixverse.ai/reference-to-video-fusion-43051214e0.md> (2026-12-23)
#[test]
fn pixverse_v6_and_c1_take_up_to_seven_reference_images() {
    let reg = registry();
    let references =
        |id: &str| reg.get(id).unwrap_or_else(|| panic!("{id} missing")).ref_inputs.as_ref().and_then(|r| r.roles.get("reference")).map(|r| r.max_count);
    for id in ["pixverse/v6", "pixverse/c1"] {
        assert_eq!(references(id), Some(7), "{id}");
    }
    for id in ["pixverse/v6-max", "pixverse/v5", "pixverse/v4.5", "pixverse/v3.5"] {
        assert_eq!(references(id), None, "{id}");
    }
}

/// MiniMax's H3 extended models on the V2 API, each at "768P" by default:
/// Max-Turbo "`480P` / `768P` / `1080P` … 5–15s", MG "`768P` / `2K` … 4–15s",
/// NC "`480P` / `768P` … 4–15s"; up to 7,000 characters; reference images ≤ 9.
/// Text and frames at 768P: $0.04, $0.04 and $0.03 a second.
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-v2-create.md> (2026-12-23)
/// @see <https://platform.minimax.io/docs/pricing/overview.md> (2026-12-23)
#[test]
fn minimax_h3_extended_models_are_carried_with_their_documented_contract() {
    let reg = registry();
    for (id, tiers, min, price) in [
        ("minimax/MiniMax-H3-Max-Turbo", &["480P", "768P", "1080P"][..], 5, 0.20),
        ("minimax/MiniMax-H3-MG", &["768P", "2K"][..], 4, 0.20),
        ("minimax/MiniMax-H3-NC", &["480P", "768P"][..], 4, 0.15),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(m.capabilities.text_to_video && m.capabilities.image_to_video, "{id}");
        assert_eq!(enum_values(&reg, id, "resolution"), tiers, "{id}");
        match m.params.get("duration_seconds") {
            Some(ParamSpec::Int(d)) => assert_eq!((d.min, d.max, d.default), (Some(min), Some(15), Some(5)), "{id}"),
            other => panic!("{id} duration_seconds is {other:?}"),
        }
        assert_eq!(m.prompt.max_length, Some(7000), "{id}");
        let refs = m.ref_inputs.as_ref().unwrap();
        assert!(refs.roles.contains_key("first_frame") && refs.roles.contains_key("last_frame"), "{id}");
        assert_eq!(refs.roles.get("reference").map(|r| r.max_count), Some(9), "{id}");
        assert!((m.pricing.base_cost_usd - price).abs() < 1e-9, "{id}: {}", m.pricing.base_cost_usd);
    }
}

/// "Use the optional `generate_audio` parameter to control whether the video
/// includes audio: `true` (default)", on every model of the V2 endpoint; the
/// v1 pages have no such field.
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-v2-create.md> (2026-12-23)
#[test]
fn every_minimax_h3_video_row_takes_the_audio_switch() {
    let reg = registry();
    for m in reg.for_provider("minimax").filter(|m| m.media_type == MediaType::Video) {
        let switch = matches!(m.params.get("audio"), Some(ParamSpec::Bool(b)) if b.default == Some(true));
        assert_eq!(switch, m.id.starts_with("minimax/MiniMax-H3"), "{}: {:?}", m.id, m.params.get("audio"));
    }
}

/// The v1 models' own default: "`768P` (default)" on Hailuo, "Other models |
/// `720P` (default)" at "6" s on the 01 series, so a clip that names no
/// resolution is made at the one it was priced at.
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-t2v.md> (2026-12-23)
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-i2v.md> (2026-12-23)
#[test]
fn minimax_v1_rows_name_minimaxs_default_resolution() {
    let reg = registry();
    let default = |id: &str| reg.get(id).unwrap_or_else(|| panic!("{id} missing")).string_default("resolution").map(str::to_string);
    for id in ["minimax/MiniMax-Hailuo-02", "minimax/MiniMax-Hailuo-2.3", "minimax/MiniMax-Hailuo-2.3-Fast"] {
        assert_eq!(default(id).as_deref(), Some("768P"), "{id}");
    }
    for id in ["minimax/T2V-01", "minimax/T2V-01-Director", "minimax/I2V-01", "minimax/I2V-01-live", "minimax/I2V-01-Director"] {
        assert_eq!(default(id).as_deref(), Some("720P"), "{id}");
        assert_eq!(enum_values(&reg, id, "resolution"), ["720P"], "{id}");
    }
}

/// Hailuo animates an image without a prompt: image-to-video requires only
/// "- model - first_frame_image", while text-to-video requires "- model -
/// prompt".
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-i2v.md> (2026-12-23)
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-t2v.md> (2026-12-23)
#[test]
fn minimax_hailuo_needs_a_prompt_for_text_to_video_only() {
    let reg = registry();
    for (id, text) in [("minimax/MiniMax-Hailuo-02", true), ("minimax/MiniMax-Hailuo-2.3", true), ("minimax/MiniMax-Hailuo-2.3-Fast", false)] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!((m.capabilities.text_to_video, m.prompt.required, m.prompt.required_for_text_to_video), (text, false, text), "{id}");
    }
}

/// MiniMax prices its 01 series again ("T2V-01 / T2V-01-Director | $0.43 per
/// 720P, 6s video", "I2V-01 / I2V-01-live / I2V-01-Director | $0.43", "S2V-01
/// | $0.65"), so the rows are carried: 6 s, text on T2V, a required first
/// frame on I2V (whose prompt is optional), one required face on S2V.
/// @see <https://platform.minimax.io/docs/pricing/overview.md> (2026-12-23)
/// @see <https://platform.minimax.io/docs/faq/models.md> (2026-12-23)
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-i2v.md> (2026-12-23)
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-s2v.md> (2026-12-23)
#[test]
fn minimaxs_01_series_is_carried_at_its_published_prices() {
    let reg = registry();
    for (id, text, role, price) in [
        ("minimax/T2V-01", true, None, 0.43),
        ("minimax/T2V-01-Director", true, None, 0.43),
        ("minimax/I2V-01", false, Some("first_frame"), 0.43),
        ("minimax/I2V-01-live", false, Some("first_frame"), 0.43),
        ("minimax/I2V-01-Director", false, Some("first_frame"), 0.43),
        ("minimax/S2V-01", false, Some("subject"), 0.65),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!((m.capabilities.text_to_video, m.capabilities.image_to_video), (text, !text), "{id}");
        match m.params.get("duration_seconds") {
            Some(ParamSpec::Float(d)) => assert_eq!((d.min, d.max, d.default), (Some(6.0), Some(6.0), Some(6.0)), "{id}"),
            other => panic!("{id} duration_seconds is {other:?}"),
        }
        assert_eq!((m.prompt.required, m.prompt.max_length), (text, Some(2000)), "{id}");
        let roles = m.ref_inputs.as_ref().map(|r| r.roles.iter().map(|(k, r)| (k.as_str(), r.required, r.min_count, r.max_count)).collect::<Vec<_>>());
        assert_eq!(roles, role.map(|r| vec![(r, true, 1, 1)]), "{id}");
        assert_eq!(m.extra_allowlist, ["prompt_optimizer"], "{id}: fast_pretreatment is Hailuo's");
        assert!((m.pricing.base_cost_usd - price).abs() < 1e-9, "{id}");
    }
}

/// MiniMax-H3-Image and its Highspeed twin ("both take the same parameters
/// and limits"): prompts of up to 32000 characters, "1 to 16 reference
/// images", `area` 1K / 2K / 4K (default 4K), an exact size of 655,360 to
/// 20,000,000 pixels within 3:1, png / jpeg / webp. Priced by token; the row
/// bills MiniMax's "Example total cost" at list price ($0.06879 and $0.13001
/// for a 4K image from text), not its limited-time half off 4K.
/// @see <https://platform.minimax.io/docs/api-reference/image-generation-h3-generations.md> (2026-12-23)
/// @see <https://platform.minimax.io/docs/api-reference/image-generation-h3-edits.md> (2026-12-23)
/// @see <https://platform.minimax.io/docs/pricing/overview.md> (2026-12-23)
#[test]
fn minimax_h3_image_is_carried_with_its_documented_contract() {
    use litegen::capabilities::schema::SizeSpec;
    let reg = registry();
    for (id, price) in [("minimax/MiniMax-H3-Image", 0.06879), ("minimax/MiniMax-H3-Image-Highspeed", 0.13001)] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(m.capabilities.text_to_image && m.capabilities.image_to_image && !m.capabilities.inpainting, "{id}: \"masked edits\" are not supported");
        assert_eq!((m.prompt.required, m.prompt.max_length), (true, Some(32000)), "{id}");
        assert_eq!(enum_values(&reg, id, "resolution"), ["1K", "2K", "4K"], "{id}");
        assert_eq!(enum_values(&reg, id, "output_format"), ["jpeg", "png", "webp"], "{id}");
        match m.params.get("size") {
            Some(ParamSpec::Size(SizeSpec::Freeform(f))) => {
                assert_eq!((f.min_pixels, f.max_pixels, f.max_aspect, f.multiple_of), (Some(655_360), Some(20_000_000), Some(3.0), None), "{id}");
            }
            other => panic!("{id} size is {other:?}"),
        }
        for ar in aspect_ratios(&reg, id) {
            let (w, h) = ar.split_once(':').and_then(|(w, h)| Some((w.parse::<f64>().ok()?, h.parse::<f64>().ok()?))).unwrap_or_else(|| panic!("{id}: {ar}"));
            assert!((1.0 / 3.0..=3.0).contains(&(w / h)) && w <= 300.0 && h <= 300.0, "{id}: {ar} is outside 1:3 to 3:1");
        }
        let refs = m.ref_inputs.as_ref().unwrap();
        assert_eq!(refs.roles.keys().collect::<Vec<_>>(), ["init"], "{id}");
        assert_eq!((refs.max_total, refs.roles["init"].max_count), (16, 16), "{id}");
        assert!((m.pricing.base_cost_usd - price).abs() < 1e-9, "{id}");
    }
}

/// image-01-live: "Legacy image model supporting text-to-image and
/// image-to-image generation with enhanced hand-drawn and cartoon styles", at
/// image-01's $0.0035. `21:9` is "supported by `image-01` only" and width and
/// height are "Only effective for `image-01`".
/// @see <https://platform.minimax.io/docs/faq/models.md> (2026-12-23)
/// @see <https://platform.minimax.io/docs/api-reference/image-generation-t2i.md> (2026-12-23)
#[test]
fn minimax_image_01_live_is_image_01_without_its_size_and_widest_ratio() {
    let reg = registry();
    let live = reg.get("minimax/image-01-live").expect("minimax/image-01-live missing");
    let mut ratios = aspect_ratios(&reg, "minimax/image-01-live");
    ratios.push("21:9".into());
    assert_eq!(ratios, aspect_ratios(&reg, "minimax/image-01"));
    assert!(!live.params.contains_key("size"));
    assert_eq!(live.prompt.max_length, Some(1500));
    assert!(live.capabilities.text_to_image && live.capabilities.image_to_image);
    assert!((live.pricing.base_cost_usd - 0.0035).abs() < 1e-9);
}

/// Vidu's image API (`POST /ent/v2/reference2image`): `viduq2` makes images
/// from text or 1–7 references at 1080p / 2K / 4K, `viduq1` from 1–7
/// references at 1080p. Prompts "must not exceed 2000 characters". Text at
/// 1080p on viduq2 is 6 credits, a viduq1 image 20, at $0.005 a credit.
/// @see <https://platform.vidu.com/docs/api-reference/image-generation.md> (2026-12-23)
/// @see <https://platform.vidu.com/docs/pricing.md> (2026-12-23)
#[test]
fn vidu_image_rows_are_carried_with_their_documented_contract() {
    let reg = registry();
    for (id, text, tiers, ratios, first, price) in [
        ("vidu/image-viduq2", true, &["1K", "2K", "4K"][..], &["16:9", "9:16", "1:1", "3:4", "4:3", "21:9", "2:3", "3:2"][..], 0, 0.03),
        ("vidu/image-viduq1", false, &[][..], &["16:9", "9:16", "1:1", "3:4", "4:3"][..], 1, 0.10),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.media_type, MediaType::Image, "{id}");
        assert_eq!((m.capabilities.text_to_image, m.capabilities.image_to_image), (text, true), "{id}");
        assert_eq!((m.prompt.required, m.prompt.max_length), (true, Some(2000)), "{id}");
        assert_eq!(enum_values(&reg, id, "resolution"), tiers, "{id}");
        assert_eq!(aspect_ratios(&reg, id), ratios, "{id}");
        let init = &m.ref_inputs.as_ref().unwrap().roles["init"];
        assert_eq!((init.required, init.min_count, init.max_count), (first == 1, first, 7), "{id}");
        assert!((m.pricing.base_cost_usd - price).abs() < 1e-9, "{id}");
    }
}

// ─── hunyuan: 2026-09-11 drift decisions applied ────────────────────────────

/// `SubmitImageToVideoGeneralJob` (图生视频通用能力): Image is its only required
/// member, Prompt is optional and "最多支持200个 utf-8 字符".
/// @see <https://raw.githubusercontent.com/TencentCloud/tencentcloud-sdk-go/master/tencentcloud/vclm/v20240523/models.go> (2026-09-11)
/// @see <https://cloud.tencent.com/document/api/1616/124465> (2026-09-11)
#[test]
fn hunyuan_video_i2v_requires_one_image_and_an_optional_short_prompt() {
    let reg = registry();
    let schema = reg.get("hunyuan/hunyuan-video-i2v").expect("hunyuan-video-i2v missing");
    assert!(schema.capabilities.image_to_video);
    assert!(!schema.capabilities.text_to_video, "Image is required: no text-only jobs");
    assert!(!schema.prompt.required, "Prompt is optional");
    assert_eq!(schema.prompt.max_length, Some(200), "Prompt is at most 200 characters");
    let ri = schema.ref_inputs.as_ref().expect("hunyuan-video-i2v declares no ref_inputs");
    assert_eq!(ri.max_total, 1);
    let first = ri.roles.get("first_frame").expect("hunyuan-video-i2v declares no first_frame role");
    assert!(first.required && first.min_count == 1 && first.max_count == 1, "exactly one Image");
}

/// `Resolution`: "可选择：480p、720p、1080p". `Fps`: "从16, 24, 30中选择。默认值：30".
/// @see <https://raw.githubusercontent.com/TencentCloud/tencentcloud-sdk-go/master/tencentcloud/vclm/v20240523/models.go> (2026-09-11)
#[test]
fn hunyuan_video_i2v_resolution_and_fps_match_submit_image_to_video_general_job() {
    let reg = registry();
    assert_eq!(
        enum_values(&reg, "hunyuan/hunyuan-video-i2v", "resolution"),
        vec!["480p".to_string(), "720p".to_string(), "1080p".to_string()],
        "SubmitImageToVideoGeneralJob renders 480p, 720p or 1080p"
    );
    let schema = reg.get("hunyuan/hunyuan-video-i2v").unwrap();
    match schema.params.get("fps") {
        Some(ParamSpec::Int(f)) => {
            assert_eq!((f.min, f.max, f.default), (Some(16), Some(30), Some(30)), "Fps is 16, 24 or 30 (default 30)");
        }
        other => panic!("hunyuan-video-i2v fps is {other:?}, expected Int"),
    }
}

/// The adapter merges every allowlisted extra key into the request verbatim,
/// and Tencent fails an undefined parameter (UnknownParameter).
/// @see <https://raw.githubusercontent.com/TencentCloud/tencentcloud-sdk-go/master/tencentcloud/vclm/v20240523/models.go> (2026-09-11)
#[test]
fn hunyuan_video_i2v_extra_allowlist_names_only_submit_image_to_video_general_job_parameters() {
    const PARAMS: [&str; 6] = ["Image", "Prompt", "Resolution", "Fps", "LogoAdd", "LogoParam"];
    let reg = registry();
    let schema = reg.get("hunyuan/hunyuan-video-i2v").expect("hunyuan-video-i2v missing");
    for key in &schema.extra_allowlist {
        assert!(PARAMS.contains(&key.as_str()), "hunyuan-video-i2v allowlists {key:?}, which is not a SubmitImageToVideoGeneralJob parameter");
    }
}

/// 3D doc §2 rule 1: every model's `task` belongs to its modality, and the
/// `*_to_3d` flags appear only on 3D `generate` models.
#[test]
fn every_model_declares_a_task_its_modality_has() {
    use litegen::capabilities::schema::{MediaType, ModelTask};
    let reg = registry();
    for m in reg.all() {
        assert!(m.task.allowed_for(m.media_type), "{} declares task {:?} on a {:?} model", m.id, m.task, m.media_type);
        let c = &m.capabilities;
        if c.text_to_3d || c.image_to_3d || c.multiview_to_3d {
            assert_eq!(m.media_type, MediaType::Model3d, "{} sets a *_to_3d flag", m.id);
            assert_eq!(m.task, ModelTask::Generate, "{} sets a *_to_3d flag on a {:?} model", m.id, m.task);
        }
    }
}

/// 3D doc §3A: every 3D operation says which sources its vendor takes.
#[test]
fn every_3d_operation_declares_the_source_its_vendor_takes() {
    use litegen::capabilities::ModelTask;
    let reg = registry();
    for m in model3d_models(&reg).into_iter().filter(|m| m.task != ModelTask::Generate) {
        match m.params.get("source_model") {
            Some(ParamSpec::SourceModel(s)) => assert!(!s.formats.is_empty(), "{} takes no source format", m.id),
            other => panic!("{} is a {:?} operation without a source_model spec: {other:?}", m.id, m.task),
        }
    }
}

// ─── Partial image edits (PixelGenie 3D doc §4) ─────────────────────────────

#[test]
fn the_inpainting_flag_means_the_model_takes_a_mask() {
    // `supports_inpainting` is "takes a mask"; a flag without the role (or the
    // reverse) would advertise what the validator refuses.
    let reg = registry();
    for m in reg.all() {
        let takes_mask = m.ref_inputs.as_ref().is_some_and(|r| r.roles.contains_key("mask"));
        assert_eq!(m.capabilities.inpainting, takes_mask, "{}: inpainting flag vs mask role", m.id);
    }
}

/// @see <https://developer.ideogram.ai/v2/api-reference/images/precise-edit/ideogram-4-5.md>
/// (2026-10-30): "Black marks the area to edit"; context_window "at least
/// 256px on each side … between 1:6 and 6:1"; pixels "copied exactly";
/// quality very_low | low | medium | high. Price (rendered pricing page):
/// $0.008 / $0.03 / $0.06 / $0.22, medium the default.
#[test]
fn ideogram_precise_edit_takes_a_black_mask_and_a_256_px_box() {
    use litegen::capabilities::{MaskConvention, ParamSpec, PreservesUnmasked, RegionInput};
    let reg = registry();
    // 4.6's Precise Edit has 4.5's request and its prices at 2K (2026-12-23).
    for model in ["ideogram-4-5", "ideogram-4-6"] {
        let id = format!("ideogram/{model}-precise-edit");
        let m = reg.get(&id).unwrap_or_else(|| panic!("{id} missing"));
        let mask = &m.ref_inputs.as_ref().unwrap().roles["mask"];
        assert_eq!((mask.convention, mask.native_grow), (Some(MaskConvention::BlackEdits), false), "{id}");
        match m.params.get("region") {
            Some(ParamSpec::Region(r)) => assert_eq!((r.input, r.min_window_px, r.max_aspect), (RegionInput::Box, Some(256), Some(6.0)), "{id}"),
            other => panic!("{id}: {other:?}"),
        }
        assert_eq!(m.preserves_unmasked, Some(PreservesUnmasked::Exact), "{id}");
        assert_eq!(m.extra_allowlist, ["enable_copyright_detection"], "{id}");
        assert!(m.docs_url.as_deref().is_some_and(|u| u.ends_with(&format!("precise-edit/{model}"))), "{id}");
        for (quality, usd) in [("very_low", 0.008), ("low", 0.03), ("medium", 0.06), ("high", 0.22)] {
            let got = quote_with_roles(&reg, &id, serde_json::json!({ "quality": quality }), &["init"]);
            assert!((got - usd).abs() < 1e-9, "{id} {quality}: {got} (want {usd})");
        }
    }
}

/// OpenAI reads a mask's transparency, the other way round from a white mask.
/// @see <https://developers.openai.com/api/docs/guides/image-generation.md> (2026-10-30)
#[test]
fn openai_image_edits_read_a_transparent_mask() {
    use litegen::capabilities::MaskConvention;
    let reg = registry();
    for id in ["openai/gpt-image-2", "openai/gpt-image-2.5-sunburst", "openai/gpt-image-2.5-flare"] {
        let o = reg.get(id).unwrap_or_else(|| panic!("{id} is a carried row"));
        assert_eq!(o.ref_inputs.as_ref().unwrap().roles["mask"].convention, Some(MaskConvention::TransparentEdits), "{id}");
    }
}

// ─── Multiview (PixelGenie 3D doc §3E) ──────────────────────────────────────

/// @see <https://developers.tripo3d.ai/en/docs/generation-image-to-multiview>
/// (2026-10-30): one field, `input`; the result "contains URLs for available
/// views, such as front_view_url, left_view_url, back_view_url and
/// right_view_url". Price: "Image to Multiview" 10 credits, "1 credit = $0.01
/// USD".
#[test]
fn tripo_multiview_offers_the_four_views_tripo_returns_from_one_image() {
    use litegen::capabilities::{ModelTask, ParamSpec};
    let reg = registry();
    let m = reg.get("tripo/multiview").expect("the row");
    assert_eq!(m.task, ModelTask::Multiview);
    match m.params.get("views") {
        Some(ParamSpec::StringArray(v)) => {
            assert_eq!(v.enum_values, ["front", "left", "back", "right"]);
            assert_eq!(v.default, ["front", "left", "back", "right"]);
        }
        other => panic!("{other:?}"),
    }
    let refs = m.ref_inputs.as_ref().unwrap();
    assert_eq!((refs.max_total, refs.roles["init"].required), (1, true));
    assert_eq!(m.prompt.max_length, Some(0), "the endpoint has no prompt field");
    assert!((m.pricing.base_cost_usd - 0.10).abs() < 1e-9);
}

/// Every multiview-to-3D vendor needs the front view, and one that reads its
/// views by position declares that order: fal's Tripo H3.1 takes `image_urls`
/// "2 to 4 … Order: [front, left, back, right]. Front view is required."
/// (<https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=tripo3d/h3.1/multiview-to-3d>,
/// 2026-10-30).
#[test]
fn every_multiview_to_3d_model_takes_a_front_view_and_names_any_positional_order() {
    let reg = registry();
    for m in model3d_models(&reg).into_iter().filter(|m| m.capabilities.multiview_to_3d) {
        let refs = m.ref_inputs.as_ref().unwrap();
        assert!(refs.roles.contains_key("view-front"), "{}: every vendor needs the front", m.id);
        if let Some(first) = refs.view_order.first() {
            assert_eq!(first, "front", "{}", m.id);
        }
    }
    let tripo = reg.get("fal/tripo-h3.1-multiview").expect("the row");
    let refs = tripo.ref_inputs.as_ref().unwrap();
    assert_eq!(refs.view_order, ["front", "left", "back", "right"]);
    assert!(refs.roles["view-front"].required && refs.roles["view-left"].required, "two images at least, read as front and left");
    assert!(!refs.roles.contains_key("init"), "multiview only");
}

// ─── Request-time checks (PixelGenie L13) ──────────────────────────────────

/// @see <https://developers.openai.com/api/docs/guides/image-generation>
/// ("GPT Image 2 settings"): both edges divisible by 16, neither above 3840,
/// 655,360–8,294,400 total pixels, and a long-to-short ratio of at most 3:1.
/// The size spec carries every limit, so a size OpenAI cannot make is
/// refused before billing instead of being snapped.
#[test]
fn gpt_image_sizes_carry_every_openai_limit() {
    use litegen::capabilities::{ParamSpec, SizeSpec};
    let reg = registry();
    let rows: Vec<_> = reg.all().filter(|m| m.id.starts_with("openai/gpt-image-2")).collect();
    assert!(!rows.is_empty());
    for m in rows {
        match m.params.get("size") {
            Some(ParamSpec::Size(SizeSpec::Freeform(f))) => assert_eq!(
                (f.multiple_of, f.max_width, f.max_height, f.min_pixels, f.max_pixels, f.max_aspect),
                (Some(16), 3840, 3840, Some(655_360), Some(8_294_400), Some(3.0)),
                "{}",
                m.id
            ),
            other => panic!("{}: {other:?}", m.id),
        }
    }
}

// ─── Prices that match the bill (PixelGenie 3D doc §3G, L14) ────────────────

/// A row's base price is what its own rules charge for its default request —
/// every param at its default, one clip on an animate model, keyframes 0 s and
/// 5 s on a model that needs keyframes, a 5 s source at 854×480 on a video
/// operation — so the listing's `base_cost_usd` stays the vendor's price for the
/// request a caller gets by sending nothing extra.
#[test]
fn every_base_price_is_what_the_rules_charge_for_the_default_request() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    let reg = registry();
    let mut priced = 0;
    for m in reg.all().filter(|m| !m.pricing.variable_pricing.is_empty()) {
        priced += 1;
        let mut req = serde_json::json!({ "model": m.id, "prompt": "x" });
        if m.params.contains_key("animations") {
            req["animations"] = serde_json::json!([{ "name": "a" }]);
        }
        // Only where a request needs them: a row that takes them beside text (xAI's 1.5, which
        // bills each image) is priced for a request that sends none.
        if m.ref_inputs.as_ref().and_then(|r| r.roles.get("keyframe")).is_some_and(|k| k.required) {
            req["reference_images"] = serde_json::json!([
                { "type": "url", "value": "https://x/a.png", "role": "keyframe", "time_s": 0.0 },
                { "type": "url", "value": "https://x/b.png", "role": "keyframe", "time_s": 5.0 },
            ]);
        }
        // A model with no length of its own to ask for has 5 s by default, as long as the source here.
        if m.params.contains_key("source_video") {
            req["source"] = serde_json::json!({ "duration_s": 5.0, "width": 854, "height": 480 });
        }
        let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
        let price = unit_price_usd(m, &PriceFacts::new(m, &base, &req));
        assert!(
            (price - m.pricing.base_cost_usd).abs() < 1e-6,
            "{}: base_cost_usd {} but its rules charge {price} for the default request",
            m.id,
            m.pricing.base_cost_usd
        );
    }
    assert!(priced > 0);
}

/// What an operation on a clip of this length and size costs, from the extras
/// the generation makes of the request: what the quote says and what is charged.
fn clip_price(reg: &CapabilityRegistry, id: &str, (seconds, width, height): (f64, u32, u32), asked: serde_json::Value) -> f64 {
    use litegen::api::middleware::validator::{validate_video, video_extras};
    use litegen::capabilities::pricing::request_price_usd;
    let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
    let mut req = serde_json::json!({ "model": id, "prompt": "x", "strict": true, "source_video": { "type": "url", "value": "https://cdn.example/clip.mp4", "format": "mp4" } });
    req.as_object_mut().unwrap().extend(asked.as_object().expect("fields").clone());
    let valid = validate_video(m, serde_json::from_value(req).unwrap()).unwrap_or_else(|e| panic!("{id} {asked}: {e:?}"));
    let source = litegen::providers::VideoSource {
        bytes: Default::default(),
        content_type: "video/mp4".into(),
        duration_s: seconds,
        fps: None,
        width: Some(width),
        height: Some(height),
    };
    let extras = video_extras(m, &valid.request, Some(source));
    request_price_usd(m, &valid.request.base, &serde_json::to_value(&extras).unwrap())
}

/// The edits and extensions vendors bill by the clip they are given, each held
/// to the example its own price page works out, and to its rate at another
/// length and tier. Read 2026-12-23.
/// @see <https://fal.ai/models/{endpoint}/llms.txt> — each fal row's endpoint is its `docs_url`
/// @see <https://docs.grok.com/developers/models/grok-imagine-video>
/// @see <https://www.alibabacloud.com/help/en/model-studio/model-pricing>
/// @see <https://docs.bfl.ml/flux_tools/flux_video_edit.md>
/// @see <https://docs.ltx.io/pricing.md> (2026-12-27)
#[test]
fn an_operation_billed_by_its_clip_costs_what_the_vendors_example_says() {
    use litegen::capabilities::pricing::priced_by_source;
    use serde_json::json;
    let reg = registry();
    const SD: (u32, u32) = (854, 480);
    const HD: (u32, u32) = (1280, 720);
    let mut seen = std::collections::BTreeSet::new();
    for (id, seconds, (w, h), asked, usd) in [
        ("fal/flux-3-edit-video", 10.0, HD, json!({}), 0.30),
        ("fal/flux-3-edit-video", 2.5, HD, json!({}), 0.075),
        // Input plus output, as long as each other.
        ("fal/kling-v4-edit-video", 5.0, HD, json!({}), 1.41),
        ("fal/kling-v4-edit-video", 10.0, HD, json!({ "resolution": "720p" }), 1.88),
        ("fal/kling-v4-edit-video", 30.0, HD, json!({ "resolution": "4k" }), 19.74),
        ("fal/kling-v4-edit-video", 10.0, HD, json!({ "extra": { "hdr": true } }), 3.29),
        ("fal/kling-v4-edit-video", 10.0, HD, json!({ "resolution": "4k", "extra": { "hdr": true } }), 7.36),
        ("fal/kling-v4-flash-edit-video", 10.0, HD, json!({}), 1.26),
        // "For example, a 5s video will cost $0.63", "$0.84.", "$2.10."
        ("fal/kling-o3-standard-edit-video", 5.0, HD, json!({}), 0.63),
        ("fal/kling-o3-pro-edit-video", 5.0, HD, json!({}), 0.84),
        ("fal/kling-o3-4k-edit-video", 5.0, HD, json!({}), 2.10),
        // "A 10-second 1080p clip costs $1.50, while the same clip at 360p costs $0.30."
        ("fal/gemini-omni-flash-1.1-edit-video", 10.0, HD, json!({ "resolution": "1080p" }), 1.50),
        ("fal/gemini-omni-flash-1.1-edit-video", 10.0, HD, json!({ "resolution": "360p" }), 0.30),
        ("fal/gemini-omni-flash-1.1-edit-video", 10.0, HD, json!({ "resolution": "4k" }), 3.00),
        // "a 10-second clip at 720p costs about $0.82, or about $1.23 at 1080p", and the tokens of the clip.
        ("fal/gemini-omni-flash-1.2-edit-video", 10.0, HD, json!({}), 0.823),
        ("fal/gemini-omni-flash-1.2-edit-video", 10.0, HD, json!({ "resolution": "1080p" }), 1.233),
        // "A 10-second source producing a 10-second edit costs $4.00 at 1080p"
        ("fal/happy-wan-edit-video", 10.0, HD, json!({}), 4.00),
        ("fal/happy-wan-edit-video", 10.0, HD, json!({ "resolution": "480p" }), 1.00),
        // "Extending a 10-second source by 5 seconds costs $3.00 at 1080p"
        ("fal/happy-wan-extend-video", 10.0, HD, json!({ "duration_seconds": 5 }), 3.00),
        ("fal/happy-wan-extend-video", 10.0, HD, json!({ "duration_seconds": 5, "resolution": "480p" }), 0.75),
        ("fal/happy-wan-extend-video", 10.0, HD, json!({ "duration_seconds": 5, "resolution": "720p" }), 1.50),
        // "Editing a 5-second source into a 5-second output … costs $4.10 at 4K or $4.50 at 4K HDR."
        ("fal/happy-wan-prime-edit-video", 5.0, HD, json!({ "resolution": "4k" }), 4.10),
        ("fal/happy-wan-prime-edit-video", 5.0, HD, json!({ "resolution": "4k", "extra": { "hdr": true } }), 4.50),
        ("fal/happy-wan-prime-edit-video", 5.0, HD, json!({ "resolution": "480p" }), 0.544),
        ("fal/happy-wan-prime-edit-video", 5.0, HD, json!({ "resolution": "720p" }), 1.12),
        // "Extending a 10-second source by 5 seconds … costs $5.65 at 4K or $6.05 at 4K HDR."
        ("fal/happy-wan-prime-extend-video", 10.0, HD, json!({ "duration_seconds": 5, "resolution": "4k" }), 5.65),
        ("fal/happy-wan-prime-extend-video", 10.0, HD, json!({ "duration_seconds": 5, "resolution": "4k", "extra": { "hdr": true } }), 6.05),
        ("fal/happy-wan-prime-extend-video", 10.0, HD, json!({ "duration_seconds": 5, "resolution": "480p" }), 0.748),
        ("fal/happy-wan-prime-extend-video", 10.0, HD, json!({ "duration_seconds": 5, "resolution": "720p" }), 1.54),
        ("fal/happy-wan-prime-extend-video", 10.0, HD, json!({ "duration_seconds": 5 }), 3.08),
        // "$0.28/second ($0.14 per input second and $0.14 per output second)", "$0.56/second" at 1080p
        ("fal/happy-horse-edit-video", 10.0, HD, json!({ "resolution": "720p" }), 2.80),
        ("fal/happy-horse-edit-video", 10.0, HD, json!({}), 5.60),
        // "a 6-second 480p video from a 6-second input costs $0.36"
        ("fal/grok-imagine-edit-video", 6.0, HD, json!({}), 0.36),
        ("fal/grok-imagine-edit-video", 6.0, SD, json!({ "resolution": "720p" }), 0.48),
        ("fal/grok-imagine-extend-video", 6.0, SD, json!({}), 0.36),
        ("fal/grok-imagine-extend-video", 6.0, HD, json!({ "duration_seconds": 10 }), 0.76),
        // "continuing a 5-second input video with a 5-second new clip will cost $0.80"; 30 s of a longer one are read.
        ("fal/muse-video-2-extend-video", 5.0, HD, json!({}), 0.80),
        ("fal/muse-video-2-extend-video", 30.0, HD, json!({ "duration_seconds": 10 }), 3.20),
        ("fal/muse-video-2-extend-video", 90.0, HD, json!({ "duration_seconds": 10 }), 3.20),
        ("fal/muse-video-2-edit-video", 5.0, HD, json!({}), 0.80),
        ("fal/muse-video-2-edit-video", 12.5, HD, json!({ "duration_seconds": 12 }), 1.96),
        // "A 5s source will cost $0.30 for 540p, $0.60 for 720p and $1.80 for 1080p. A 10s source … $3.60 at 1080p."
        ("fal/luma-ray-3.2-reframe-video", 5.0, HD, json!({ "aspect_ratio": "9:16" }), 0.30),
        ("fal/luma-ray-3.2-reframe-video", 5.0, HD, json!({ "aspect_ratio": "9:16", "resolution": "720p" }), 0.60),
        ("fal/luma-ray-3.2-reframe-video", 10.0, HD, json!({ "aspect_ratio": "9:16", "resolution": "1080p" }), 3.60),
        ("fal/luma-ray-3.2-reframe-video", 4.2, HD, json!({ "aspect_ratio": "9:16" }), 0.30),
        ("fal/bria-erase-video", 5.0, HD, json!({}), 0.70),
        // "Pricing is based on the duration of the input video", however short the window: "$0.10" a second.
        ("fal/ltx-2.3-retake-video", 10.0, HD, json!({ "time_range": { "start_s": 2, "end_s": 5 } }), 1.00),
        ("fal/ltx-2.3-retake-video", 4.5, HD, json!({ "time_range": { "start_s": 0, "end_s": 4.5 }, "replace": "audio" }), 0.45),
        // Each second at the source's own size, 480p or up to 720p, and $0.01 a second given.
        ("xai/grok-imagine-edit-video", 6.0, SD, json!({}), 0.36),
        ("xai/grok-imagine-edit-video", 6.0, (480, 854), json!({}), 0.36),
        ("xai/grok-imagine-edit-video", 6.0, HD, json!({}), 0.48),
        ("xai/grok-imagine-edit-video", 6.0, (1920, 1080), json!({}), 0.48),
        ("xai/grok-imagine-extend-video", 6.0, SD, json!({}), 0.36),
        ("xai/grok-imagine-extend-video", 15.0, HD, json!({ "duration_seconds": 10 }), 0.85),
        // Alibaba's list, which fal's prices are.
        ("alibaba/happywan-edit-video", 10.0, HD, json!({}), 4.00),
        ("alibaba/happywan-edit-video", 10.0, HD, json!({ "resolution": "720P" }), 2.00),
        ("alibaba/happywan-extend-video", 10.0, HD, json!({ "duration_seconds": 5 }), 3.00),
        ("alibaba/happywan-extend-video", 10.0, HD, json!({ "duration_seconds": 5, "resolution": "480P", "direction": "backward" }), 0.75),
        ("alibaba/happywan-prime-edit-video", 5.0, HD, json!({ "resolution": "4K" }), 4.10),
        ("alibaba/happywan-prime-edit-video", 5.0, HD, json!({ "resolution": "4K", "extra": { "dynamic_range": "hdr" } }), 4.50),
        ("alibaba/happywan-prime-extend-video", 10.0, HD, json!({ "duration_seconds": 5, "resolution": "4K" }), 5.65),
        ("alibaba/happywan-prime-extend-video", 10.0, HD, json!({ "duration_seconds": 5, "resolution": "4K", "extra": { "dynamic_range": "hdr" } }), 6.05),
        ("bfl/flux-3-edit-video", 10.0, HD, json!({}), 0.30),
    ] {
        let got = clip_price(&reg, id, (seconds, w, h), asked.clone());
        assert!((got - usd).abs() < 1e-6, "{id}, {seconds} s at {w}×{h}, {asked}: {got} (want {usd})");
        assert!(priced_by_source(reg.get(id).unwrap()), "{id}: its quote reads the clip");
        seen.insert(id);
    }
    // Every row whose price follows its clip is held to a vendor's example, and no other reads the clip to be quoted.
    let follows: std::collections::BTreeSet<&str> = reg.all().filter(|m| m.provider != "mock" && priced_by_source(m)).map(|m| m.id.as_str()).collect();
    assert_eq!(seen, follows);
}

/// What each of those takes and answers, from the same pages and fal's schemas:
/// the clip's containers and seconds, whether an extension holds the source, the
/// seconds it may add, how many reference images go with it, and its longest
/// prompt.
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=kling/v4/video-to-video/edit> (2026-12-23) — "Min duration: 3.0s, Max duration: 30.05s", 0.05 s of which litegen gives every row
/// @see <https://docs.grok.com/developers/model-capabilities/video/editing.md> (2026-12-23) — "Up to **8.7 seconds**"
/// @see <https://docs.grok.com/developers/model-capabilities/video/extension.md> (2026-12-23) — "**2–15 seconds**", "**2–10 seconds**; default 6"
/// @see <https://www.alibabacloud.com/help/en/model-studio/happywan-video-generation-api-reference> (2026-12-23) — "[2, 45] seconds per clip"
/// @see <https://docs.bfl.ml/flux_tools/flux_video_edit.md> (2026-12-23) — "up to 15 seconds and 50 MiB"
#[test]
fn an_operation_billed_by_its_clip_takes_what_the_vendor_takes() {
    use litegen::capabilities::ExtendOutput::{self, Added, Full};
    use litegen::capabilities::ModelTask;
    let reg = registry();
    let (mp4, both): (&[&str], &[&str]) = (&["mp4"], &["mp4", "mov"]);
    // A row: its containers, its shortest and longest source, on an extension its answer with the least, most and
    // default seconds added, its reference images, and its longest prompt.
    type Extends = Option<(ExtendOutput, i64, i64, i64)>;
    type Clip<'a> = (&'a str, &'a [&'a str], Option<f64>, Option<f64>, Extends, u32, Option<usize>);
    let rows: [Clip; 26] = [
        ("fal/flux-3-edit-video", mp4, None, Some(15.0), None, 0, Some(4096)),
        ("fal/kling-v4-edit-video", mp4, Some(3.0), Some(30.0), None, 10, Some(26000)),
        ("fal/kling-v4-flash-edit-video", mp4, Some(3.0), Some(20.0), None, 10, Some(26000)),
        ("fal/kling-o3-standard-edit-video", both, Some(3.0), Some(15.0), None, 4, Some(2500)),
        ("fal/kling-o3-pro-edit-video", both, Some(3.0), Some(15.0), None, 4, Some(2500)),
        ("fal/kling-o3-4k-edit-video", both, Some(3.0), Some(15.0), None, 4, Some(2500)),
        ("fal/gemini-omni-flash-1.1-edit-video", mp4, None, Some(15.0), None, 0, Some(20000)),
        ("fal/gemini-omni-flash-1.2-edit-video", mp4, None, Some(15.0), None, 0, Some(20000)),
        ("fal/happy-wan-edit-video", both, Some(2.0), Some(45.0), None, 50, Some(25000)),
        ("fal/happy-wan-extend-video", both, Some(2.0), Some(45.0), Some((Added, 2, 45, 5)), 0, Some(25000)),
        ("fal/happy-wan-prime-edit-video", both, Some(2.0), Some(45.0), None, 50, Some(25000)),
        ("fal/happy-wan-prime-extend-video", both, Some(2.0), Some(45.0), Some((Added, 2, 45, 5)), 0, Some(25000)),
        ("fal/happy-horse-edit-video", both, Some(3.0), Some(15.0), None, 5, Some(2500)),
        ("fal/grok-imagine-edit-video", mp4, None, Some(8.0), None, 0, Some(4096)),
        ("fal/grok-imagine-extend-video", mp4, Some(2.0), Some(15.0), Some((Full, 2, 10, 6)), 0, Some(4096)),
        ("fal/muse-video-2-extend-video", mp4, Some(4.0), None, Some((Added, 4, 30, 5)), 20, Some(32000)),
        ("fal/muse-video-2-edit-video", mp4, Some(4.0), Some(30.0), None, 20, Some(32000)),
        ("fal/luma-ray-3.2-reframe-video", mp4, None, Some(10.0), None, 0, Some(6000)),
        ("fal/bria-erase-video", both, None, Some(5.0), None, 0, None),
        ("xai/grok-imagine-edit-video", mp4, None, Some(8.7), None, 0, None),
        ("xai/grok-imagine-extend-video", mp4, Some(2.0), Some(15.0), Some((Full, 2, 10, 6)), 0, None),
        ("alibaba/happywan-edit-video", both, Some(2.0), Some(45.0), None, 50, Some(25000)),
        ("alibaba/happywan-extend-video", both, Some(2.0), Some(45.0), Some((Added, 2, 45, 5)), 0, Some(24950)),
        ("alibaba/happywan-prime-edit-video", both, Some(2.0), Some(45.0), None, 50, Some(25000)),
        ("alibaba/happywan-prime-extend-video", both, Some(2.0), Some(45.0), Some((Added, 2, 45, 5)), 0, Some(24950)),
        ("bfl/flux-3-edit-video", mp4, Some(0.71), Some(15.0), None, 0, Some(4096)),
    ];
    for (id, formats, shortest, longest, extends, images, prompt) in rows {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(m.docs_url.as_deref().is_some_and(|d| d.starts_with("https://")), "{id}");
        let Some(ParamSpec::SourceVideo(clip)) = m.params.get("source_video") else { panic!("{id} takes no clip") };
        assert_eq!(
            (clip.formats.as_slice(), clip.min_duration_s, clip.max_duration_s, clip.own_generations_only),
            (formats.iter().map(|f| f.to_string()).collect::<Vec<_>>().as_slice(), shortest, longest, false),
            "{id}"
        );
        assert_eq!(m.prompt.max_length, prompt, "{id}");
        assert!(m.prompt.required, "{id}");
        let taken = m.ref_inputs.as_ref().map_or(0, |r| {
            assert_eq!((r.roles.len(), r.max_total, r.default_role.as_deref()), (1, images, Some("reference")), "{id}");
            r.roles["reference"].max_count
        });
        assert_eq!(taken, images, "{id}");
        let length = match m.params.get("duration_seconds") {
            Some(ParamSpec::Int(d)) => Some((d.min.unwrap(), d.max.unwrap(), d.default.unwrap())),
            None => None,
            other => panic!("{id}: {other:?}"),
        };
        match extends {
            Some((output, min, max, default)) => {
                assert_eq!((m.task, clip.extend_output, length), (ModelTask::Extend, Some(output), Some((min, max, default))), "{id}");
            }
            None => {
                assert_eq!((m.task, clip.extend_output), (ModelTask::VideoEdit, None), "{id}");
                // Muse's edit alone is asked for a length; the rest keep the source's.
                assert_eq!(length, (id == "fal/muse-video-2-edit-video").then_some((4, 30, 5)), "{id}");
            }
        }
    }
}

/// LTX-2.3's retake makes a window of a clip again, its picture, its sound or
/// both, and hands back the whole clip.
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/ltx-2.3/retake-video> (2026-12-27) —
///   `duration` 2 to 20, `retake_mode`, `prompt` 1 to 5000 characters, required
/// @see <https://docs.ltx.io/api-documentation/api-reference/async-video-generation/submit-retake.md> (2026-12-27) —
///   "Minimum frame count: 73 (around 3 seconds at 24fps)"
/// @see <https://docs.ltx.io/input-formats.md> (2026-12-27) — "Video input is capped at 32 MB on most endpoints.", its
///   retake being none of those that "accept more"
#[test]
fn fal_ltx_retake_takes_a_window_and_the_track_to_make_again() {
    use litegen::capabilities::ModelTask;
    use serde_json::json;
    let reg = registry();
    let m = reg.get("fal/ltx-2.3-retake-video").expect("fal/ltx-2.3-retake-video");
    assert_eq!((m.task, m.prompt.required, m.prompt.max_length), (ModelTask::Retake, true, Some(5000)));
    let Some(ParamSpec::SourceVideo(clip)) = m.params.get("source_video") else { panic!("it takes no clip") };
    assert_eq!((clip.formats.as_slice(), clip.max_duration_s, clip.max_bytes), (&["mp4".to_string(), "mov".to_string()][..], None, Some(32_000_000)));
    let shortest = clip.min_duration_s.unwrap();
    assert!(shortest * 24.0 > 72.9 && shortest * 24.0 < 73.0, "73 frames at 24 a second: {shortest} s");
    let window = serde_json::to_value(&m.params["time_range"]).unwrap();
    assert_eq!((&window["min_window_s"], &window["max_window_s"], &window["whole_seconds"]), (&json!(2.0), &json!(20.0), &json!(false)));
    assert_eq!((enum_values(&reg, &m.id, "replace"), m.string_default("replace")), (vec!["both".to_string(), "video".into(), "audio".into()], Some("both")));
}

// ─── Timed keyframes (PixelGenie 3D doc §5) ────────────────────────────────

/// @see <https://docs.platform.pixverse.ai/multi-transition-video-43051215e0.md>
/// (2026-12-23): "Ordered keyframes, 2-7 images" of { img_id, duration
/// (integer), prompt }, "at most 30 seconds" in all; model v3.5 | v4 | v4.5 |
/// v5, and the capability map supports it on V5 alone. Price: 5 s at
/// 360p/540p "45 Credits", US$0.200 ("total Credits ÷ 225").
#[test]
fn pixverse_multi_transition_takes_two_or_more_whole_second_keyframes() {
    use litegen::capabilities::KeyframeTiming;
    let reg = registry();
    let m = reg.get("pixverse/v5-multi-transition").expect("the row");
    let refs = m.ref_inputs.as_ref().unwrap();
    let k = &refs.roles["keyframe"];
    // "maxItems: 7" since 2026-12 (none was documented before, and 31 were taken).
    assert_eq!((k.required, k.min_count, k.max_count, refs.max_total), (true, 2, 7, 7));
    assert_eq!((k.timing, k.time_step_s, k.max_time_s), (Some(KeyframeTiming::Any), Some(1.0), Some(30.0)), "integer durations");
    assert_eq!(refs.roles.len(), 1, "keyframes only");
    assert!(!m.params.contains_key("duration_seconds"), "the keyframes make the clip");
    assert!((m.pricing.base_cost_usd - 0.20).abs() < 1e-9);
}

// ─── References for URL-only vendors (PixelGenie L4) ────────────────────────

/// @see <https://docs.lumalabs.ai/docs/image-generation.md> (2026-10-30): "You
/// should upload and use your own cdn image urls, currently this is the only
/// way to pass an image". fal documents data: URIs as file inputs
/// (<https://fal.ai/docs/documentation/model-apis/fal-cdn>), Runway takes them
/// "in any field where a URL is accepted", Vidu and Replicate take them too.
/// TokenHub's MAGI takes links alone ("参考素材使用公网 HTTPS URL 传入",
/// <https://cloud.tencent.com/document/product/1823/142075>, 2026-12-23), and so
/// does PolyGen's one image field, `image_url`
/// (<https://cloud.tencent.com/document/product/1823/141535>, 2026-12-23).
/// TBC's Mischief 2 on fal takes an "http(s) URL of the condition image"
/// (<https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=tbc/mischief/mischief-2/image-to-video>, 2026-12-23).
/// Alibaba's own models take Base64, but not the ones it resells: PixVerse "It must be a publicly
/// accessible URL", Vidu "It must be a URL accessible from the public network"
/// (<https://www.alibabacloud.com/help/en/model-studio/pixverse-image-to-video-api-reference>,
/// `…/vidu-image-to-video-api-reference`, 2026-12-23).
#[test]
fn only_vendors_that_refuse_data_uris_get_published_references() {
    let reg = registry();
    for m in reg.all() {
        let Some(refs) = &m.ref_inputs else { continue };
        let refuses = m.provider == "luma"
            || m.id.starts_with("alibaba/pixverse-")
            || m.id.starts_with("alibaba/vidu")
            || [
                "mock/url-only-image",
                "tokenhub/magi-video-v2",
                "tokenhub/hy-3d-polygen-image-3.0",
                "tokenhub/hy-3d-polygen-flash-image-3.0",
                "fal/mischief-2",
            ]
            .contains(&m.id.as_str());
        assert_eq!(!refs.data_uri, refuses, "{}: data_uri", m.id);
    }
}

// ─── Segmentation (PixelGenie L7) ───────────────────────────────────────────

/// fal's SAM 3 and SAM 3.1 take a text `prompt`, `point_prompts` and
/// `box_prompts`, and return at most `max_masks` "1 to 32" masks
/// (<https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/sam-3/image>,
/// `…=fal-ai/sam-3-1/image`, 2026-10-30). Price: "$0.005 per request" and
/// "$0.01 per request" (`/llms.txt`, 2026-10-30).
#[test]
fn fal_sam_rows_take_all_three_prompt_types_and_at_most_32_masks() {
    use litegen::capabilities::{MediaType, ModelTask, ParamSpec, SegmentationPromptType as T};
    let reg = registry();
    for (id, price) in [("fal/sam-3", 0.005), ("fal/sam-3.1", 0.01)] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id}"));
        assert_eq!((m.media_type, m.task), (MediaType::Image, ModelTask::Segment), "{id}");
        match m.params.get("prompts") {
            Some(ParamSpec::SegmentationPrompts(p)) => {
                assert_eq!(p.types, [T::Point, T::Box, T::Text], "{id}");
                assert_eq!(p.max_masks, 32, "{id}");
            }
            other => panic!("{id}: {other:?}"),
        }
        assert!((m.pricing.base_cost_usd - price).abs() < 1e-9, "{id}");
        assert!(m.pricing.variable_pricing.is_empty(), "{id}: one price per request");
        assert!(m.docs_url.as_deref().is_some_and(|u| u.contains(&id.replace("fal/", "fal-ai/").replace("3.1", "3-1"))), "{id}");
    }
}

// ─── Background removal (PixelGenie L8) ─────────────────────────────────────

/// Each matting row restates its vendor's price and container choice:
/// Bria RMBG 2.0 "$0.018 per image without a prompt" and BiRefNet v2 "$0 per
/// compute seconds" (fal `llms.txt`, 2026-10-30; output_format webp | png |
/// gif); Recraft "Remove background … $0.01", image_format webp | png
/// (endpoints.md, remove-background.md).
#[test]
fn background_removal_rows_restate_their_vendors_prices_and_containers() {
    use litegen::capabilities::ParamSpec;
    let reg = registry();
    for (id, price, formats) in [
        ("fal/bria-rmbg-2", 0.018, None),
        // "Your request will cost $0.018 per image" (bria/rmbg-3) and "$0.01 per image", output_format webp |
        // png (recraft/remove-background): fal's llms.txt pages, 2026-12-23.
        ("fal/bria-rmbg-3", 0.018, None),
        ("fal/recraft-remove-background", 0.01, Some(["png", "webp"])),
        ("fal/birefnet-v2", 0.0, Some(["png", "webp"])),
        ("recraft/remove-background", 0.01, Some(["png", "webp"])),
        // "Remove the background from an image and return the foreground as a
        // transparent PNG."; "Remove the background from an image." 10000 US$ micros.
        ("ideogram/remove-background", 0.01, None),
        // "producing a transparent PNG"; "256×256: $0.00593", the largest listed
        // (pixellab.ai/pixellab-api, 2026-12-23).
        ("pixellab/remove-background", 0.00593, None),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id}"));
        assert!(m.capabilities.background_removal, "{id}");
        assert!((m.pricing.base_cost_usd - price).abs() < 1e-9, "{id}");
        let offered = match m.params.get("output_format") {
            Some(ParamSpec::String(f)) => Some(f.enum_values.clone()),
            _ => None,
        };
        assert_eq!(offered, formats.map(|f| f.map(String::from).to_vec()), "{id}");
        assert!(m.docs_url.is_some(), "{id}");
    }
    // Bria's prompt is billed $0.03 instead of $0.018, so the row takes none.
    assert_eq!(reg.get("fal/bria-rmbg-2").unwrap().prompt.max_length, Some(0));
}

// ─── Per-box prompts (PixelGenie 3D doc §4, P2) ─────────────────────────────

/// Recraft's text layout is "supported by Recraft V3 and Recraft V3 Vector
/// models only", one word per element (endpoints.md, 2026-10-30).
#[test]
fn recraft_v3_lays_out_single_words() {
    use litegen::capabilities::{LayoutKind, ParamSpec};
    let reg = registry();
    for m in reg.for_provider("recraft") {
        let takes = matches!(m.params.get("layout"), Some(ParamSpec::Layout(_)));
        assert_eq!(takes, ["recraft/recraftv3", "recraft/recraftv3_vector"].contains(&m.id.as_str()), "{}", m.id);
        if let Some(ParamSpec::Layout(l)) = m.params.get("layout") {
            assert_eq!((l.kinds.as_slice(), l.single_word_text), ([LayoutKind::Text].as_slice(), true), "{}", m.id);
            assert!(!m.extra_allowlist.iter().any(|k| k == "text_layout"), "{}: litegen owns text_layout", m.id);
        }
    }
}

// ─── Background swap (PixelGenie 3D doc §4, P2) ─────────────────────────────

/// Recraft's Replace Background: "$0.04 / $0.08 per image, raster / vector";
/// prompt "Up to 1,000 characters"; image_format webp | png
/// (tools/background.md, 2026-10-30).
#[test]
fn recraft_replace_background_is_a_background_swap_at_the_raster_price() {
    use litegen::capabilities::{ModelTask, ParamSpec};
    let reg = registry();
    let m = reg.get("recraft/replace-background").expect("the row");
    assert_eq!(m.task, ModelTask::BackgroundSwap);
    assert_eq!((m.prompt.required, m.prompt.max_length), (true, Some(1000)));
    match m.params.get("output_format") {
        Some(ParamSpec::String(f)) => assert_eq!(f.enum_values, ["png", "webp"]),
        other => panic!("{other:?}"),
    }
    assert!((m.pricing.base_cost_usd - 0.04).abs() < 1e-9);
}

// ─── Native pixel art (PixelGenie L16) ──────────────────────────────────────

/// PixelLab's pixflux: `image_size` "minimum": 16, "maximum": 400 a side;
/// `color_image` the "Forced color palette"
/// (<https://api.pixellab.ai/v2/openapi.json>, 2026-10-30). Recraft's
/// `controls.colors` is "An array of preferable colors", "at most 10"
/// (endpoints.md): a hint on every generation row.
#[test]
fn pixflux_forces_its_palette_at_native_size_and_recraft_takes_one_as_a_hint() {
    use litegen::capabilities::{ParamSpec, SizeSpec};
    let reg = registry();
    let m = reg.get("pixellab/pixflux").expect("the row");
    assert!(m.capabilities.native_pixel_art);
    match m.params.get("size") {
        Some(ParamSpec::Size(SizeSpec::Freeform(f))) => assert_eq!((f.min_width, f.max_width, f.min_height, f.max_height), (16, 400, 16, 400)),
        other => panic!("{other:?}"),
    }
    assert!(matches!(m.params.get("palette"), Some(ParamSpec::Palette(p)) if p.forced));
    // Its image tools take no palette of their own (`controls` goes in `extra`).
    for r in reg.for_provider("recraft").filter(|r| r.capabilities.text_to_image) {
        assert!(matches!(r.params.get("palette"), Some(ParamSpec::Palette(p)) if !p.forced && p.max_colors == 10), "{}", r.id);
    }
}

/// PixelLab's operations that answer in the call, at the API page's
/// "Estimated Price* (USD)" by image size: a size between two listed ones is
/// priced as the larger, and one the quote can't see (an operation on an
/// image) as the largest. Pixen: "Minimum side 16 and maximum area 512x512",
/// "divisible by 4"; Bitforge and Inpaint "Maximum area 200x200"; pixflux
/// "Minimum area 32x32 and maximum area 400x400".
/// @see <https://www.pixellab.ai/pixellab-api> (2026-12-23)
/// @see <https://api.pixellab.ai/v2/openapi.json> (2026-12-23)
#[test]
fn pixellab_rows_are_carried_with_their_listed_prices_and_sizes() {
    use litegen::capabilities::SizeSpec;
    use serde_json::json as j;
    let reg = registry();
    let size = |id: &str| match reg.get(id).unwrap_or_else(|| panic!("{id} missing")).params.get("size") {
        Some(ParamSpec::Size(SizeSpec::Freeform(f))) => (f.min_width, f.max_width, f.multiple_of, f.min_pixels, f.max_pixels),
        other => panic!("{id} size: {other:?}"),
    };
    assert_eq!(size("pixellab/pixflux"), (16, 400, None, Some(32 * 32), None));
    assert_eq!(size("pixellab/pixen"), (16, 768, Some(4), None, Some(512 * 512)));
    assert_eq!(size("pixellab/bitforge"), (16, 200, None, None, None));
    assert_eq!(size("pixellab/image-to-pixelart"), (16, 256, None, None, None), "the largest output priced");
    for id in ["pixellab/pixflux", "pixellab/pixen", "pixellab/bitforge", "pixellab/image-to-pixelart"] {
        assert!(reg.get(id).unwrap().capabilities.native_pixel_art, "{id}");
    }
    let clear = "transparent";
    for (id, params, usd) in [
        ("pixellab/pixflux", j!({}), 0.00793),
        ("pixellab/pixflux", j!({ "size": "128x128" }), 0.00793),
        ("pixellab/pixflux", j!({ "size": "320x320" }), 0.0101),
        ("pixellab/pixflux", j!({ "size": "400x400" }), 0.0132),
        ("pixellab/pixflux", j!({ "size": "64x64", "background": clear }), 0.0084),
        ("pixellab/pixflux", j!({ "size": "128x128", "background": clear }), 0.00848),
        ("pixellab/pixen", j!({}), 0.00718),
        ("pixellab/pixen", j!({ "size": "32x32" }), 0.007),
        ("pixellab/pixen", j!({ "size": "128x128" }), 0.00793),
        ("pixellab/pixen", j!({ "size": "256x256" }), 0.0089),
        ("pixellab/pixen", j!({ "size": "512x512" }), 0.0169),
        ("pixellab/bitforge", j!({}), 0.00716),
        ("pixellab/bitforge", j!({ "size": "32x32", "background": clear }), 0.00734),
        ("pixellab/bitforge", j!({ "size": "128x128" }), 0.00797),
        ("pixellab/bitforge", j!({ "size": "200x200" }), 0.01122),
        ("pixellab/bitforge", j!({ "size": "200x200", "background": clear }), 0.01285),
        ("pixellab/inpaint", j!({}), 0.01122),
        ("pixellab/inpaint", j!({ "background": clear }), 0.01285),
        ("pixellab/image-to-pixelart", j!({ "size": "64x64" }), 0.006),
        ("pixellab/image-to-pixelart", j!({ "size": "128x96" }), 0.00666),
        ("pixellab/image-to-pixelart", j!({}), 0.01164),
    ] {
        let got = quote_with_roles(&reg, id, params.clone(), &[]);
        assert!((got - usd).abs() < 1e-9, "{id} {params}: {got} (want {usd})");
    }
}

// ─── fal audit, 2026-10-30: F13, F14, F15, F17 ─────────────────────────────

/// F14: `fal-ai/flux/schnell` takes 1-12 steps (default 4) and a guidance
/// scale of 1-20 (default 3.5); the row allowed 4 steps and no guidance.
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux/schnell> (2026-10-30)
#[test]
fn fal_flux_schnell_takes_up_to_twelve_steps_and_a_guidance_scale() {
    let reg = registry();
    let s = reg.get("fal/flux-schnell").expect("fal/flux-schnell");
    match (s.params.get("steps"), s.params.get("guidance_scale")) {
        (Some(ParamSpec::Int(steps)), Some(ParamSpec::Float(g))) => {
            assert_eq!((steps.min, steps.max, steps.default), (Some(1), Some(12), Some(4)));
            assert_eq!((g.min, g.max, g.default), (Some(1.0), Some(20.0), Some(3.5)));
        }
        other => panic!("{other:?}"),
    }
}

/// F15: each row promises its endpoint's own bounds.
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux/dev> (2026-10-30)
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/fast-sdxl> (2026-10-30)
#[test]
fn fal_image_rows_take_their_endpoints_whole_ranges() {
    let reg = registry();
    for (id, steps, guidance) in [("fal/flux-dev", (1, 50), (1.0, 20.0)), ("fal/sdxl", (1, 50), (0.0, 20.0))] {
        let s = reg.get(id).expect(id);
        match (s.params.get("steps"), s.params.get("guidance_scale")) {
            (Some(ParamSpec::Int(st)), Some(ParamSpec::Float(g))) => {
                assert_eq!((st.min, st.max), (Some(steps.0), Some(steps.1)), "{id} steps");
                assert_eq!((g.min, g.max), (Some(guidance.0), Some(guidance.1)), "{id} guidance_scale");
            }
            other => panic!("{id}: {other:?}"),
        }
    }
}

/// F13: "Your request will cost $0.04 per image (or $0.08 if you are using a
/// vector style)." The row billed a vector image at $0.04.
/// @see <https://fal.ai/models/fal-ai/recraft/v3/text-to-image/llms.txt> (2026-10-30)
#[test]
fn fal_recraft_v3_bills_a_vector_style_twice() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    let reg = registry();
    let m = reg.get("fal/recraft-v3").expect("fal/recraft-v3");
    for (style, usd) in [("vector_illustration", 0.08), ("realistic_image", 0.04), ("digital_illustration", 0.04)] {
        let req = serde_json::json!({ "model": m.id, "prompt": "x", "style": style });
        let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
        assert!((unit_price_usd(m, &PriceFacts::new(m, &base, &req)) - usd).abs() < 1e-9, "{style}");
    }
}

/// F17: every fal row names the endpoint page its fields were read from.
#[test]
fn every_fal_row_names_its_endpoint_page() {
    for m in registry().all().filter(|m| m.provider == "fal") {
        let url = m.docs_url.as_deref().unwrap_or_else(|| panic!("{} names no docs_url", m.id));
        assert!(url.starts_with("https://fal.ai/models/") && url.ends_with("/api"), "{}: {url}", m.id);
    }
}

// ─── Google / OpenAI audit, 2026-10-30: C2, C3, S5 ─────────────────────────

/// C2: "Supported `image_size` values: `1024px` (1K). (Note: 2K and 4K are
/// unsupported)." The lite row let `imageSize` through.
/// @see <https://ai.google.dev/gemini-api/docs/models/gemini-3.1-flash-lite-image> (2026-10-30)
#[test]
fn gemini_flash_lite_image_takes_no_image_size() {
    let reg = registry();
    let lite = reg.get("google/gemini-3.1-flash-lite-image").expect("lite");
    assert!(!lite.extra_allowlist.iter().any(|k| k == "imageSize"), "{:?}", lite.extra_allowlist);
    assert!(!lite.params.contains_key("resolution"), "1K only: no tier to pick");
}

/// One output tier for every image vendor (2026-11-03): `resolution`, on
/// litegen's scale (`0.5K` … `4K`, about that many thousand pixels a side),
/// wherever a vendor has tiers, never a vendor-named extra. Google's
/// imageSize: "Supported values are `512`, `1K`, `2K`, `4K`" (3.1 Flash
/// Image "adds the smaller 512px (0.5K) resolution (not supported on Gemini
/// Nano Banana 2.1)"); Kling Image 2.1 / 3.0: "1k (default) | 2k"; FLUX 3:
/// "`768sq`, `1k` (default), `1.5k`, `2k`, or `4k`", FLUX 3 Image also
/// `match_input`.
/// @see <https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta> (ImageConfig, 2026-11-03)
/// @see <https://ai.google.dev/gemini-api/docs/generate-content/image-generation> (2026-11-03)
/// @see <https://kling.ai/document-api/api/image/2-1/image-generation.md> (2026-11-03)
/// @see <https://docs.bfl.ml/api-reference/utility/generate-an-image-with-flux-3> (2026-11-03)
#[test]
fn image_tiers_are_one_resolution_param_on_one_scale() {
    let reg = registry();
    // 3K: Runway's Seedream 5.0 Lite tier of 3072-a-side sizes (2026-11-10).
    let scale = ["0.5K", "0.75K", "1K", "1.5K", "2K", "3K", "4K", "match_input"];
    for m in reg.all().filter(|m| m.media_type == litegen::capabilities::MediaType::Image) {
        for k in ["imageSize", "image_size", "resolution"] {
            assert!(!m.extra_allowlist.iter().any(|a| a == k), "{}: the tier is `resolution`, not extra.{k}", m.id);
        }
        if let Some(ParamSpec::String(s)) = m.params.get("resolution") {
            assert!(s.enum_values.iter().all(|v| scale.contains(&v.as_str())), "{}: {:?}", m.id, s.enum_values);
            // The vendor's own default: 1K on every row but TokenHub's Hy-Image-3.5
            // ("2359296（1.5K，默认）") and TokenHub's Seedream ("默认值：2K").
            let want = match m.id.as_str() {
                "tokenhub/hy-image-v3.5-preview" => "1.5K",
                id if id.starts_with("tokenhub/seedream-") => "2K",
                // Hy-Image-3.5: "4194304（2K，默认）"; Kling Image 4.0 "2k（默认）"; TokenHub's
                // MiniMax H3-Image "默认 4K" (2026-12-23).
                "tokenhub/hy-image-v3.5" | "tokenhub/kling-image-v4" => "2K",
                id if id.starts_with("tokenhub/minimax-image-h3") => "4K",
                // Runway's Seedream 5.0 Lite has no 1K tier: its `ratio`
                // enum starts at 2048:2048 (openapi.json, 2026-11-10).
                "runway/seedream5_lite" => "2K",
                // Kling Image 4.0: "`settings.resolution` | string | No | `2k`"
                // (its 8k is off litegen's scale and not offered, 2026-12-23).
                "kling/kling-v4" => "2K",
                // Its upscaler: "`2k` (the default), `4k`, or `8k`" (guides/models.md, 2026-12-23).
                "runway/nano_banana_3_upscale" => "2K",
                // Google's own: "When you omit `imageSize`, the API defaults to `"2K"`"
                // (aistudio.google.com/docs/image-generation, 2026-12-23).
                "google/gemini-nano-banana-3-upscale" => "2K",
                // "Output area level, default `4K`"
                // (platform.minimax.io image-generation-h3-generations.md, 2026-12-23).
                id if id.starts_with("minimax/MiniMax-H3-Image") => "4K",
                // Ideogram 4.6: "renders it at the default resolution, currently 2K" (a
                // remix: "keeps the source image's shape at 2K"); its Seedream 5.5:
                // "Defaults to 2K." (developer.ideogram.ai openapi v2, 2026-12-23).
                "ideogram/ideogram-4-6" | "ideogram/ideogram-4-6-remix" | "ideogram/seedream-5-5" => "2K",
                // Seedream on fal: `image_size` "default": "auto_2K", and 2048 x 2048 on 4.5; Kling 4.0
                // there: `resolution` "default": "2K" (fal.ai/api/openapi, 2026-12-23).
                id if id.starts_with("fal/seedream-") || id == "fal/kling-image-v4" => "2K",
                // fal's upscalers: Nano Banana 3's `resolution` "default": "2K", and the smaller of the two
                // tiers Topaz's factors are worked out for (2026-12-23).
                id if id == "fal/nano-banana-3-upscale" || id.starts_with("fal/topaz-upscale-") => "2K",
                // Alibaba: Qwen-Image 2.0's "default resolution is `2048*2048`" and Wan 2.7's "2K (default)".
                // Qwen-Image 2.1 and 3.0 pick a size themselves: 1K there is litegen's.
                id if id.starts_with("alibaba/qwen-image-2.0") || id.starts_with("alibaba/wan2.7-image") => "2K",
                _ => "1K",
            };
            assert_eq!(s.default.as_deref(), Some(want), "{}: the vendor's default tier", m.id);
            assert!(s.enum_values.iter().any(|v| Some(v.as_str()) == s.default.as_deref()), "{}: the default is a tier", m.id);
        }
    }
    for (id, want) in [
        ("google/gemini-3.1-flash-image", &["0.5K", "1K", "2K", "4K"][..]),
        ("google/gemini-nano-banana-2.1", &["1K", "2K", "4K"][..]),
        ("google/gemini-nano-banana-3", &["1K", "2K", "4K"][..]),
        ("google/gemini-3-pro-image", &["1K", "2K", "4K"][..]),
        ("kling/kling-v2-1", &["1K", "2K"][..]),
        ("kling/kling-v3", &["1K", "2K"][..]),
        ("kling/kling-v4", &["2K", "4K"][..]),
        ("kling/kling-v3-omni", &["1K", "2K", "4K"][..]),
        ("bfl/flux-3-image", &["0.75K", "1K", "1.5K", "2K", "4K", "match_input"][..]),
        ("bfl/flux-3-image-klein", &["0.75K", "1K", "1.5K", "2K", "4K"][..]),
        ("replicate/flux-3-image", &["0.75K", "1K", "1.5K", "2K", "4K"][..]),
        // FLUX 3.1 Image's `1k`, `2MP` ("2MP (1.5K)"), `2k` and `4k`; its other tiers (8MP, uhd …) are off the scale, and go as a size.
        ("bfl/flux-3.1-image", &["1K", "1.5K", "2K", "4K"][..]),
        ("replicate/flux-3.1-image", &["1K", "1.5K", "2K", "4K"][..]),
        ("tokenhub/hy-image-v3.5-preview", &["1K", "1.5K", "2K"][..]),
        ("tokenhub/seedream-image-v5.0-pro", &["1K", "1.5K", "2K"][..]),
    ] {
        assert_eq!(enum_values(&reg, id, "resolution"), want, "{id}");
    }
}

/// C3: every Google and OpenAI row names the vendor page its fields were
/// read from. Google's docs moved from ai.google.dev to aistudio.google.com:
/// `https://ai.google.dev/gemini-api/docs/generate-content/image-generation`
/// answers 301 to `https://aistudio.google.com/docs/image-generation?generate-content=true`.
/// @see <https://aistudio.google.com/docs/image-generation?generate-content=true> (2026-11-09)
#[test]
fn every_google_and_openai_row_names_its_docs_url() {
    for m in registry().all().filter(|m| m.provider == "google" || m.provider == "openai") {
        let url = m.docs_url.as_deref().unwrap_or_else(|| panic!("{} names no docs_url", m.id));
        let home = if m.provider == "google" { "https://aistudio.google.com/docs/" } else { "https://developers.openai.com/" };
        assert!(url.starts_with(home), "{}: {url}", m.id);
    }
}

/// GPT image edits: "You can use one or more images as a reference to
/// generate a new image" — `image` is "an array of images" (maxItems 16) —
/// and "If you provide multiple input images, the mask will be applied to
/// the first image". So the edited image (`init`) plus up to 15 `reference`
/// images, and the mask; every row took one image.
/// @see <https://developers.openai.com/api/docs/guides/image-generation.md> (2026-11-03)
#[test]
fn openai_gpt_image_rows_take_up_to_sixteen_input_images() {
    let reg = registry();
    for id in ["openai/gpt-image-2", "openai/gpt-image-2.5-sunburst", "openai/gpt-image-2.5-flare"] {
        let ri = reg.get(id).unwrap_or_else(|| panic!("{id} missing")).ref_inputs.as_ref().unwrap_or_else(|| panic!("{id} declares no ref_inputs"));
        assert_eq!(ri.roles.get("init").map(|r| r.max_count), Some(1), "{id}: one edited image");
        assert_eq!(ri.roles.get("reference").map(|r| (r.required, r.max_count)), Some((false, 15)), "{id}: up to 15 more");
        assert_eq!(ri.max_total, 17, "{id}: 16 images and a mask");
        match &ri.provider_format {
            litegen::capabilities::schema::RefProviderFormat::Multipart(m) => {
                assert_eq!(m.field_map.get("reference").map(String::as_str), Some("image"), "{id}: every image is an `image` part")
            }
            other => panic!("{id} refs go as {other:?}"),
        }
    }
}

/// S5: "The Images API `user` parameter is deprecated. Send the same
/// identifier as `safety_identifier` instead."
/// @see <https://developers.openai.com/api/docs/guides/image-generation> (2026-10-30)
#[test]
fn openai_rows_take_a_safety_identifier() {
    for m in registry().all().filter(|m| m.provider == "openai") {
        assert!(m.extra_allowlist.iter().any(|k| k == "safety_identifier"), "{}: {:?}", m.id, m.extra_allowlist);
    }
}

// ─── ByteDance / MiniMax / Vidu audit, 2026-10-30: W8, S7 ──────────────────

/// W8: Seedream answers inline (`b64_json`); `response_format: url` would have
/// litegen fetch the image server-side, so it is not a caller's knob.
#[test]
fn seedream_rows_do_not_allowlist_response_format() {
    for m in registry().all().filter(|m| m.provider == "bytedance" && m.media_type == litegen::capabilities::MediaType::Image) {
        assert!(!m.extra_allowlist.iter().any(|k| k == "response_format"), "{}: {:?}", m.id, m.extra_allowlist);
    }
}

/// S7: every ByteDance, MiniMax and Vidu row names the vendor page its fields
/// were read from.
#[test]
fn every_bytedance_minimax_and_vidu_row_names_its_docs_url() {
    for m in registry().all().filter(|m| ["bytedance", "minimax", "vidu"].contains(&m.provider.as_str())) {
        let url = m.docs_url.as_deref().unwrap_or_else(|| panic!("{} names no docs_url", m.id));
        assert!(
            ["https://docs.byteplus.com/", "https://platform.minimax.io/", "https://platform.vidu.com/"].iter().any(|p| url.starts_with(p)),
            "{}: {url}",
            m.id
        );
    }
}

// ─── Kling / PixVerse / Hunyuan / Luma audit, 2026-10-30 ───────────────────

/// P1: transition/generate's model enum is "c1 - v6 - v5.6 - v5", and the
/// capability map's "First and Last Frame" row has no v4.5 or v3.5.
/// @see <https://docs.platform.pixverse.ai/first-and-last-frame-video-43051213e0.md> (2026-10-30)
/// @see <https://docs.platform.pixverse.ai/model-capability-map-2394982m0.md> (2026-10-30)
#[test]
fn pixverse_v4_5_and_v3_5_take_no_last_frame() {
    let reg = registry();
    for id in ["pixverse/v4.5", "pixverse/v3.5"] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        let refs = m.ref_inputs.as_ref().unwrap_or_else(|| panic!("{id} takes no refs"));
        assert!(!refs.roles.contains_key("last_frame"), "{id}: {:?}", refs.roles.keys());
        assert_eq!(refs.max_total, 1, "{id}");
        assert!(!m.description.contains("transition"), "{id}: {}", m.description);
    }
}

/// P2: img/generate took prompts of at most 2048 characters (text/ and
/// transition/ 5000), and one prompt limit serves every mode. PixVerse's
/// 2026-12 pages state none for text/ or img/ (transition/ still 5000), so
/// the models it gave one for keep it; V7, which came with the new pages, has
/// none to carry.
/// @see <https://docs.platform.pixverse.ai/image-to-video-13016633e0.md> (2026-12-23)
#[test]
fn pixverse_prompts_stop_at_the_image_endpoint_s_2048() {
    for m in registry().all().filter(|m| m.provider == "pixverse") {
        let want = (m.id != "pixverse/v7").then_some(2048);
        assert_eq!(m.prompt.max_length, want, "{}", m.id);
    }
}

/// P3: text/, img/ and transition/ define no `negative_prompt`, `motion_mode`
/// or `style`, and `template_id` moves img/ onto per-template pricing
/// ("Use the selected template's `credit_consume` value") that a flat
/// `base_cost_usd` cannot bill.
/// @see <https://docs.platform.pixverse.ai/text-to-video-13016634e0.md> (2026-10-30)
/// @see <https://docs.platform.pixverse.ai/pixverse-api-pricing-2394995m0.md> (2026-10-30)
#[test]
fn pixverse_allowlists_name_only_fields_their_endpoints_bill_flat() {
    let reg = registry();
    for id in ["pixverse/v4.5", "pixverse/v5", "pixverse/v3.5", "pixverse/v6", "pixverse/c1", "pixverse/v7", "pixverse/v5.6", "pixverse/v5.5"] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        for k in ["negative_prompt", "motion_mode", "style", "template_id"] {
            assert!(!m.extra_allowlist.iter().any(|x| x == k), "{id} allowlists {k}: {:?}", m.extra_allowlist);
        }
    }
}

/// H7: "生成一段5s，720p 的视频" and "生成一段5s，480p 的视频": both actions make
/// 5 s and take no duration, so another duration is refused instead of
/// billed and returned at 5 s.
/// @see <https://cloud.tencent.com/document/product/1616/118994> (2026-10-30)
#[test]
fn hunyuan_video_rows_are_five_seconds_only() {
    let reg = registry();
    for id in ["hunyuan/hunyuan-video", "hunyuan/hunyuan-video-i2v"] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        match m.params.get("duration_seconds") {
            Some(ParamSpec::Float(f)) => assert_eq!((f.min, f.max, f.default), (Some(5.0), Some(5.0), Some(5.0)), "{id}"),
            other => panic!("{id} duration_seconds is {other:?}"),
        }
    }
}

/// L7: `GenerationRequest.loop` is one boolean for every model; only a loop
/// with both keyframes is refused ("Loop is not supported for keyframes").
/// @see <https://docs.lumalabs.ai/reference/creategeneration> (2026-10-30)
/// @see <https://docs.lumalabs.ai/docs/errors.md> (2026-10-30)
#[test]
fn every_luma_video_row_takes_loop() {
    let reg = registry();
    for id in LUMA_DREAM_MACHINE_VIDEO {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(matches!(m.params.get("loop"), Some(ParamSpec::Bool(b)) if b.default == Some(false)), "{id} loop is {:?}", m.params.get("loop"));
    }
}

/// L8: "Prompt is too short, minimum length is 3 characters" and "Prompt is
/// too long, maximum length is 5000 characters".
/// @see <https://docs.lumalabs.ai/docs/errors.md> (2026-10-30)
#[test]
fn luma_video_prompts_are_three_to_five_thousand_characters() {
    let reg = registry();
    for id in LUMA_DREAM_MACHINE_VIDEO {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!((m.prompt.min_length, m.prompt.max_length), (Some(3), Some(5000)), "{id}");
    }
}

/// K17, P15, L13: every Kling, PixVerse, Hunyuan and Luma row names the
/// vendor page its fields were read from.
#[test]
fn every_kling_pixverse_hunyuan_and_luma_row_names_its_docs_url() {
    for m in registry().all().filter(|m| ["kling", "pixverse", "hunyuan", "luma"].contains(&m.provider.as_str())) {
        let url = m.docs_url.as_deref().unwrap_or_else(|| panic!("{} names no docs_url", m.id));
        assert!(
            ["https://kling.ai/document-api/", "https://docs.platform.pixverse.ai/", "https://cloud.tencent.com/document/", "https://docs.lumalabs.ai/"]
                .iter()
                .any(|p| url.starts_with(p)),
            "{}: {url}",
            m.id
        );
    }
}

/// P10: img/generate: "V3.5/V4/V4.5: 5 or 8 (8 seconds unavailable at 1080p).
/// V5/V5 Fast: 5 or 8.", so 6 s and 7 s are refused here rather than at
/// PixVerse.
/// @see <https://docs.platform.pixverse.ai/image-to-video-13016633e0.md> (2026-12-23)
#[test]
fn pixverse_v5_and_older_take_five_or_eight_seconds() {
    let reg = registry();
    for id in ["pixverse/v3.5", "pixverse/v4.5", "pixverse/v5"] {
        match reg.get(id).unwrap_or_else(|| panic!("{id} missing")).params.get("duration_seconds") {
            Some(ParamSpec::Float(f)) => assert_eq!(f.values, vec![5.0, 8.0], "{id}"),
            other => panic!("{id} duration_seconds is {other:?}"),
        }
    }
}

/// "图生视频 | 通过上传图片和输入提示词，生成一段5s，480p 的视频 | 一次消耗2积分": a
/// 480p job is 2 credits (2.4 CNY, $0.358), not the 5 the default 720p costs.
/// @see <https://cloud.tencent.com/document/product/1616/118994> (2026-10-30)
#[test]
fn a_480p_hunyuan_image_to_video_job_is_billed_at_two_credits() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    let reg = registry();
    let m = reg.get("hunyuan/hunyuan-video-i2v").expect("hunyuan-video-i2v");
    for (resolution, usd) in [("480p", 0.358), ("720p", 0.894), ("1080p", 0.894)] {
        let req = serde_json::json!({ "model": m.id, "prompt": "x", "resolution": resolution });
        let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
        assert!((unit_price_usd(m, &PriceFacts::new(m, &base, &req)) - usd).abs() < 1e-9, "{resolution}");
    }
}

// ─── Runway / Leonardo / Replicate audit, 2026-10-30 ───────────────────────

/// #29: gen4_turbo on `/v1/image_to_video` is `required: ["promptImage",
/// "ratio", "model"]`; `promptText` is optional, "A non-empty string up to
/// 1000 characters".
/// @see <https://docs.dev.runwayml.com/openapi.json> (2026-10-30)
#[test]
fn runway_gen4_turbo_takes_an_optional_prompt() {
    let reg = registry();
    let schema = reg.get("runway/gen4-turbo").expect("runway/gen4-turbo");
    assert!(!schema.prompt.required, "promptText is not required for gen4_turbo");
    assert_eq!(schema.prompt.max_length, Some(1000));
}

/// #4, #33: `modelId` — "The model ID used for image generation" — would run
/// any Leonardo model at Diffusion XL's price, and `contrast` is "Used in
/// Phoenix and Flux models", not Diffusion XL.
/// @see <https://docs.leonardo.ai/v1.0/reference/creategeneration> (2026-10-30)
#[test]
fn leonardo_diffusion_xl_cannot_name_another_model_or_a_phoenix_knob() {
    let reg = registry();
    let schema = reg.get("leonardo/diffusion-xl").expect("leonardo/diffusion-xl");
    for key in ["modelId", "contrast"] {
        assert!(!schema.extra_allowlist.iter().any(|k| k == key), "allowlists {key}: {:?}", schema.extra_allowlist);
    }
}

/// #27: Motion 2.0 "Defaults to `RESOLUTION_480`", and litegen sends 720 when
/// no resolution is asked for; the row says so.
/// @see <https://docs.leonardo.ai/docs/motion-20.md> (2026-10-30)
#[test]
fn leonardo_motion2_says_it_is_sent_at_720p() {
    let reg = registry();
    let schema = reg.get("leonardo/motion2").expect("leonardo/motion2");
    match schema.params.get("resolution") {
        Some(ParamSpec::String(s)) => assert_eq!(s.default.as_deref(), Some("720p")),
        other => panic!("resolution is {other:?}"),
    }
}

/// #28: every Runway, Leonardo and Replicate row names the vendor page its
/// fields were read from.
#[test]
fn every_runway_leonardo_and_replicate_row_names_its_docs_url() {
    for m in registry().all().filter(|m| ["runway", "leonardo", "replicate"].contains(&m.provider.as_str())) {
        let url = m.docs_url.as_deref().unwrap_or_else(|| panic!("{} names no docs_url", m.id));
        assert!(
            ["https://docs.dev.runwayml.com/", "https://docs.leonardo.ai/", "https://replicate.com/"].iter().any(|p| url.starts_with(p)),
            "{}: {url}",
            m.id
        );
    }
}

// ─── BFL / Ideogram / Recraft / Stability audit, 2026-10-30 ────────────────

/// F14: "**Vector models** (every `_vector` model) accept the same 14 ratios
/// as `w:h` only; SVG output has no fixed pixel size."
/// @see <https://www.recraft.ai/docs/api-reference/appendix.md> (2026-10-30)
#[test]
fn recraft_vector_rows_take_no_pixel_size() {
    for m in registry().all().filter(|m| m.provider == "recraft" && m.id.contains("vector")) {
        assert!(!m.params.contains_key("size"), "{} declares a pixel size", m.id);
    }
}

/// F15: the Generate-image parameters are `prompt, n, model, size, style,
/// style_id, style_match, style_references, style_reference_urls,
/// negative_prompt, random_seed, response_format, image_format, text_layout,
/// controls`; there is no `substyle`.
/// @see <https://www.recraft.ai/docs/api-reference/endpoints.md> (2026-10-30)
#[test]
fn recraft_rows_allowlist_no_substyle() {
    for m in registry().all().filter(|m| m.provider == "recraft") {
        assert!(!m.extra_allowlist.iter().any(|k| k == "substyle"), "{}: {:?}", m.id, m.extra_allowlist);
    }
}

/// F16: `icon` is a V2 style ("`icon` — V2 models only").
/// @see <https://www.recraft.ai/docs/api-reference/endpoints.md> (2026-10-30)
#[test]
fn recraft_v3_rows_offer_no_icon_style() {
    let reg = registry();
    for id in ["recraft/recraftv3", "recraft/recraftv3_vector"] {
        assert!(!enum_values(&reg, id, "style").iter().any(|v| v == "icon"), "{id}");
    }
}

/// F20: every BFL, Ideogram and Recraft row names the vendor page its fields
/// were read from.
#[test]
fn every_bfl_ideogram_and_recraft_row_names_its_docs_url() {
    for m in registry().all().filter(|m| ["bfl", "ideogram", "recraft"].contains(&m.provider.as_str())) {
        let url = m.docs_url.as_deref().unwrap_or_else(|| panic!("{} names no docs_url", m.id));
        assert!(
            ["https://docs.bfl.ml/", "https://developer.ideogram.ai/", "https://www.recraft.ai/docs/"].iter().any(|p| url.starts_with(p)),
            "{}: {url}",
            m.id
        );
    }
}

/// 3D doc §4: "A mask-only vendor receives the box drawn as a mask" — so
/// every model that takes a mask takes `region` too, as its own box or drawn
/// as its mask; without it a region is refused (strict) or dropped (lax).
#[test]
fn every_model_that_takes_a_mask_takes_a_region() {
    let reg = registry();
    let mut lacking = Vec::new();
    for m in reg.served() {
        let takes_mask = m.ref_inputs.as_ref().is_some_and(|r| r.roles.contains_key("mask"));
        if takes_mask && !matches!(m.params.get("region"), Some(ParamSpec::Region(_))) {
            lacking.push(m.id.clone());
        }
    }
    assert!(lacking.is_empty(), "take a mask but no region: {lacking:?}");
}

// ─── tokenhub: Tencent TokenHub, 2026-11-04 ──────────────────────────────────

/// Hy-Image-3.5-preview on TokenHub (`POST /v1/wand/hunyuan-image/v35-generation`,
/// synchronous): `messages` ("服务端会取数组中最后一个 role=user 的消息作为本轮生图指令"),
/// `size` ("宽、高均为正整数，取值范围 [256, 8192] … 面积不超过 16777216"), `seed`
/// ("int64 类型，范围 [0, 2^63-1]；为 0 或不传时服务端随机分配"), `generate_max_pixels`
/// ("1048576（1K）、2359296（1.5K，默认）、4194304（2K）… 仅在未传 size 时生效"),
/// `footnote`, `use_search_tool`; images "图片总数量 ≤ 20 张". Price: 1K and 2K
/// 15,000 tokens (¥0.15), 4K 20,000 tokens (¥0.20) at 10 ¥/M tokens; 1 CNY =
/// 0.14987 USD (ECB, 2026-11-03).
/// @see <https://cloud.tencent.com/document/product/1823/135745> (2026-11-04)
/// @see <https://cloud.tencent.com/document/product/1823/130055> (2026-11-04)
#[test]
fn tokenhub_hy_image_3_5_preview_is_carried_with_its_documented_contract() {
    use litegen::capabilities::schema::SizeSpec;
    let reg = registry();
    let id = "tokenhub/hy-image-v3.5-preview";
    let m = reg.get(id).expect("tokenhub/hy-image-v3.5-preview missing");
    assert_eq!(m.provider, "tokenhub");
    assert_eq!(m.docs_url.as_deref(), Some("https://cloud.tencent.com/document/product/1823/135745"));
    assert!(m.capabilities.text_to_image && m.capabilities.image_to_image);
    assert!((m.pricing.base_cost_usd - 0.0225).abs() < 1e-9, "¥0.15 at 1K/1.5K/2K");
    let four_k = m.pricing.variable_pricing.iter().find(|r| r.when.contains_key("megapixels"));
    assert_eq!(four_k.map(|r| r.when.get("megapixels").cloned()), Some(Some(serde_json::json!({ "gt": 4.194304 }))), "above the 2K tier is 4K");
    assert!(four_k.and_then(|r| r.usd).is_some_and(|p| (p - 0.03).abs() < 1e-9), "¥0.20 at 4K");
    match m.params.get("size") {
        Some(ParamSpec::Size(SizeSpec::Freeform(s))) => {
            assert_eq!((s.min_width, s.max_width, s.min_height, s.max_height), (256, 8192, 256, 8192));
            assert_eq!(s.max_pixels, Some(16_777_216));
        }
        other => panic!("{id} size: {other:?}"),
    }
    assert_eq!(enum_values(&reg, id, "resolution"), ["1K", "1.5K", "2K"], "generate_max_pixels' tiers; 4K only as a size");
    match m.params.get("resolution") {
        Some(ParamSpec::String(s)) => assert_eq!(s.default.as_deref(), Some("1.5K"), "\"2359296（1.5K，默认）\""),
        other => panic!("{id} resolution: {other:?}"),
    }
    assert!(!aspect_ratios(&reg, id).is_empty(), "a ratio goes as a size beside generate_max_pixels");
    match m.params.get("seed") {
        Some(ParamSpec::Seed(s)) => assert_eq!((s.min, s.max), (1, i64::MAX), "0 is the vendor's random seed"),
        other => panic!("{id} seed: {other:?}"),
    }
    for k in ["negative_prompt", "steps", "guidance_scale", "quality"] {
        assert!(!m.params.contains_key(k), "{id} declares no {k}");
    }
    let refs = m.ref_inputs.as_ref().expect("refs");
    assert_eq!((refs.max_total, refs.roles.get("init").map(|r| r.max_count)), (20, Some(20)));
    assert_eq!(m.extra_allowlist, ["footnote", "use_search_tool"]);
}

/// Hy-Video 1.5 on TokenHub (`POST /v1/wand/hunyuan-video/generation`,
/// `model` "hy-video-v1.5"): prompt "文生视频必选；图生视频可选", negative_prompt,
/// one image ("图片（单张）… jpg/jpeg/png"), duration "当前版本固定生成 5 秒",
/// resolution "当前版本固定输出 720p", aspect_ratio "仅文生视频有效。枚举：16:9 / 9:16 /
/// 1:1 / 4:3 / 3:4". Price "30,000 tokens/秒 | 0.3 元/秒": 5 s = ¥1.5.
/// @see <https://cloud.tencent.com/document/product/1823/137202> (2026-11-04)
/// @see <https://cloud.tencent.com/document/product/1823/130055> (2026-11-04)
#[test]
fn tokenhub_hy_video_1_5_is_carried_with_its_documented_contract() {
    let reg = registry();
    let id = "tokenhub/hy-video-v1.5";
    let m = reg.get(id).expect("tokenhub/hy-video-v1.5 missing");
    assert_eq!(m.provider, "tokenhub");
    assert_eq!(m.docs_url.as_deref(), Some("https://cloud.tencent.com/document/product/1823/137202"));
    assert!(m.capabilities.text_to_video && m.capabilities.image_to_video);
    assert!((m.pricing.base_cost_usd - 0.2248).abs() < 1e-9, "¥1.5 for 5 s");
    match m.params.get("duration_seconds") {
        Some(ParamSpec::Float(d)) => assert_eq!((d.min, d.max, d.default), (Some(5.0), Some(5.0), Some(5.0))),
        other => panic!("{id} duration_seconds: {other:?}"),
    }
    assert_eq!(enum_values(&reg, id, "resolution"), ["720p"]);
    assert_eq!(aspect_ratios(&reg, id), ["16:9", "9:16", "1:1", "4:3", "3:4"]);
    assert!(m.params.contains_key("negative_prompt"));
    assert!(!m.params.contains_key("seed"), "the vendor does not promise its effect");
    let refs = m.ref_inputs.as_ref().expect("refs");
    assert_eq!((refs.max_total, refs.roles.get("first_frame").map(|r| (r.required, r.max_count))), (1, Some((false, 1))));
    assert!(!refs.roles.contains_key("last_frame"));
    assert_eq!(m.extra_allowlist, ["revise", "footnote"]);
}

/// WAND-Vega-Video-1.0-Lite on TokenHub (`POST /v1/wand/vega-videos/tasks`):
/// "三种生成形态（文生、首尾帧生、参考生）"; resolution "Lite 取值：768P、1080P、2K、4K"
/// (no documented default: litegen sends 768P); ratio "21:9、16:9、4:3、1:1、
/// 3:4、9:16、adaptive（默认）"; duration "4 ~ 15 的整数，默认 5"; "首帧（role=first_frame）
/// 最多 1 张，尾帧（role=last_frame）最多 1 张"; "建议参考图不超过 9 张". Price per output
/// second: 768P ¥0.375, 1080P ¥0.5, 2K ¥0.625, 4K ¥0.75; "输入图片前5张免费
/// 第6张起0.15元/张".
/// @see <https://cloud.tencent.com/document/product/1823/138195> (2026-11-04)
/// @see <https://cloud.tencent.com/document/product/1823/130055> (2026-11-04)
#[test]
fn tokenhub_wand_vega_video_lite_is_carried_with_its_documented_contract() {
    let reg = registry();
    let id = "tokenhub/wand-vega-video-1.0-lite";
    let m = reg.get(id).expect("tokenhub/wand-vega-video-1.0-lite missing");
    assert_eq!(m.docs_url.as_deref(), Some("https://cloud.tencent.com/document/product/1823/138195"));
    assert!(m.capabilities.text_to_video && m.capabilities.image_to_video);
    assert!((m.pricing.base_cost_usd - 0.281).abs() < 1e-9, "5 s at 768P: ¥1.875");
    match m.params.get("duration_seconds") {
        Some(ParamSpec::Int(d)) => assert_eq!((d.min, d.max, d.default), (Some(4), Some(15), Some(5))),
        other => panic!("{id} duration_seconds: {other:?}"),
    }
    assert_eq!(enum_values(&reg, id, "resolution"), ["768P", "1080P", "2K", "4K"]);
    assert_eq!(aspect_ratios(&reg, id), ["21:9", "16:9", "4:3", "1:1", "3:4", "9:16"]);
    let per_second = |res: Option<&str>| {
        m.pricing
            .variable_pricing
            .iter()
            .find(|r| r.when.get("resolution").and_then(|v| v.as_str()) == res && r.per_second_usd.is_some())
            .and_then(|r| r.per_second_usd)
    };
    for (res, usd) in [(None, 0.0562), (Some("1080P"), 0.0749), (Some("2K"), 0.0937), (Some("4K"), 0.1124)] {
        assert!(per_second(res).is_some_and(|p| (p - usd).abs() < 1e-9), "{res:?} is ${usd}/s");
    }
    let refs = m.ref_inputs.as_ref().expect("refs");
    assert_eq!(refs.roles.get("first_frame").map(|r| r.max_count), Some(1));
    assert_eq!(refs.roles.get("last_frame").map(|r| r.max_count), Some(1));
    assert_eq!(refs.roles.get("reference").map(|r| r.max_count), Some(9));
    for n in 6..=9 {
        let rule = m.pricing.variable_pricing.iter().find(|r| r.when.get("references") == Some(&serde_json::json!(n)));
        assert!(rule.and_then(|r| r.add_usd).is_some_and(|a| (a - 0.0225 * (n - 5) as f64).abs() < 1e-9), "{n} images: the 6th on is ¥0.15 each");
    }
}

// ─── bedrock: Stability on Bedrock, 2026-11-04 ───────────────────────────────

/// The three Stability text-to-image models Bedrock hosts (InvokeModel,
/// Stability's own body; "Support for all other Stability AI models are in
/// the process of being deprecated"): SD3.5 Large (prompt and negative prompt
/// "Maximum 10,000 characters", aspect_ratio "Enum: 16:9, 1:1, 21:9, 2:3, 3:2,
/// 4:5, 5:4, 9:16, 9:21. Default 1:1", mode text-to-image | image-to-image
/// with image + strength, seed 0–4294967294, output_format jpeg | png | webp);
/// Stable Image Core (text-to-image only, JPEG / PNG, seed 0–4294967295); Stable
/// Image Ultra (+ image and strength "Default: 0.35"). Prices "per generated
/// image": $0.08, $0.04, $0.14 (AWS's metered unit map, us-west-2). Each card:
/// "us-west-2 (Oregon)" In-Region only.
/// @see <https://docs.aws.amazon.com/bedrock/latest/userguide/model-parameters-stability-diffusion.md> (2026-11-04)
/// @see <https://aws.amazon.com/bedrock/pricing/> (2026-11-04)
#[test]
fn bedrock_stability_rows_are_carried_with_their_documented_contract() {
    let reg = registry();
    for (id, usd, i2i, formats, seed_max) in [
        ("bedrock/stability.sd3-5-large-v1:0", 0.08, true, &["png", "jpeg", "webp"][..], 4_294_967_294i64),
        ("bedrock/stability.stable-image-core-v1:1", 0.04, false, &["png", "jpeg"][..], 4_294_967_295),
        ("bedrock/stability.stable-image-ultra-v1:1", 0.14, true, &["png", "jpeg"][..], 4_294_967_295),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(m.docs_url.as_deref().is_some_and(|u| u.starts_with("https://docs.aws.amazon.com/bedrock/latest/userguide/model-parameters-")), "{id}");
        assert!((m.pricing.base_cost_usd - usd).abs() < 1e-9, "{id} is ${usd}");
        assert!(m.capabilities.text_to_image);
        assert_eq!(m.capabilities.image_to_image, i2i, "{id}");
        assert_eq!(m.ref_inputs.as_ref().map(|r| r.max_total).unwrap_or(0), u32::from(i2i), "{id}: one init image exactly when it does image-to-image");
        assert_eq!(m.params.contains_key("strength"), i2i, "{id}");
        assert_eq!(enum_values(&reg, id, "output_format"), formats, "{id}");
        assert_eq!(aspect_ratios(&reg, id), ["1:1", "16:9", "21:9", "2:3", "3:2", "4:5", "5:4", "9:16", "9:21"], "{id}");
        match m.params.get("seed") {
            Some(ParamSpec::Seed(s)) => assert_eq!((s.min, s.max), (0, seed_max), "{id}"),
            other => panic!("{id} seed: {other:?}"),
        }
        assert_eq!(m.prompt.max_length, Some(10_000), "{id}");
        for k in ["steps", "guidance_scale", "size", "style"] {
            assert!(!m.params.contains_key(k), "{id} declares no {k}");
        }
    }
}

/// Luma Ray 2 on Bedrock (`StartAsyncInvoke`, the MP4 written to the
/// caller's S3 bucket), carried beside luma/ray-2 under the hub-route policy
/// (2026-11-04):
/// - prompt "1–5,000 characters";
/// - aspect_ratio "1:1", "16:9", "9:16", "4:3", "3:4", "21:9", "9:21";
/// - duration "5s", "9s"; resolution "540p", "720p";
/// - `loop`; keyframes frame0 and frame1, base64 JPEG or PNG.
///
/// Price per second of video: 720p $1.50, 540p $0.75 (AWS's metered unit
/// map; US West (Oregon) only, the card's one In-Region endpoint).
/// @see <https://docs.aws.amazon.com/bedrock/latest/userguide/model-parameters-luma.md> (2026-11-10)
/// @see <https://docs.aws.amazon.com/bedrock/latest/userguide/model-card-luma-ai-ray2.md> (2026-11-10)
/// @see <https://aws.amazon.com/bedrock/pricing/> (2026-11-10)
#[test]
fn bedrock_luma_ray_2_is_carried_with_bedrocks_contract() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    let reg = registry();
    let id = "bedrock/luma.ray-v2:0";
    let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
    assert_eq!(m.media_type, litegen::capabilities::MediaType::Video);
    assert_eq!(m.docs_url.as_deref(), Some("https://docs.aws.amazon.com/bedrock/latest/userguide/model-parameters-luma.html"));
    assert!(m.capabilities.text_to_video && m.capabilities.image_to_video);
    assert_eq!(m.prompt.max_length, Some(5000));
    assert_eq!(aspect_ratios(&reg, id), ["1:1", "16:9", "9:16", "4:3", "3:4", "21:9", "9:21"]);
    assert_eq!(enum_values(&reg, id, "resolution"), ["540p", "720p"]);
    match m.params.get("duration_seconds") {
        Some(ParamSpec::Float(d)) => assert_eq!((d.min, d.max, d.default, d.values.clone()), (Some(5.0), Some(9.0), Some(5.0), vec![5.0, 9.0])),
        other => panic!("duration_seconds: {other:?}"),
    }
    assert!(matches!(m.params.get("loop"), Some(ParamSpec::Bool(_))));
    let refs = m.ref_inputs.as_ref().expect("keyframes");
    assert_eq!((refs.roles["first_frame"].max_count, refs.roles["last_frame"].max_count), (1, 1));
    assert!(refs.roles.values().all(|r| !r.required), "text-to-video needs no frame");
    let price = |params: serde_json::Value| {
        let mut req = serde_json::json!({ "model": id, "prompt": "x" });
        req.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
        let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
        unit_price_usd(m, &PriceFacts::new(m, &base, &req))
    };
    for (params, usd) in [
        (serde_json::json!({}), 7.5),
        (serde_json::json!({ "duration_seconds": 9 }), 13.5),
        (serde_json::json!({ "resolution": "540p" }), 3.75),
        (serde_json::json!({ "resolution": "540p", "duration_seconds": 9 }), 6.75),
    ] {
        let got = price(params.clone());
        assert!((got - usd).abs() < 1e-9, "{params}: {got} (want {usd})");
    }
}

/// Kling video resold on TokenHub (`POST /v1/wand/kling/text-to-video`,
/// `/image-to-video`, `model` in the body): "v4：3~30 整数；V3 / V3 Turbo：3~15 整数；
/// V2.6 / V2.5 Turbo：5 / 10"; resolution "V3：720p / 1080p / 4k；其余：720p / 1080p。
/// 默认值：v4 为 1080p，其余为 720p"; aspect_ratio "16:9 / 9:16 / 1:1（v4 另支持 21:9）";
/// audio "仅 V3 / V2.6"; types "V3 Turbo：prompt / first_frame" (no last frame);
/// prompt "V3 Turbo / V2.6 / V2.5 Turbo：≤ 2500 字符", v4 "纯非英文 ≤ 11000 字符". Price
/// per second (10 ¥/M tokens): V2.5 Turbo 720P ¥0.3 / 1080P ¥0.5; V2.6 无声 ¥0.3 /
/// ¥0.5, 有声 1080P ¥1.0; V3 无声 ¥0.6 / ¥0.8 / 4K ¥3, 有声 ¥0.9 / ¥1.2 / ¥3; V3
/// Turbo 有声 ¥0.8 / ¥1.0; v4 ¥1 / ¥1.5.
///
/// Since 2026-12-23: v4 "720p / 1080p / 4k" (¥3.5) with "dynamic_range … sdr（默认）/ hdr"
/// (+¥0.3 at 1080p, +¥0.5 at 4k); v4-flash "3~20 整数", "v4-flash：720p", ¥0.6, no last
/// frame ("v4-flash：prompt / first_frame"); both take reference images at the omni
/// endpoint ("参考图片 ≤ 10 张"), beside a frame too.
/// @see <https://cloud.tencent.com/document/product/1823/135742> (2026-12-23)
/// @see <https://cloud.tencent.com/document/product/1823/130055> (2026-12-23)
#[test]
fn tokenhub_kling_video_rows_are_carried_with_tokenhubs_contract() {
    let reg = registry();
    let int = |id: &str| match reg.get(id).and_then(|m| m.params.get("duration_seconds")) {
        Some(ParamSpec::Int(d)) => (d.min, d.max, d.default, d.values.clone()),
        other => panic!("{id} duration_seconds: {other:?}"),
    };
    // (id, durations, values, resolutions, default resolution, ratios, audio, last frame, prompt limit, base, per second at the default)
    for (id, (min, max), values, res, res_default, ratios, audio, last, prompt_max, base) in [
        ("tokenhub/kling-video-v2.5-turbo", (5, 10), vec![5, 10], &["720p", "1080p"][..], "720p", &["16:9", "9:16", "1:1"][..], false, true, 2500, 0.225),
        ("tokenhub/kling-video-v2.6", (5, 10), vec![5, 10], &["720p", "1080p"][..], "720p", &["16:9", "9:16", "1:1"][..], true, true, 2500, 0.225),
        ("tokenhub/kling-video-v3", (3, 15), vec![], &["720p", "1080p", "4k"][..], "720p", &["16:9", "9:16", "1:1"][..], true, true, 2500, 0.4495),
        ("tokenhub/kling-video-v3-turbo", (3, 15), vec![], &["720p", "1080p"][..], "720p", &["16:9", "9:16", "1:1"][..], false, false, 2500, 0.5995),
        ("tokenhub/kling-video-v4", (3, 30), vec![], &["720p", "1080p", "4k"][..], "1080p", &["21:9", "16:9", "9:16", "1:1"][..], false, true, 11000, 1.124),
        ("tokenhub/kling-video-v4-flash", (3, 20), vec![], &["720p"][..], "720p", &["21:9", "16:9", "9:16", "1:1"][..], false, false, 11000, 0.4495),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.docs_url.as_deref(), Some("https://cloud.tencent.com/document/product/1823/135742"), "{id}");
        assert!(m.capabilities.text_to_video && m.capabilities.image_to_video, "{id}");
        assert_eq!(int(id), (Some(min), Some(max), Some(5), values), "{id}");
        assert_eq!(enum_values(&reg, id, "resolution"), res, "{id}");
        match m.params.get("resolution") {
            Some(ParamSpec::String(s)) => assert_eq!(s.default.as_deref(), Some(res_default), "{id}"),
            other => panic!("{id} resolution: {other:?}"),
        }
        assert_eq!(aspect_ratios(&reg, id), ratios, "{id}");
        assert_eq!(m.params.contains_key("audio"), audio, "{id}");
        let refs = m.ref_inputs.as_ref().expect("refs");
        assert_eq!(refs.roles.contains_key("last_frame"), last, "{id}");
        assert_eq!(refs.roles.get("first_frame").map(|r| r.max_count), Some(1), "{id}");
        assert_eq!(m.prompt.max_length, Some(prompt_max), "{id}");
        assert!((m.pricing.base_cost_usd - base).abs() < 1e-9, "{id}: ${base} for its default request");
        assert!(!m.params.contains_key("negative_prompt"), "{id}: the prompt carries negatives");
        let references = refs.roles.get("reference").map(|r| (r.max_count, refs.max_total));
        assert_eq!(references, id.starts_with("tokenhub/kling-video-v4").then_some((10, 10)), "{id}: ten images in all, the frames included");
    }
    assert_eq!(reg.get("tokenhub/kling-video-v4").unwrap().extra_allowlist, ["dynamic_range"]);
}

/// Seedream resold on TokenHub (`POST /v1/wand/si-image/generation`,
/// synchronous): prompt "≤ 600 字符"; images "seedream-image-v5.0-pro、
/// seedream-image-v5.0-flash 支持最多10 张"; size either a tier "可选值：1K、1.5K、2K"
/// ("默认值：2K") or "宽 x 高 … 总像素取值范围：[1280x720（921600）, 2048x2048x1.1025
/// （4624220）] 宽高比取值范围：[1/16, 16]", "不可混用"; output_format png | jpeg;
/// background transparent | opaque. Price: Pro "输出图≤261万像素 … 0.3 元/张", "&gt;261万像素
/// … 0.6 元/张", "输入图片首张免费，第二张起0.02 元/张"; Flash "0.12 元/张"; 5.5 (since
/// 2026-12-23) "输入图：0.05 元/张； 输出图：0.13 元/张", "261w＜输出图分辨率 … 0.23 元/张". Its
/// `background: auto` ("仅 seedream-image-v5.5支持") is no value of litegen's.
/// @see <https://cloud.tencent.com/document/product/1823/136609> (2026-12-23)
/// @see <https://cloud.tencent.com/document/product/1823/130055> (2026-12-23)
#[test]
fn tokenhub_seedream_rows_are_carried_with_tokenhubs_contract() {
    use litegen::capabilities::schema::SizeSpec;
    let reg = registry();
    for (id, base) in [("tokenhub/seedream-image-v5.0-pro", 0.0899), ("tokenhub/seedream-image-v5.0-flash", 0.018), ("tokenhub/seedream-image-v5.5", 0.0345)] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.docs_url.as_deref(), Some("https://cloud.tencent.com/document/product/1823/136609"), "{id}");
        assert!(m.capabilities.text_to_image && m.capabilities.image_to_image);
        assert!((m.pricing.base_cost_usd - base).abs() < 1e-9, "{id}: ${base} at its 2K default");
        assert_eq!(m.prompt.max_length, Some(600), "{id}");
        assert_eq!(enum_values(&reg, id, "resolution"), ["1K", "1.5K", "2K"], "{id}");
        match m.params.get("resolution") {
            Some(ParamSpec::String(s)) => assert_eq!(s.default.as_deref(), Some("2K"), "{id}: \"默认值：2K\""),
            other => panic!("{id} resolution: {other:?}"),
        }
        match m.params.get("size") {
            Some(ParamSpec::Size(SizeSpec::Freeform(s))) => {
                assert_eq!((s.min_pixels, s.max_pixels, s.max_aspect), (Some(921_600), Some(4_624_220), Some(16.0)), "{id}");
            }
            other => panic!("{id} size: {other:?}"),
        }
        assert_eq!(enum_values(&reg, id, "output_format"), ["png", "jpeg"], "{id}");
        assert_eq!(enum_values(&reg, id, "background"), ["transparent", "opaque"], "{id}");
        let refs = m.ref_inputs.as_ref().expect("refs");
        assert_eq!((refs.max_total, refs.roles.get("init").map(|r| r.max_count)), (10, Some(10)), "{id}");
    }
    let pro = reg.get("tokenhub/seedream-image-v5.0-pro").unwrap();
    let rule = |k: &str, v: serde_json::Value| pro.pricing.variable_pricing.iter().find(|r| r.when.get(k) == Some(&v)).cloned();
    assert!(rule("resolution", serde_json::json!("1.5K")).and_then(|r| r.usd).is_some_and(|u| (u - 0.045).abs() < 1e-9), "1.5K is ≤ 2.61 MP");
    assert!(rule("references", serde_json::json!(10)).and_then(|r| r.add_usd).is_some_and(|a| (a - 0.027).abs() < 1e-9), "nine billed input images");
}

/// MiniMax resold on TokenHub: v2.3 / v2.3-fast in the flat shape (`POST
/// /v1/wand/minimax-video/generation`: "768P：6 或 10；1080P：仅 6", resolution "768P（默认）
/// / 1080P", prompt "≤ 2000 字符"; v2.3-fast "仅支持图生"), H3 / H3-Max in the
/// `content` shape (`/v1/wand/minimax-video-v2/generation`: "h3：4 ~ 15 的整数。
/// h3-max：5 ~ 15", "h3：768P / 2K … h3-max：仅 480P / 768P", ratio "21:9 / 16:9 / 4:3 /
/// 1:1 / 3:4 / 9:16", H3 "参考图 ≤ 9 张"). Price: v2.3 6 s 768P ¥0.333333/s, 1080P
/// ¥0.583333/s, 10 s 768P ¥0.4/s; v2.3-fast ¥0.225 / ¥0.385 / ¥0.225; H3 768P ¥0.5/s,
/// 2K ¥0.8/s, "输入图片前5张免费第六张起0.2元/张"; H3-Max 480P ¥0.33/s, 768P ¥0.5/s.
///
/// Since 2026-12-23: H3-Highspeed and H3-Lite ("4 ~ 15 的整数", "仅 480P / 768P"; ¥0.26 /
/// ¥0.4 and ¥0.16 / ¥0.26 per s, from the 6th image ¥0.2 and ¥0.13), and references on
/// H3-Max too ("minimax-video-h3-lite 与 minimax-video-h3-max 均支持"; "输入图片前2张免费，第三张起
/// 0.5 元/张").
/// @see <https://cloud.tencent.com/document/product/1823/135737> (2026-12-23)
/// @see <https://cloud.tencent.com/document/product/1823/130055> (2026-12-23)
#[test]
fn tokenhub_minimax_rows_are_carried_with_tokenhubs_contract() {
    let reg = registry();
    let int = |id: &str| match reg.get(id).and_then(|m| m.params.get("duration_seconds")) {
        Some(ParamSpec::Int(d)) => (d.min, d.max, d.default, d.values.clone()),
        other => panic!("{id} duration_seconds: {other:?}"),
    };
    for (id, durations, res, base, t2v, refs) in [
        ("tokenhub/minimax-video-v2.3", (Some(6), Some(10), Some(6), vec![6, 10]), &["768P", "1080P"][..], 0.2997, true, 0),
        ("tokenhub/minimax-video-v2.3-fast", (Some(6), Some(10), Some(6), vec![6, 10]), &["768P", "1080P"][..], 0.2023, false, 0),
        ("tokenhub/minimax-video-h3", (Some(4), Some(15), Some(5), vec![]), &["768P", "2K"][..], 0.3745, true, 9),
        ("tokenhub/minimax-video-h3-max", (Some(5), Some(15), Some(5), vec![]), &["480P", "768P"][..], 0.3745, true, 9),
        ("tokenhub/minimax-video-h3-highspeed", (Some(4), Some(15), Some(5), vec![]), &["480P", "768P"][..], 0.2995, true, 9),
        ("tokenhub/minimax-video-h3-lite", (Some(4), Some(15), Some(5), vec![]), &["480P", "768P"][..], 0.195, true, 9),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.docs_url.as_deref(), Some("https://cloud.tencent.com/document/product/1823/135737"), "{id}");
        assert_eq!(m.capabilities.text_to_video, t2v, "{id}");
        assert!(m.capabilities.image_to_video, "{id}");
        assert_eq!(int(id), durations, "{id}");
        assert_eq!(enum_values(&reg, id, "resolution"), res, "{id}");
        assert!((m.pricing.base_cost_usd - base).abs() < 1e-9, "{id}: ${base}");
        let r = m.ref_inputs.as_ref().expect("refs");
        assert_eq!(r.roles.get("reference").map(|x| x.max_count).unwrap_or(0), refs, "{id}");
        assert_eq!(r.roles.get("first_frame").map(|x| x.required), Some(!t2v), "{id}: image-to-video only needs its first frame");
    }
    // Each input image past the free ones costs the same again.
    for (id, free, each) in [
        ("tokenhub/minimax-video-h3", 5, 0.03),
        ("tokenhub/minimax-video-h3-highspeed", 5, 0.03),
        ("tokenhub/minimax-video-h3-lite", 5, 0.0195),
        ("tokenhub/minimax-video-h3-max", 2, 0.0749),
    ] {
        assert_eq!(aspect_ratios(&reg, id), ["21:9", "16:9", "4:3", "1:1", "3:4", "9:16"], "{id}");
        let m = reg.get(id).unwrap();
        for n in 1..=9i32 {
            let rule = m.pricing.variable_pricing.iter().find(|r| r.when.get("references") == Some(&serde_json::json!(n)));
            let added = rule.and_then(|r| r.add_usd).unwrap_or(0.0);
            assert!((added - each * f64::from((n - free).max(0))).abs() < 1e-9, "{id}: {n} images add ${added}");
        }
    }
}

/// PixVerse resold on TokenHub (`/v1/wand/pixverse/{text,image,start-end,
/// reference}-to-video`): duration "v5.6：5/8/10（1080p 不支持 10）；v6.0/c1：1~15。默认值：5",
/// quality "360p / 540p / 720p / 1080p", aspect_ratio "v5.6：16:9 / 4:3 / 1:1 / 3:4 /
/// 9:16；v6.0/c1 额外支持 2:3 / 3:2 / 21:9", seed "0 ~ 2147483647", image_references "最多支持 7
/// 项". Price per second at 540p silent: v6 ¥0.20531, v5.6 ¥0.20531, c1 ¥0.23464.
///
/// Since 2026-12-23: v6.0-max ("仅支持文生、图生", otherwise as v6.0; ¥0.26397 at 540p
/// silent). `camera_movement` is in no table any more, so no row allowlists
/// it; "generate_multi_clip_switch | 仅 pixverse-video-v6.0 / pixverse-video-v7".
/// @see <https://cloud.tencent.com/document/product/1823/135325> (2026-12-23)
/// @see <https://cloud.tencent.com/document/product/1823/130055> (2026-12-23)
#[test]
fn tokenhub_pixverse_rows_are_carried_with_tokenhubs_contract() {
    let reg = registry();
    let wide = ["16:9", "4:3", "1:1", "3:4", "9:16", "2:3", "3:2", "21:9"];
    for (id, durations, ratios, base, references, extras) in [
        ("tokenhub/pixverse-video-v6.0", (Some(1), Some(15), Some(5), vec![]), &wide[..], 0.154, Some(7), &["generate_multi_clip_switch"][..]),
        ("tokenhub/pixverse-video-v6.0-max", (Some(1), Some(15), Some(5), vec![]), &wide[..], 0.198, None, &[][..]),
        ("tokenhub/pixverse-video-c1", (Some(1), Some(15), Some(5), vec![]), &wide[..], 0.176, Some(7), &[][..]),
        ("tokenhub/pixverse-video-v5.6", (Some(5), Some(10), Some(5), vec![5, 8, 10]), &wide[..5], 0.154, Some(7), &[][..]),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.docs_url.as_deref(), Some("https://cloud.tencent.com/document/product/1823/135325"), "{id}");
        match m.params.get("duration_seconds") {
            Some(ParamSpec::Int(d)) => assert_eq!((d.min, d.max, d.default, d.values.clone()), durations, "{id}"),
            other => panic!("{id}: {other:?}"),
        }
        assert_eq!(enum_values(&reg, id, "resolution"), ["360p", "540p", "720p", "1080p"], "{id}");
        assert_eq!(aspect_ratios(&reg, id), ratios, "{id}");
        assert!((m.pricing.base_cost_usd - base).abs() < 1e-9, "{id}: ${base} for 5 s at 540p silent");
        assert!(m.params.contains_key("audio"), "{id}");
        assert_eq!(m.extra_allowlist, extras, "{id}");
        let refs = m.ref_inputs.as_ref().expect("refs");
        assert_eq!(refs.roles.get("reference").map(|r| r.max_count), references, "{id}");
        assert!(refs.roles.contains_key("first_frame"), "{id}");
        assert_eq!(refs.roles.contains_key("last_frame"), references.is_some(), "{id}");
    }
}

/// Kling and Vidu images resold on TokenHub (asynchronous: submit, then poll).
/// Kling (`/v1/wand/kling-image/generation`): v3 "image … 参考图片（单图）", o1 and
/// v3-omni "image_list … 最多 10 张"; resolution "1k … 2k" ("4K 仅 kling-image-v3-omni
/// 支持"); aspect_ratio "16:9、9:16、1:1、4:3、3:4、3:2、2:3、21:9"; prompt "≤ 2500 字符";
/// "0.2 元/张" (v3-omni 4K "0.4 元/张"). Vidu (`/v1/wand/vidu-image/generation`):
/// images "0张-7张", resolution "1080p / 2K / 4K" (litegen's 1K is its 1080p),
/// prompt "≤ 2000 字符"; 文生图 ¥0.1875 / ¥0.25 / ¥0.3125, 参考生图（1~3张）¥0.25 /
/// ¥0.375 / ¥0.625, （4~7张）¥0.3125 / ¥0.5 / ¥0.9375.
/// @see <https://cloud.tencent.com/document/product/1823/138803> (2026-11-04)
/// @see <https://cloud.tencent.com/document/product/1823/135746> (2026-11-04)
/// @see <https://cloud.tencent.com/document/product/1823/130055> (2026-11-04)
#[test]
fn tokenhub_kling_and_vidu_image_rows_are_carried_with_tokenhubs_contract() {
    let reg = registry();
    for (id, tiers, refs, base) in [
        ("tokenhub/kling-image-v3", &["1K", "2K"][..], 1, 0.03),
        ("tokenhub/kling-image-o1", &["1K", "2K"][..], 10, 0.03),
        ("tokenhub/kling-image-v3-omni", &["1K", "2K", "4K"][..], 10, 0.03),
        ("tokenhub/vidu-image-q2", &["1K", "2K", "4K"][..], 7, 0.0281),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(m.docs_url.as_deref().is_some_and(|u| u.starts_with("https://cloud.tencent.com/document/product/1823/")), "{id}");
        assert!(m.capabilities.text_to_image && m.capabilities.image_to_image, "{id}");
        assert_eq!(enum_values(&reg, id, "resolution"), tiers, "{id}");
        assert_eq!(m.ref_inputs.as_ref().map(|r| r.max_total), Some(refs), "{id}");
        assert!((m.pricing.base_cost_usd - base).abs() < 1e-9, "{id}: ${base}");
    }
    assert_eq!(aspect_ratios(&reg, "tokenhub/kling-image-v3"), ["16:9", "9:16", "1:1", "4:3", "3:4", "3:2", "2:3", "21:9"]);
    assert!(reg.get("tokenhub/kling-image-v3").unwrap().params.contains_key("negative_prompt"), "v3 text-to-image takes one");
    assert!(!reg.get("tokenhub/kling-image-o1").unwrap().params.contains_key("negative_prompt"), "omni: the prompt carries negatives");
    let vidu = reg.get("tokenhub/vidu-image-q2").unwrap();
    let price =
        |when: serde_json::Value| vidu.pricing.variable_pricing.iter().find(|r| serde_json::to_value(&r.when).ok() == Some(when.clone())).and_then(|r| r.usd);
    assert_eq!(price(serde_json::json!({ "references": { "gte": 4 }, "resolution": "4K" })), Some(0.1405), "4~7 references at 4K: ¥0.9375");
}

/// Vidu Q3 / Q4 video resold on TokenHub (`/v1/wand/vidu/{text,image,start-end,
/// reference}-to-video`): text-to-video "取值：vidu-video-q3-turbo、vidu-video-q3-pro、
/// vidu-video-q2"; image-to-video "vidu-video-q4-preview、vidu-video-q3-turbo、
/// vidu-video-q3-pro、vidu-video-q2-pro、vidu-video-q2-turbo"; reference
/// "vidu-video-q4-preview、vidu-video-q3-turbo、vidu-video-q3、vidu-video-q2-pro、
/// vidu-video-q2"; start-end "vidu-video-q3-turbo、vidu-video-q3-pro、vidu-video-q2-pro、
/// vidu-video-q2-turbo". Durations (速查表): q4-preview 3 ~ 16; q3 series 1 ~ 16
/// (references 3 ~ 16: one range serves every endpoint a row reaches). Resolution
/// 540p / 720p / 1080p (q4-preview + 2K / 4K).
/// Price per second: q4-preview ¥0.28125 / ¥0.59375 / ¥0.75 / ¥1.1875 / ¥2.4375;
/// q3-pro ¥0.28125 / ¥0.625 / ¥0.75; q3-turbo ¥0.21875 / ¥0.375 / ¥0.40625 (with
/// references ¥0.125 / ¥0.3125 / ¥0.40625); q3 ¥0.21875 / ¥0.375 / ¥0.46875.
/// @see <https://cloud.tencent.com/document/product/1823/135756> (2026-11-04)
/// @see <https://cloud.tencent.com/document/product/1823/130055> (2026-11-04)
#[test]
fn tokenhub_vidu_q3_and_q4_rows_are_carried_with_tokenhubs_contract() {
    let reg = registry();
    let caps = |id: &str| reg.get(id).map(|m| (m.capabilities.text_to_video, m.capabilities.image_to_video));
    for (id, t2v, durations, res, base) in [
        ("tokenhub/vidu-video-q4-preview", false, (3, 16), &["540p", "720p", "1080p", "2K", "4K"][..], 0.445),
        ("tokenhub/vidu-video-q3-pro", true, (1, 16), &["540p", "720p", "1080p"][..], 0.4685),
        ("tokenhub/vidu-video-q3-turbo", true, (3, 16), &["540p", "720p", "1080p"][..], 0.281),
        ("tokenhub/vidu-video-q3", false, (3, 16), &["540p", "720p", "1080p"][..], 0.281),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.docs_url.as_deref(), Some("https://cloud.tencent.com/document/product/1823/135756"), "{id}");
        assert_eq!(caps(id), Some((t2v, true)), "{id}");
        match m.params.get("duration_seconds") {
            Some(ParamSpec::Int(d)) => assert_eq!((d.min, d.max, d.default), (Some(durations.0), Some(durations.1), Some(5)), "{id}"),
            other => panic!("{id}: {other:?}"),
        }
        assert_eq!(enum_values(&reg, id, "resolution"), res, "{id}");
        assert!((m.pricing.base_cost_usd - base).abs() < 1e-9, "{id}: ${base} for 5 s at its default 720p");
    }
    let refs = |id: &str| {
        reg.get(id)
            .and_then(|m| m.ref_inputs.as_ref())
            .map(|r| (r.roles.get("reference").map(|x| x.max_count), r.roles.contains_key("last_frame"), r.roles.contains_key("first_frame")))
    };
    assert_eq!(refs("tokenhub/vidu-video-q4-preview"), Some((Some(15), false, true)), "\"参考图最多 15 张\"; no start-end");
    assert_eq!(refs("tokenhub/vidu-video-q3-pro"), Some((None, true, true)), "no reference endpoint");
    assert_eq!(refs("tokenhub/vidu-video-q3-turbo"), Some((Some(3), true, true)));
    assert_eq!(refs("tokenhub/vidu-video-q3"), Some((Some(3), false, false)), "reference-to-video only");
}

/// Vidu Q2 resold on TokenHub: q2 text and references (no audio: text-to-video
/// "仅 q3 系列支持", references "非主体调用时仅 q3 支持"), q2-pro image / start-end /
/// references (audio on image-to-video), q2-turbo image / start-end; "1 ~ 10"
/// (start-end "1 ~ 8", refused above 8 s).
/// @see <https://cloud.tencent.com/document/product/1823/135756> (2026-11-04)
#[test]
fn tokenhub_vidu_q2_rows_are_carried_with_tokenhubs_contract() {
    let reg = registry();
    for (id, t2v, audio, base) in [
        ("tokenhub/vidu-video-q2", true, false, 0.1638),
        ("tokenhub/vidu-video-q2-pro", false, true, 0.2574),
        ("tokenhub/vidu-video-q2-turbo", false, true, 0.2246),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.capabilities.text_to_video, t2v, "{id}");
        assert_eq!(m.params.contains_key("audio"), audio, "{id}");
        assert!((m.pricing.base_cost_usd - base).abs() < 1e-9, "{id}: ${base}");
        match m.params.get("duration_seconds") {
            Some(ParamSpec::Int(d)) => assert_eq!((d.min, d.max), (Some(1), Some(10)), "{id}"),
            other => panic!("{id}: {other:?}"),
        }
    }
    assert_eq!(
        reg.get("tokenhub/vidu-video-q2-turbo").and_then(|m| m.ref_inputs.as_ref()).and_then(|r| r.roles.get("first_frame")).map(|r| r.required),
        Some(true)
    );
}

/// The image models TokenHub added by 2026-12-23:
/// - Hy-Image-3.5: "宽、高各为 256～8192 像素，乘积不超过 4,194,304。建议直接传 16 的倍数", tiers
///   "2359296（1K）、4194304（2K，默认）", "单条 user 消息只保留前 5 张参考图"; ¥0.2 at 2K. Its prompt
///   limit is litegen's, as the preview's.
/// - Kling 4.0: "2K / 4K / 8K" (8K is not offered: its PNG can pass the 64 MiB
///   litegen downloads), "图片与主体合计最多 10 个", "非英文 21000 字符"; ¥0.4 at 2K.
/// - Kling 4.0 Long: "非英文 71000 字符", "必须提供 1~3 张商品参考图", or at most one style and
///   one subject image; ¥3.5 for a web page at 1K (2K is not offered, as above).
/// - MiniMax H3-Image: "最长 32000 个字符", "1K, 2K, 4K ,默认 4K", "面积 … 在 655,360 ~
///   20,000,000 像素之间，宽高比在 1:3 ~ 3:1 之间"; priced up to 4096 × 4096 and three
///   images; ¥0.4522 and ¥0.8550 at 4K.
/// - HiDream-O1: "长度 ≤ 5000 字符", "支持 7 档", the edit model "1~6 张"; ¥0.6 and ¥0.65.
///
/// @see <https://cloud.tencent.com/document/product/1823/135745> (2026-12-23)
/// @see <https://cloud.tencent.com/document/product/1823/138803> (2026-12-23)
/// @see <https://cloud.tencent.com/document/product/1823/140911> (2026-12-23)
/// @see <https://cloud.tencent.com/document/product/1823/140689> (2026-12-23)
/// @see <https://cloud.tencent.com/document/product/1823/130055> (2026-12-23)
#[test]
fn tokenhubs_december_image_rows_are_carried_with_their_documented_contracts() {
    use litegen::capabilities::schema::SizeSpec;
    let reg = registry();
    for (id, page, prompt_max, tiers, tier, images, base) in [
        ("tokenhub/hy-image-v3.5", 135745, 8192, &["1K", "2K"][..], Some("2K"), Some(5), 0.03),
        ("tokenhub/kling-image-v4", 138803, 21000, &["2K", "4K"][..], Some("2K"), Some(10), 0.0599),
        ("tokenhub/kling-image-v4-long", 138803, 71000, &["1K"][..], Some("1K"), Some(3), 0.5245),
        ("tokenhub/minimax-image-h3", 140911, 32000, &["1K", "2K", "4K"][..], Some("4K"), Some(3), 0.0678),
        ("tokenhub/minimax-image-h3-highspeed", 140911, 32000, &["1K", "2K", "4K"][..], Some("4K"), Some(3), 0.1281),
        ("tokenhub/hidream-image-o1-1.5", 140689, 5000, &[][..], None, None, 0.0899),
        ("tokenhub/hidream-image-o1-1.5-edit", 140689, 5000, &[][..], None, Some(6), 0.0974),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.docs_url, Some(format!("https://cloud.tencent.com/document/product/1823/{page}")), "{id}");
        assert_eq!(m.prompt.max_length, Some(prompt_max), "{id}");
        assert_eq!(
            (enum_values(&reg, id, "resolution").as_slice(), m.string_default("resolution")),
            (&tiers.iter().map(|t| t.to_string()).collect::<Vec<_>>()[..], tier),
            "{id}"
        );
        assert_eq!(m.ref_inputs.as_ref().and_then(|r| r.roles.get("init")).map(|r| r.max_count), images, "{id}");
        assert_eq!((m.capabilities.text_to_image, m.capabilities.image_to_image), (!id.ends_with("-edit"), images.is_some()), "{id}");
        assert!((m.pricing.base_cost_usd - base).abs() < 1e-9, "{id}: ${base}");
    }
    let size = |id: &str| match reg.get(id).and_then(|m| m.params.get("size")) {
        Some(ParamSpec::Size(s)) => s.clone(),
        other => panic!("{id} size: {other:?}"),
    };
    let SizeSpec::Freeform(hy) = size("tokenhub/hy-image-v3.5") else { panic!("an exact size") };
    assert_eq!((hy.min_width, hy.max_width, hy.multiple_of, hy.max_pixels), (256, 8192, Some(16), Some(4_194_304)));
    assert_eq!(enum_values(&reg, "tokenhub/hy-image-v3.5", "background"), ["transparent"]);
    assert_eq!(reg.get("tokenhub/hy-image-v3.5").unwrap().extra_allowlist, ["footnote", "generation_mode"]);
    let long = reg.get("tokenhub/kling-image-v4-long").unwrap().ref_inputs.clone().unwrap();
    assert_eq!(long.max_total, 3);
    for role in ["style", "subject"] {
        assert_eq!(
            (long.roles[role].max_count, long.roles[role].not_with.as_slice()),
            (1, &["init".to_string()][..]),
            "{role}: a web page's, not a product page's"
        );
    }
    for id in ["tokenhub/minimax-image-h3", "tokenhub/minimax-image-h3-highspeed"] {
        let SizeSpec::Freeform(s) = size(id) else { panic!("{id}: an exact size") };
        assert_eq!((s.min_pixels, s.max_pixels, s.max_aspect), (Some(655_360), Some(16_777_216), Some(3.0)), "{id}");
    }
    for id in ["tokenhub/hidream-image-o1-1.5", "tokenhub/hidream-image-o1-1.5-edit"] {
        let SizeSpec::Enum(s) = size(id) else { panic!("{id}: seven sizes") };
        assert_eq!(s.values, [(2048, 2048), (2304, 1728), (1728, 2304), (2560, 1440), (1440, 2560), (2496, 1664), (1664, 2496)], "{id}");
    }
}

/// MAGI v2 on TokenHub (`POST /v1/wand/magi-video/generation`): "支持 4 ~ 30 秒",
/// "当前仅支持 1080p", `aspectRatio` required ("宽:高"), "单条 ≤ 15000 字符", "传 0 ~ 4294967295 表示
/// 固定种子", "generateAudio … 默认 true", "参考图最多 10 张" by "公网 HTTPS URL" (so
/// uploads are published), "暂不支持首帧 / 尾帧参数". "50000 tokens/秒 | 0.5 元/秒".
/// @see <https://cloud.tencent.com/document/product/1823/142075> (2026-12-23)
/// @see <https://cloud.tencent.com/document/product/1823/130055> (2026-12-23)
#[test]
fn tokenhub_magi_v2_is_carried_with_its_documented_contract() {
    let reg = registry();
    let id = "tokenhub/magi-video-v2";
    let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
    assert_eq!(m.docs_url.as_deref(), Some("https://cloud.tencent.com/document/product/1823/142075"));
    match m.params.get("duration_seconds") {
        Some(ParamSpec::Int(d)) => assert_eq!((d.min, d.max, d.default), (Some(4), Some(30), Some(5))),
        other => panic!("{id} duration_seconds: {other:?}"),
    }
    assert_eq!(enum_values(&reg, id, "resolution"), ["1080p"]);
    assert_eq!((m.string_default("aspect_ratio"), m.prompt.max_length), (Some("16:9"), Some(15000)));
    assert!(matches!(m.params.get("audio"), Some(ParamSpec::Bool(b)) if b.default == Some(true)));
    assert!(matches!(m.params.get("seed"), Some(ParamSpec::Seed(s)) if (s.min, s.max) == (0, 4_294_967_295)));
    let refs = m.ref_inputs.as_ref().expect("refs");
    assert!(!refs.data_uri, "TokenHub fetches them by URL");
    assert_eq!((refs.max_total, refs.roles.len(), refs.roles["reference"].max_count), (10, 1, 10));
    assert!((m.pricing.base_cost_usd - 0.3745).abs() < 1e-9, "5 s at ¥0.5/s");
}

/// Tencent's 3D models on TokenHub (`POST /v1/api/3d/submit`, `/query`). Hy3D
/// 3.6: "最多支持1024个 utf-8 字符", "范围是 [1000, 2000000]" (litegen reads back up to
/// 1.3 million faces, and asks for 500,000 unless told), `tex_res` "2k、4k、8k，默认 4k"
/// (flash: "2k、4k"). PolyGen: one image, "面数范围100 ~ 60000，默认为 20000", "triangle
/// quadrilateral". In credits of ¥0.12: 50 (text, textured), 30 on flash, 10 and 8.
/// @see <https://cloud.tencent.com/document/product/1823/141364> (2026-12-23)
/// @see <https://cloud.tencent.com/document/product/1823/142355> (2026-12-23)
/// @see <https://cloud.tencent.com/document/product/1823/141535> (2026-12-23)
/// @see <https://cloud.tencent.com/document/product/1823/141651> (2026-12-23)
/// @see <https://cloud.tencent.com/document/product/1823/130055> (2026-12-23)
#[test]
fn tokenhub_3d_rows_are_carried_with_their_documented_contracts() {
    let reg = registry();
    for (id, page, text, prompt_max, faces, textures, containers, base) in [
        ("tokenhub/hy-3d-3.6", 141364, true, 1024, (1000, 1_300_000, 500_000), &[2048, 4096, 8192][..], &["glb", "fbx", "usdz"][..], 0.8992),
        ("tokenhub/hy-3d-3.6-flash", 142355, true, 1024, (1000, 1_300_000, 500_000), &[2048, 4096][..], &["glb", "fbx", "usdz"][..], 0.5395),
        ("tokenhub/hy-3d-polygen-image-3.0", 141535, false, 0, (100, 60_000, 20_000), &[][..], &["glb", "fbx", "obj"][..], 0.1798),
        ("tokenhub/hy-3d-polygen-flash-image-3.0", 141651, false, 0, (100, 60_000, 20_000), &[][..], &["glb", "fbx", "obj"][..], 0.1439),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.docs_url, Some(format!("https://cloud.tencent.com/document/product/1823/{page}")), "{id}");
        assert_eq!((m.capabilities.text_to_3d, m.capabilities.multiview_to_3d, m.capabilities.image_to_3d), (text, text, true), "{id}");
        assert_eq!(m.prompt.max_length, Some(prompt_max), "{id}");
        let int = |param: &str| match m.params.get(param) {
            Some(ParamSpec::Int(s)) => (s.min, s.max, s.default, s.values.clone()),
            None => (None, None, None, Vec::new()),
            other => panic!("{id} {param}: {other:?}"),
        };
        let (min, max, default, _) = int("target_polycount");
        assert_eq!((min, max, default), (Some(faces.0), Some(faces.1), Some(faces.2)), "{id}");
        assert_eq!(int("texture_resolution").3, textures, "{id}");
        assert_eq!(m.output_formats_spec().map(|s| s.enum_values), Some(containers.iter().map(|c| c.to_string()).collect()), "{id}");
        assert!((m.pricing.base_cost_usd - base).abs() < 1e-9, "{id}: ${base}");
        let refs = m.ref_inputs.as_ref().expect("refs");
        assert_eq!((refs.roles["init"].required, refs.data_uri), (!text, text), "{id}: PolyGen takes only a link");
    }
    let hy3d = reg.get("tokenhub/hy-3d-3.6").unwrap();
    assert_eq!(hy3d.extra_allowlist, ["style", "seam_less", "tex_fmt", "bake_lighting", "ao_strength"]);
    assert_eq!(
        reg.get("tokenhub/hy-3d-3.6-flash").unwrap().extra_allowlist,
        ["style", "seam_less", "tex_fmt", "bake_lighting", "ao_strength", "face_strict_mode"]
    );
}

/// Kling Omni resold on TokenHub (`POST /v1/wand/kling/omni-video`): "model … 取值：
/// kling-video-v4、kling-video-v3-omni、kling-video-o1"; resolution "V3 Omni 另支持 4k" (O1
/// 720p / 1080p); aspect_ratio "V3 Omni / O1：16:9 / 9:16 / 1:1，默认 16:9"; duration "V3
/// Omni：3~15；O1：3~10（O1 仅用首帧且无其他参考时仅支持 5 / 10）"; audio "V3 Omni：native /
/// original / off … O1：original / off" (original keeps a reference video's sound,
/// which litegen does not send). Carried with text, first/last frames and
/// reference images ("参考图与元素数量：无参考视频时总数 ≤ 7"; "O1 使用首尾帧时不可再加参考图与元素"),
/// at the "无参考视频" prices: V3 Omni silent ¥0.6 / ¥0.8 / ¥3, with sound ¥0.8 / ¥1 /
/// ¥3; O1 ¥0.6 / ¥0.8 per second.
/// @see <https://cloud.tencent.com/document/product/1823/135742> (2026-12-23)
/// @see <https://cloud.tencent.com/document/product/1823/130055> (2026-12-23)
#[test]
fn tokenhub_kling_omni_rows_are_carried_with_frames_and_references() {
    let reg = registry();
    for (id, max, res, audio) in
        [("tokenhub/kling-video-v3-omni", 15, &["720p", "1080p", "4k"][..], true), ("tokenhub/kling-video-o1", 10, &["720p", "1080p"][..], false)]
    {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(m.capabilities.text_to_video && m.capabilities.image_to_video, "{id}");
        match m.params.get("duration_seconds") {
            Some(ParamSpec::Int(d)) => assert_eq!((d.min, d.max, d.default), (Some(3), Some(max), Some(5)), "{id}"),
            other => panic!("{id}: {other:?}"),
        }
        assert_eq!(enum_values(&reg, id, "resolution"), res, "{id}");
        assert_eq!(m.params.contains_key("audio"), audio, "{id}");
        assert!((m.pricing.base_cost_usd - 0.4495).abs() < 1e-9, "{id}: 5 s at 720p silent, ¥0.6/s");
        let refs = m.ref_inputs.as_ref().expect("refs");
        let reference = refs.roles.get("reference").unwrap_or_else(|| panic!("{id} takes reference images"));
        assert_eq!((refs.max_total, reference.max_count), (7, 7), "{id}");
        assert_eq!(m.string_default("aspect_ratio"), Some("16:9"), "{id}: required without a first frame");
    }
}

/// P-Image on Ideogram v2 (`/v2/image/generate/p-image-ideogram`, JSON):
/// quality "very_low" … "very_high" ("Defaults to `medium`"), resolution
/// "1k" | "2k" ("Defaults to `1k`"), 15 aspect ratios, seed; text to image
/// only. Ideogram's price page (rendered 2026-11-04): "P-Image Ideogram Very
/// Low 1K … US $0.003" through "Very High 2K … US $0.066".
/// @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (2026-11-04)
/// @see <https://ideogram.ai/pricing/?pricing_tab=api> (rendered 2026-11-04)
#[test]
fn ideogram_p_image_is_carried_with_ideograms_contract() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    let reg = registry();
    let id = "ideogram/p-image-ideogram";
    let m = reg.get(id).expect("ideogram/p-image-ideogram missing");
    assert!(m.capabilities.text_to_image && !m.capabilities.image_to_image);
    assert_eq!(m.prompt.max_length, Some(10000));
    assert_eq!(enum_values(&reg, id, "quality"), ["very_low", "low", "medium", "high", "very_high"]);
    assert_eq!(enum_values(&reg, id, "resolution"), ["1K", "2K"]);
    assert_eq!(aspect_ratios(&reg, id).len(), 15);
    assert!(m.ref_inputs.is_none(), "text to image only");
    let price = |quality: Option<&str>, resolution: Option<&str>| {
        let mut req = serde_json::json!({ "model": id, "prompt": "x" });
        if let Some(q) = quality {
            req["quality"] = q.into();
        }
        if let Some(r) = resolution {
            req["resolution"] = r.into();
        }
        let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
        unit_price_usd(m, &PriceFacts::new(m, &base, &req))
    };
    assert!((price(None, None) - 0.01).abs() < 1e-9, "medium, 1K by default");
    for (q, one, two) in [("very_low", 0.003, 0.006), ("low", 0.0075, 0.015), ("medium", 0.01, 0.02), ("high", 0.015, 0.03), ("very_high", 0.033, 0.066)] {
        assert!((price(Some(q), Some("1K")) - one).abs() < 1e-9, "{q} 1K");
        assert!((price(Some(q), Some("2K")) - two).abs() < 1e-9, "{q} 2K");
    }
}

/// The video models Ideogram resells on v2 ("Each model has one endpoint,
/// `POST /v2/video/generate/{model}`", polled at `GET /v2/generations/
/// {generation_id}`), carried as Ideogram routes (the hub-route policy,
/// 2026-11-04):
/// - Kling 3.0 Standard: prompt ≤ 2,000, duration 3–15, aspect 16x9 | 9x16 |
///   1x1, generate_audio, negative_prompt; "1080p | silent $0.084, audio $0.126"
///   a second.
/// - MiniMax H3 (Hailuo 3): duration 5–15, resolution 480P | 768P | 2K | 4K
///   (default 2K), six aspects; $0.05 / $0.08 / $0.13 / $0.16 a second; "The
///   first five reference images are free; each one after that adds US $0.04".
/// - Seedance 2.0: prompt ≤ 2,000, duration 4–15, 480p | 720p, six aspects or
///   auto; $0.07 / $0.16 a second.
/// - Seedance 2.5: prompt ≤ 30,000, duration 4–30, 480p | 720p | 1080p;
///   $0.103 / $0.231 / $0.614 a second.
/// - Kling 4.0 (its endpoint documented by 2026-12-23): prompt ≤ 11,000,
///   duration 3–30 (default 10), 720p | 1080p (the default), 16x9 | 9x16 | 1x1 |
///   21x9, up to 10 frames and reference images together; "Every video has
///   sound."; $0.157 / $0.235 a second.
///
/// @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (2026-12-23)
/// @see <https://ideogram.ai/api/usage-pricing/catalog> (2026-12-23)
#[test]
fn ideogram_video_resales_are_carried_with_ideograms_contract() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    let reg = registry();
    // (id, prompt max, aspects, resolutions, duration (min, max), references, audio, base)
    for (id, prompt_max, aspects, resolutions, (min, max), references, audio, base) in [
        ("ideogram/kling-3-standard", 2000, &["16:9", "9:16", "1:1"][..], &[][..], (3, 15), 0, true, 0.42),
        ("ideogram/kling-4", 11000, &["16:9", "9:16", "1:1", "21:9"][..], &["720p", "1080p"][..], (3, 30), 10, false, 2.35),
        ("ideogram/minimax-h3", 2000, &["21:9", "16:9", "4:3", "1:1", "3:4", "9:16"][..], &["480P", "768P", "2K", "4K"][..], (5, 15), 9, false, 0.65),
        ("ideogram/seedance-2", 2000, &["21:9", "16:9", "4:3", "1:1", "3:4", "9:16"][..], &["480p", "720p"][..], (4, 15), 9, true, 0.8),
        ("ideogram/seedance-2-5", 30000, &["21:9", "16:9", "4:3", "1:1", "3:4", "9:16"][..], &["480p", "720p", "1080p"][..], (4, 30), 9, true, 1.155),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.media_type, litegen::capabilities::MediaType::Video, "{id}");
        assert!(m.capabilities.text_to_video && m.capabilities.image_to_video, "{id}");
        let page = format!("https://developer.ideogram.ai/v2/api-reference/video/generate/{}", id.trim_start_matches("ideogram/"));
        assert_eq!(m.docs_url.as_deref(), Some(page.as_str()), "{id}: one page a model since 2026-12");
        assert_eq!(m.prompt.max_length, Some(prompt_max), "{id}");
        assert_eq!(aspect_ratios(&reg, id), aspects, "{id}");
        assert_eq!(enum_values(&reg, id, "resolution"), resolutions, "{id}");
        match m.params.get("duration_seconds") {
            Some(ParamSpec::Int(d)) => {
                let default = if id == "ideogram/kling-4" { 10 } else { 5 };
                assert_eq!((d.min, d.max, d.default), (Some(min), Some(max), Some(default)), "{id}")
            }
            other => panic!("{id} duration_seconds: {other:?}"),
        }
        assert_eq!(m.params.contains_key("audio"), audio, "{id}: generate_audio");
        let roles = &m.ref_inputs.as_ref().unwrap().roles;
        assert_eq!((roles["first_frame"].max_count, roles["last_frame"].max_count), (1, 1), "{id}: image and end_image");
        assert_eq!(roles.get("reference").map_or(0, |r| r.max_count), references, "{id}: reference_images");
        assert!((m.pricing.base_cost_usd - base).abs() < 1e-9, "{id}: {} (want {base})", m.pricing.base_cost_usd);
        assert!(!m.extra_allowlist.iter().any(|k| k == "webhook_url"), "{id}: litegen fires its own webhooks");
    }
    let price = |id: &str, params: serde_json::Value, references: usize| {
        let m = reg.get(id).unwrap();
        let mut req = serde_json::json!({ "model": id, "prompt": "x" });
        req.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
        req["reference_images"] =
            (0..references).map(|i| serde_json::json!({ "type": "url", "value": format!("https://e.com/{i}.png"), "role": "reference" })).collect();
        let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
        unit_price_usd(m, &PriceFacts::new(m, &base, &req))
    };
    use serde_json::json as j;
    for (id, params, references, usd) in [
        ("ideogram/kling-3-standard", j!({ "audio": true, "duration_seconds": 10 }), 0, 1.26),
        ("ideogram/minimax-h3", j!({ "resolution": "480P" }), 0, 0.25),
        ("ideogram/minimax-h3", j!({ "resolution": "4K", "duration_seconds": 10 }), 7, 1.68),
        ("ideogram/minimax-h3", j!({}), 5, 0.65),
        ("ideogram/seedance-2", j!({ "resolution": "480p", "duration_seconds": 15 }), 0, 1.05),
        ("ideogram/seedance-2-5", j!({ "resolution": "1080p", "duration_seconds": 30 }), 0, 18.42),
        ("ideogram/kling-4", j!({ "duration_seconds": 30 }), 10, 7.05),
        ("ideogram/kling-4", j!({ "resolution": "720p", "duration_seconds": 3 }), 0, 0.471),
    ] {
        let got = price(id, params.clone(), references);
        assert!((got - usd).abs() < 1e-9, "{id} {params} + {references} refs: {got} (want {usd})");
    }
}

/// Nano Banana resold on Ideogram v2 (`/v2/image/generate/nano-banana-2` and
/// `nano-banana-pro`, multipart): "with up to 10 source images" (models.md; the
/// spec says 14, and the stricter one holds), aspect_ratio "auto","1:1",…
/// (2: + "4:1","1:4","8:1","1:8"), "resolution_tier … 1K, 2K, 4K". Ideogram's
/// price (rendered): "Nano Banana 2 Generate 1K | US $0.0672", 2K $0.1008, 4K
/// $0.1512; "Nano Banana Pro Generate 1K | US $0.1344", 2K $0.1344, 4K $0.24.
/// Nano Banana 3 (2026-12-27) also takes a `background`, and an 8K tier, which is
/// off litegen's scale.
/// @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (2026-12-27)
/// @see <https://ideogram.ai/pricing/?pricing_tab=api> (rendered 2026-11-03)
#[test]
fn ideogram_resold_nano_banana_rows_are_carried() {
    let reg = registry();
    for (id, base, four_k, ratios) in [
        ("ideogram/nano-banana-2", 0.0672, 0.1512, 14),
        // The catalog's `nano_banana_2_1_generation` entries: 0.0336, 0.0504, 0.0756 (2026-12-23).
        ("ideogram/nano-banana-2-1", 0.0336, 0.0756, 14),
        // The catalog's `nano_banana_3_generation` entries: 0.04, 0.06, 0.12 (2026-12-27).
        ("ideogram/nano-banana-3", 0.04, 0.12, 14),
        ("ideogram/nano-banana-pro", 0.1344, 0.24, 10),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!((m.pricing.base_cost_usd - base).abs() < 1e-9, "{id}: 1K ${base}");
        assert!(
            m.pricing
                .variable_pricing
                .iter()
                .any(|r| r.when.get("resolution") == Some(&serde_json::json!("4K")) && r.usd.is_some_and(|u| (u - four_k).abs() < 1e-9)),
            "{id}: 4K ${four_k}"
        );
        assert_eq!(enum_values(&reg, id, "resolution"), ["1K", "2K", "4K"], "{id}");
        assert_eq!(aspect_ratios(&reg, id).len(), ratios, "{id}");
        assert_eq!(m.ref_inputs.as_ref().map(|r| r.max_total), Some(10), "{id}");
        let backgrounds = if id == "ideogram/nano-banana-3" { vec!["transparent", "opaque"] } else { vec![] };
        assert_eq!(enum_values(&reg, id, "background"), backgrounds, "{id}");
    }
    assert!((quote_with_roles(&reg, "ideogram/nano-banana-3", serde_json::json!({ "resolution": "2K" }), &["init", "reference"]) - 0.06).abs() < 1e-9);
}

/// FLUX 3.1 Image, direct (`POST /v1/flux-3.1-image`, `Flux31ImageInputs`) and
/// on Replicate (`black-forest-labs/flux-3.1-image`, an official model served
/// versionless), the same contract on both:
/// - `images` "up to 10 (9 with `mask`)"; `mask` "white may change, black is kept";
/// - `aspect_ratio` 15 ratios (or `auto`, the default); `resolution` `1MP` …
///   `uhd`, of which `1k`, `2k`, `4k` and `2MP` (1.5K on both price lists) are on
///   litegen's scale;
/// - `width` x `height` "250000 to 16822272 pixels, aspect ratio within 8:1"
///   (a side of at least 177 px);
/// - `mode` fast | quality (default); `grounding` auto | force | off (default);
/// - `bounding_boxes` "at most 32 boxes"; `output_format` jpeg | png, and webp on
///   Replicate; no seed, steps or guidance.
///
/// Price per image by output size and mode, "Sizes between tiers are billed at the
/// nearest tier (for example, a 5 MP image is billed at the 2K price)", "1K≈1 MP,
/// 1.5K≈2 MP, 2K≈4 MP, 2.5K≈8 MP, 3.5K≈12 MP, 4K≈16 MP": quality $0.03, $0.042,
/// $0.06, $0.13, $0.203, $0.28; fast $0.015, $0.024, $0.04, $0.066, $0.089, $0.11.
/// The list price: BFL takes 25% off until December 31, 2026.
/// `match_first_image` is not offered: its price follows an image the quote
/// hasn't read (a caller sends that size instead).
/// @see <https://docs.bfl.ml/api-reference/utility/generate-an-image-with-flux-3-1.md> (2026-12-23)
/// @see <https://docs.bfl.ml/flux_3_1/flux31_image_overview.md> (2026-12-23)
/// @see <https://bfl.ai/pricing> (2026-12-23)
/// @see <https://replicate.com/black-forest-labs/flux-3.1-image/api/schema> (2026-12-23)
#[test]
fn flux_3_1_image_rows_are_carried_with_their_documented_contract() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    use litegen::capabilities::schema::SizeSpec;
    use litegen::capabilities::{LayoutKind, MaskConvention, RegionInput};
    let reg = registry();
    for (id, page, formats) in [
        ("bfl/flux-3.1-image", "https://docs.bfl.ml/api-reference/utility/generate-an-image-with-flux-3-1", &["png", "jpeg"][..]),
        ("replicate/flux-3.1-image", "https://replicate.com/black-forest-labs/flux-3.1-image/api/schema", &["png", "webp", "jpeg"][..]),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.docs_url.as_deref(), Some(page), "{id}");
        assert!(m.capabilities.text_to_image && m.capabilities.image_to_image && m.capabilities.inpainting, "{id}: generate, edit or mask");
        assert_eq!(enum_values(&reg, id, "resolution"), ["1K", "1.5K", "2K", "4K"], "{id}");
        assert_eq!(enum_values(&reg, id, "quality"), ["quality", "fast"], "{id}: BFL's `mode`");
        assert_eq!(enum_values(&reg, id, "output_format"), formats, "{id}");
        assert_eq!(
            aspect_ratios(&reg, id),
            ["21:9", "2:1", "16:9", "3:2", "7:5", "4:3", "5:4", "1:1", "4:5", "3:4", "5:7", "2:3", "9:16", "1:2", "9:21"],
            "{id}"
        );
        for k in ["seed", "steps", "guidance_scale", "negative_prompt", "style"] {
            assert!(!m.params.contains_key(k), "{id} declares no {k}");
        }
        match m.params.get("size") {
            Some(ParamSpec::Size(SizeSpec::Freeform(s))) => {
                assert_eq!((s.min_width, s.min_height, s.multiple_of), (177, 177, None), "{id}");
                assert_eq!((s.min_pixels, s.max_pixels, s.max_aspect), (Some(250_000), Some(16_822_272), Some(8.0)), "{id}");
                // The longest side both bounds allow: 11600 x 1450 is 8:1 and 16,820,000 pixels.
                assert_eq!((s.max_width, s.max_height), (11600, 11600), "{id}");
            }
            other => panic!("{id} size: {other:?}"),
        }
        match (m.params.get("layout"), m.params.get("region")) {
            (Some(ParamSpec::Layout(l)), Some(ParamSpec::Region(r))) => {
                assert_eq!((l.kinds.as_slice(), l.max_items), ([LayoutKind::Object, LayoutKind::Text].as_slice(), 32), "{id}: at most 32 boxes");
                assert_eq!(r.input, RegionInput::Mask, "{id}");
            }
            other => panic!("{id} layout / region: {other:?}"),
        }
        let refs = m.ref_inputs.as_ref().expect("refs");
        assert_eq!((refs.max_total, refs.roles["init"].max_count, refs.roles["mask"].max_count), (10, 10, 1), "{id}: the mask counts as image 10");
        assert_eq!(refs.roles["mask"].convention, Some(MaskConvention::WhiteEdits), "{id}");
        let served = serde_json::to_value(m).unwrap();
        assert_eq!(served["extra_params"]["grounding"]["enum_values"], serde_json::json!(["off", "auto", "force"]), "{id}");
        assert_eq!(served["extra_params"]["grounding"]["default"], "off", "{id}");
        let price = |params: serde_json::Value| {
            let mut req = serde_json::json!({ "model": id, "prompt": "x" });
            req.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
            let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
            unit_price_usd(m, &PriceFacts::new(m, &base, &req))
        };
        for (params, quality, fast) in [
            (serde_json::json!({}), 0.03, 0.015),
            (serde_json::json!({ "resolution": "1.5K" }), 0.042, 0.024),
            (serde_json::json!({ "resolution": "2K" }), 0.06, 0.04),
            (serde_json::json!({ "resolution": "4K" }), 0.28, 0.11),
            (serde_json::json!({ "size": "512x512" }), 0.03, 0.015),
            (serde_json::json!({ "size": "1024x1024" }), 0.03, 0.015),
            (serde_json::json!({ "size": "1536x1024" }), 0.042, 0.024),
            (serde_json::json!({ "size": "1920x1080" }), 0.042, 0.024),
            // "a 5 MP image is billed at the 2K price"
            (serde_json::json!({ "size": "2500x2000" }), 0.06, 0.04),
            (serde_json::json!({ "size": "3840x2160" }), 0.13, 0.066),
            (serde_json::json!({ "size": "4000x3000" }), 0.203, 0.089),
            (serde_json::json!({ "size": "4096x4096" }), 0.28, 0.11),
            // A size wins over a tier, as width and height do.
            (serde_json::json!({ "size": "1024x1024", "resolution": "4K" }), 0.03, 0.015),
        ] {
            let got = price(params.clone());
            assert!((got - quality).abs() < 1e-9, "{id} {params}: {got} (want {quality})");
            let mut params = params;
            params["quality"] = "fast".into();
            let got = price(params.clone());
            assert!((got - fast).abs() < 1e-9, "{id} {params}: {got} (want {fast})");
        }
    }
}

// ─── replicate: BFL's other models, 2026-12-23 ──────────────────────────────

/// BFL's current models on Replicate, each an official model served versionless
/// and carried beside BFL's and fal's own routes (a hub's route is carried
/// whether or not the vendor is carried direct). Skipped since 2026-09-11 as
/// "BFL direct and fal cover it". From each model's `api/schema` page:
/// - FLUX.2 [pro] / [max]: "$0.015 per run + $0.015 per input image megapixel +
///   $0.015 per output image megapixel" / $0.04 + $0.03 + $0.03; [flex] $0.06 a
///   megapixel in and out; `resolution` "1 MP", "2 MP", "4 MP"; "Maximum 8 images"
///   ([flex] 10);
/// - FLUX.2 [dev]: $0.012 a megapixel in and out, $0.014 without `go_fast`;
///   "Maximum 5 images"; no resolution;
/// - FLUX.2 [klein] 9B / 4B: $0.015 / $0.001 an output megapixel, $0.002 / $0.001
///   an input one; `output_megapixels` "1", "2", "4"; "Maximum 5 images";
/// - FLUX.1 Kontext [pro] / [max] $0.04 / $0.08, FLUX1.1 [pro] ultra $0.06 and
///   FLUX.1 Fill [pro] $0.05 an image, each with one image.
///
/// An image given counts as one megapixel: its size isn't known at the quote.
/// @see <https://replicate.com/black-forest-labs/flux-2-pro/api/schema> (2026-12-23)
/// @see <https://replicate.com/black-forest-labs/flux-2-klein-9b/api/schema> (2026-12-23)
/// @see <https://replicate.com/black-forest-labs/flux-kontext-pro/api/schema> (2026-12-23)
#[test]
fn replicate_carries_bfls_other_models_with_their_own_contracts() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    let reg = registry();
    let flux_2 = ["1:1", "16:9", "3:2", "2:3", "4:5", "5:4", "9:16", "3:4", "4:3"];
    let klein = ["1:1", "16:9", "9:16", "3:2", "2:3", "4:3", "3:4", "5:4", "4:5", "21:9", "9:21"];
    let kontext = ["1:1", "16:9", "9:16", "4:3", "3:4", "3:2", "2:3", "4:5", "5:4", "21:9", "9:21", "2:1", "1:2"];
    let ultra = ["21:9", "16:9", "3:2", "4:3", "5:4", "1:1", "4:5", "3:4", "2:3", "9:16", "9:21"];
    // (id, its price, the 1.5K and 2K prices where it has tiers, its image role and most images, what each adds, ratios)
    type Row<'a> = (&'a str, f64, Option<(f64, f64)>, (&'a str, usize), f64, &'a [&'a str]);
    let rows: [Row; 10] = [
        ("flux-2-pro", 0.03, Some((0.045, 0.075)), ("init", 8), 0.015, &flux_2),
        ("flux-2-max", 0.07, Some((0.1, 0.16)), ("init", 8), 0.03, &flux_2),
        ("flux-2-flex", 0.06, Some((0.12, 0.24)), ("init", 10), 0.06, &flux_2),
        ("flux-2-dev", 0.012, None, ("init", 5), 0.012, &flux_2),
        ("flux-2-klein-9b", 0.015, Some((0.03, 0.06)), ("init", 5), 0.002, &klein),
        ("flux-2-klein-4b", 0.001, Some((0.002, 0.004)), ("init", 5), 0.001, &klein),
        ("flux-kontext-pro", 0.04, None, ("init", 1), 0.0, &kontext),
        ("flux-kontext-max", 0.08, None, ("init", 1), 0.0, &kontext),
        ("flux-1.1-pro-ultra", 0.06, None, ("redux", 1), 0.0, &ultra),
        ("flux-fill-pro", 0.05, None, ("init", 1), 0.0, &[]),
    ];
    for (name, usd, tiers, (role, most), per_image, ratios) in rows {
        let id = format!("replicate/{name}");
        let m = reg.get(&id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.docs_url.as_deref(), Some(format!("https://replicate.com/black-forest-labs/{name}/api/schema").as_str()));
        assert!(m.capabilities.image_to_image && m.prompt.required, "{id}");
        assert_eq!(m.capabilities.text_to_image, name != "flux-fill-pro", "{id}");
        assert_eq!(m.capabilities.inpainting, name == "flux-fill-pro", "{id}");
        let refs = m.ref_inputs.as_ref().unwrap_or_else(|| panic!("{id} takes images"));
        assert_eq!(refs.roles[role].max_count as usize, most, "{id}: {role}");
        assert_eq!(refs.roles[role].required, name == "flux-fill-pro", "{id}: {role}");
        if ratios.is_empty() {
            assert!(!m.params.contains_key("aspect_ratio"), "{id}: the image's own shape");
        } else {
            assert_eq!(aspect_ratios(&reg, &id), ratios, "{id}");
        }
        match tiers {
            Some(_) => assert_eq!(enum_values(&reg, &id, "resolution"), ["1K", "1.5K", "2K"], "{id}"),
            None => assert!(!m.params.contains_key("resolution"), "{id} has no tier"),
        }
        assert!(m.params.contains_key("seed") && m.params.contains_key("output_format"), "{id}");
        let price = |tier: Option<&str>, images: usize, extra: serde_json::Value| {
            let image = serde_json::json!({ "type": "url", "value": "https://x/a.png", "role": role });
            let mut req = serde_json::json!({ "model": id, "prompt": "x", "extra": extra, "reference_images": vec![image; images] });
            if let Some(tier) = tier {
                req["resolution"] = tier.into();
            }
            let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
            unit_price_usd(m, &PriceFacts::new(m, &base, &req))
        };
        let near = |got: f64, want: f64, what: &str| assert!((got - want).abs() < 1e-9, "{id} {what}: {got} (want {want})");
        for n in 0..=most {
            near(price(None, n, serde_json::json!({})), usd + per_image * n as f64, &format!("with {n} images"));
            if name == "flux-2-dev" {
                near(price(None, n, serde_json::json!({ "go_fast": false })), 0.014 * (n + 1) as f64, &format!("not go_fast, with {n} images"));
            }
        }
        if let Some((medium, large)) = tiers {
            near(price(Some("1.5K"), 0, serde_json::json!({})), medium, "at 1.5K");
            near(price(Some("2K"), 1, serde_json::json!({})), large + per_image, "at 2K with an image");
        }
    }
    let flex = reg.get("replicate/flux-2-flex").unwrap();
    assert!(matches!((flex.params.get("steps"), flex.params.get("guidance_scale")),
        (Some(ParamSpec::Int(s)), Some(ParamSpec::Float(g))) if (s.max, s.default, g.min, g.max, g.default) == (Some(50), Some(30), Some(1.5), Some(10.0), Some(4.5))));
}

/// FLUX 3 on Replicate (`black-forest-labs/flux-3`, "early access preview"):
/// `images` "One image opens the clip … Two images start and end it. Three or
/// more (up to 10) become a storyboard — the first starts it, the last ends it,
/// and the rest fall evenly in between": litegen's first and last frame, or
/// evenly spaced keyframes. `duration` "5" … "20", `resolution` 720p | 1080p,
/// `generate_audio`, `draft` ("Drafts are 720p."). $0.17 a second at 720p, $0.29
/// at 1080p, a draft $0.06.
/// @see <https://replicate.com/black-forest-labs/flux-3/api/schema> (2026-12-23)
/// @see <https://replicate.com/black-forest-labs/flux-3/llms.txt> (2026-12-23)
#[test]
fn replicate_flux_3_video_is_carried_with_its_documented_contract() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    use litegen::capabilities::KeyframeTiming;
    let reg = registry();
    let id = "replicate/flux-3-video";
    let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
    assert_eq!(m.docs_url.as_deref(), Some("https://replicate.com/black-forest-labs/flux-3/api/schema"));
    assert!(m.capabilities.text_to_video && m.capabilities.image_to_video && m.prompt.required);
    assert_eq!(enum_values(&reg, id, "resolution"), ["720p", "1080p"]);
    assert_eq!(aspect_ratios(&reg, id), ["21:9", "2:1", "16:9", "4:3", "1:1", "3:4", "9:16"], "no 9:21 here");
    assert!(matches!(m.params.get("duration_seconds"), Some(ParamSpec::Int(d)) if (d.min, d.max, d.default) == (Some(5), Some(20), Some(5))));
    assert!(matches!(m.params.get("audio"), Some(ParamSpec::Bool(a)) if a.default == Some(true)));
    assert!(!m.params.contains_key("seed"));
    let roles = &m.ref_inputs.as_ref().expect("refs").roles;
    assert_eq!((roles["keyframe"].max_count, roles["keyframe"].timing), (10, Some(KeyframeTiming::Even)));
    let mut apart = roles["keyframe"].not_with.clone();
    apart.sort();
    assert_eq!(apart, ["first_frame", "last_frame"], "the storyboard is its own first and last");
    assert!(roles["last_frame"].needs_first_frame, "one image alone opens the clip");
    for (params, usd) in [
        (serde_json::json!({}), 0.85),
        (serde_json::json!({ "duration_seconds": 10, "resolution": "1080p" }), 2.9),
        (serde_json::json!({ "duration_seconds": 10, "extra": { "draft": true } }), 0.6),
    ] {
        let mut req = serde_json::json!({ "model": id, "prompt": "x" });
        req.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
        let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
        let got = unit_price_usd(m, &PriceFacts::new(m, &base, &req));
        assert!((got - usd).abs() < 1e-9, "{params}: {got} (want {usd})");
    }
}

// ─── bfl: video, 2026-12-23 ─────────────────────────────────────────────────

/// FLUX 3.1 Video (`POST /v1/flux-3.1-video`, `Flux31VideoInputs`): "text to
/// video with no media, image to video with `start_frame`, or reference to video
/// with `references` (images, videos and audio); not both. `mode` is fast or
/// quality." Whole seconds 5-20, 8 ratios, `resolution` hd | fhd | qhd | uhd
/// (default hd), 1 to 8 references, always with sound, no seed.
///
/// Price per second of output, by mode, resolution and whether it carries
/// references: quality $0.12 / $0.22 / $0.28 / $0.41, with references $0.13 /
/// $0.23 / $0.30 / $0.44; fast $0.10 / $0.20 / $0.26 / $0.39, with references
/// $0.11 / $0.21 / $0.28 / $0.42. The list price: BFL takes 25% off until
/// January 6, 2027.
/// @see <https://docs.bfl.ml/api-reference/utility/generate-a-video-with-flux-3-1.md> (2026-12-23)
/// @see <https://docs.bfl.ml/release-notes.md> (December 9, 2026)
/// @see <https://bfl.ai/pricing> (2026-12-23)
#[test]
fn bfl_flux_3_1_video_is_carried_with_its_documented_contract() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    let reg = registry();
    let id = "bfl/flux-3.1-video";
    let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
    assert_eq!(m.media_type, MediaType::Video);
    assert_eq!(m.docs_url.as_deref(), Some("https://docs.bfl.ml/api-reference/utility/generate-a-video-with-flux-3-1"));
    assert!(m.capabilities.text_to_video && m.capabilities.image_to_video);
    assert_eq!(enum_values(&reg, id, "resolution"), ["hd", "fhd", "qhd", "uhd"]);
    assert_eq!(aspect_ratios(&reg, id), ["21:9", "2:1", "16:9", "4:3", "1:1", "3:4", "9:16", "9:21"]);
    match m.params.get("duration_seconds") {
        Some(ParamSpec::Int(d)) => assert_eq!((d.min, d.max, d.default), (Some(5), Some(20), Some(5))),
        other => panic!("duration_seconds: {other:?}"),
    }
    for k in ["seed", "audio", "negative_prompt", "fps", "loop"] {
        assert!(!m.params.contains_key(k), "{id} declares no {k}");
    }
    let refs = m.ref_inputs.as_ref().expect("refs");
    assert_eq!((refs.roles["first_frame"].max_count, refs.roles["reference"].max_count), (1, 8));
    assert_eq!(refs.roles["reference"].not_with, ["first_frame"], "\"Cannot be sent together with `start_frame`\"");
    let mut roles: Vec<&String> = refs.roles.keys().collect();
    roles.sort();
    assert_eq!(roles, ["first_frame", "reference"], "\"single opening frame only\"");
    let served = serde_json::to_value(m).unwrap();
    assert_eq!(served["extra_params"]["mode"]["enum_values"], serde_json::json!(["quality", "fast"]));
    let price = |params: serde_json::Value| {
        let mut req = serde_json::json!({ "model": id, "prompt": "x" });
        req.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
        let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
        unit_price_usd(m, &PriceFacts::new(m, &base, &req))
    };
    let image = |role: &str| serde_json::json!([{ "type": "url", "value": "https://x/a.png", "role": role }]);
    for (resolution, quality, fast, quality_refs, fast_refs) in
        [("hd", 0.12, 0.10, 0.13, 0.11), ("fhd", 0.22, 0.20, 0.23, 0.21), ("qhd", 0.28, 0.26, 0.30, 0.28), ("uhd", 0.41, 0.39, 0.44, 0.42)]
    {
        for (mode, plain, with_refs) in [("quality", quality, quality_refs), ("fast", fast, fast_refs)] {
            let req = serde_json::json!({ "resolution": resolution, "duration_seconds": 8, "extra": { "mode": mode } });
            assert!((price(req.clone()) - 8.0 * plain).abs() < 1e-9, "{mode} {resolution}: {}", price(req));
            // A start frame bills at the text rate: "text-only and `start_frame` requests share" it.
            let mut framed = req.clone();
            framed["reference_images"] = image("first_frame");
            assert!((price(framed.clone()) - 8.0 * plain).abs() < 1e-9, "{mode} {resolution} from a frame: {}", price(framed));
            let mut referenced = req.clone();
            referenced["reference_images"] = image("reference");
            assert!((price(referenced.clone()) - 8.0 * with_refs).abs() < 1e-9, "{mode} {resolution} with a reference: {}", price(referenced));
        }
    }
    assert!((m.pricing.base_cost_usd - 0.60).abs() < 1e-9, "5 s at hd, quality");
}

/// FLUX 3 Video (`POST /v1/flux-3-video`): `mode` t2v, or i2v with `keyframes`
/// ("one to ten total … `[seconds, image]` pairs"), whole seconds 5-20, 8
/// ratios, `resolution` hd | fhd | qhd | uhd, `generate_audio` (default true)
/// and `draft` ("Drafts always render at `hd`"). No seed.
///
/// Price per second of output: $0.15 / $0.24 / $0.28 / $0.41, a draft $0.06.
/// @see <https://docs.bfl.ml/api-reference/utility/generate-a-video-with-flux-3.md> (2026-12-23)
/// @see <https://docs.bfl.ml/flux_3/flux3_video.md> (2026-12-23)
/// @see <https://bfl.ai/pricing> (2026-12-23)
#[test]
fn bfl_flux_3_video_is_carried_with_its_documented_contract() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    use litegen::capabilities::KeyframeTiming;
    let reg = registry();
    let id = "bfl/flux-3-video";
    let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
    assert_eq!(m.media_type, MediaType::Video);
    assert_eq!(m.docs_url.as_deref(), Some("https://docs.bfl.ml/api-reference/utility/generate-a-video-with-flux-3"));
    assert!(m.capabilities.text_to_video && m.capabilities.image_to_video);
    assert_eq!(enum_values(&reg, id, "resolution"), ["hd", "fhd", "qhd", "uhd"]);
    assert_eq!(aspect_ratios(&reg, id), ["21:9", "2:1", "16:9", "4:3", "1:1", "3:4", "9:16", "9:21"]);
    match (m.params.get("duration_seconds"), m.params.get("audio")) {
        (Some(ParamSpec::Int(d)), Some(ParamSpec::Bool(a))) => {
            assert_eq!((d.min, d.max, d.default), (Some(5), Some(20), Some(5)));
            assert_eq!(a.default, Some(true), "generate_audio defaults to true");
        }
        other => panic!("duration_seconds / audio: {other:?}"),
    }
    assert!(!m.params.contains_key("seed"));
    let refs = m.ref_inputs.as_ref().expect("refs");
    assert_eq!((refs.max_total, refs.roles["keyframe"].max_count, refs.roles["keyframe"].timing), (10, 10, Some(KeyframeTiming::Any)));
    assert_eq!((refs.roles["first_frame"].max_count, refs.roles["last_frame"].max_count), (1, 1));
    assert!(!refs.roles["last_frame"].needs_first_frame, "a `[seconds, image]` pair pins any frame alone");
    let price = |params: serde_json::Value| {
        let mut req = serde_json::json!({ "model": id, "prompt": "x" });
        req.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
        let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
        unit_price_usd(m, &PriceFacts::new(m, &base, &req))
    };
    for (params, usd) in [
        (serde_json::json!({}), 0.75),
        (serde_json::json!({ "duration_seconds": 10 }), 1.5),
        (serde_json::json!({ "duration_seconds": 10, "resolution": "fhd" }), 2.4),
        (serde_json::json!({ "duration_seconds": 10, "resolution": "qhd" }), 2.8),
        (serde_json::json!({ "duration_seconds": 10, "resolution": "uhd" }), 4.1),
        (serde_json::json!({ "duration_seconds": 10, "extra": { "draft": true } }), 0.6),
        (serde_json::json!({ "duration_seconds": 10, "extra": { "draft": false } }), 1.5),
    ] {
        let got = price(params.clone());
        assert!((got - usd).abs() < 1e-9, "{params}: {got} (want {usd})");
    }
}

/// FLUX 3 Video's continuation (`mode: v2v`), a litegen `extend` operation:
/// "the generated clip carries on from your video's final frames". The source
/// is an "mp4 as a public URL or base64, ≤ 50 MB, ≤ 15s"; "`duration` here is the
/// length of the **new** segment", 5 to 15 whole seconds, and only it comes back
/// ("The source and its continuation cut together" is a step of BFL's own
/// example). Resolutions, ratios, sound and `draft` as on bfl/flux-3-video. Per
/// second of output: $0.21 / $0.27 / $0.31 / $0.45, a draft $0.12.
/// @see <https://docs.bfl.ml/api-reference/utility/generate-a-video-with-flux-3.md> (2026-12-23)
/// @see <https://docs.bfl.ml/cookbook/video_edit_recast_continue.md> (2026-12-23)
/// @see <https://bfl.ai/pricing> (2026-12-23)
#[test]
fn bfl_flux_3_extend_video_is_carried_with_its_documented_contract() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    use litegen::capabilities::{ExtendOutput, ModelTask};
    let reg = registry();
    let id = "bfl/flux-3-extend-video";
    let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
    assert_eq!((m.media_type, m.task), (MediaType::Video, ModelTask::Extend));
    assert_eq!(m.docs_url.as_deref(), Some("https://docs.bfl.ml/api-reference/utility/generate-a-video-with-flux-3"));
    match m.params.get("source_video") {
        Some(ParamSpec::SourceVideo(s)) => assert_eq!(
            (s.formats.as_slice(), s.max_duration_s, s.own_generations_only, s.extend_output),
            (&["mp4".to_string()][..], Some(15.0), false, Some(ExtendOutput::Added))
        ),
        other => panic!("source_video: {other:?}"),
    }
    assert_eq!(enum_values(&reg, id, "direction"), ["forward"]);
    assert!(matches!(m.params.get("duration_seconds"), Some(ParamSpec::Int(d)) if (d.min, d.max, d.default) == (Some(5), Some(15), Some(5))));
    let video = reg.get("bfl/flux-3-video").expect("bfl/flux-3-video");
    let (this, text) = (serde_json::to_value(m).unwrap(), serde_json::to_value(video).unwrap());
    for field in ["resolution", "aspect_ratio", "audio"] {
        assert_eq!(this["params"][field], text["params"][field], "{field}: as on bfl/flux-3-video");
    }
    assert_eq!(this["extra_params"], text["extra_params"]);
    assert!(m.prompt.required && m.ref_inputs.is_none(), "a prompt and the clip, no images");
    for (params, usd) in [
        (serde_json::json!({}), 1.05),
        (serde_json::json!({ "duration_seconds": 10, "resolution": "fhd" }), 2.7),
        (serde_json::json!({ "duration_seconds": 10, "resolution": "qhd" }), 3.1),
        (serde_json::json!({ "duration_seconds": 10, "resolution": "uhd" }), 4.5),
        (serde_json::json!({ "duration_seconds": 10, "extra": { "draft": true } }), 1.2),
    ] {
        let mut req = serde_json::json!({ "model": id, "prompt": "x" });
        req.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
        let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
        let got = unit_price_usd(m, &PriceFacts::new(m, &base, &req));
        assert!((got - usd).abs() < 1e-9, "{params}: {got} (want {usd})");
    }
}

// ─── xAI: Grok Imagine direct, read 2026-12-23 ───────────────────────────────

/// Grok Imagine Image 2.0 and 1.0 (`POST /v1/images/generations`, or `/edits`
/// with images). `aspect_ratio` is `ImageAspectRatio` less `auto`, which is
/// what leaving it out means; `resolution` "1k" | "2k" | "1.5k", 1K by default.
/// `quality` is `low` or `medium`, and "only supported for
/// `grok-imagine-image-2.0`": `auto`, xAI's default, is billed at whatever
/// quality xAI then serves, so it isn't offered and `low` is always named.
/// "Use up to five source images for a single image edit."
///
/// 1.0 is held to the narrower of what xAI says. The release notes give five
/// images ("was 3") and the `21:9` and `5:2` ratios to "Image generation and
/// editing", naming no model; the migration guide lists both among what 2.0
/// "additionally accepts". So 1.0 keeps three images and the older ratios, and
/// the two resolutions its price names.
///
/// Prices, per image made: 2.0 at low $0.04 / $0.05 / $0.06 and at medium $0.06 /
/// $0.07 / $0.08 for 1K / 1.5K / 2K; 1.0 $0.02 at 1K and 2K. "You are also
/// charged when using image as an input": $0.01 and $0.002 each.
/// @see <https://docs.grok.com/openapi.json> (GenerateImageRequest, EditImageRequest, 2026-12-23)
/// @see <https://docs.grok.com/developers/model-capabilities/images/generation.md> (2026-12-23)
/// @see <https://docs.grok.com/developers/release-notes.md> (August, 2026-12-23)
/// @see <https://docs.grok.com/developers/migration/imagine-image-quality-nov-2.md> (2026-12-23)
/// @see <https://docs.grok.com/developers/models/grok-imagine-image-2.0> (2026-12-23)
/// @see <https://docs.grok.com/developers/models/grok-imagine-image> (2026-12-23)
#[test]
fn xai_image_rows_are_carried_with_their_documented_contract() {
    use litegen::capabilities::RefProviderFormat;
    let reg = registry();
    let ratios = ["1:1", "3:4", "4:3", "9:16", "16:9", "2:3", "3:2", "9:19.5", "19.5:9", "9:20", "20:9", "1:2", "2:1"];
    let wider = [&ratios[..], &["21:9", "5:2"]].concat();
    // (quality, resolution, dollars), then a row: its ratios, resolutions and most images, its
    // base price, the price of an image it is given, and its table.
    type Priced<'a> = &'a [(Option<&'a str>, &'a str, f64)];
    type Row<'a> = (&'a str, &'a [&'a str], &'a [&'a str], u32, f64, f64, Priced<'a>);
    let low_and_medium: Priced = &[
        (Some("low"), "1K", 0.04),
        (Some("low"), "1.5K", 0.05),
        (Some("low"), "2K", 0.06),
        (Some("medium"), "1K", 0.06),
        (Some("medium"), "1.5K", 0.07),
        (Some("medium"), "2K", 0.08),
    ];
    let rows: [Row; 2] = [
        ("xai/grok-imagine-image-2.0", &wider, &["1K", "1.5K", "2K"], 5, 0.04, 0.01, low_and_medium),
        ("xai/grok-imagine-image", &ratios, &["1K", "2K"], 3, 0.02, 0.002, &[(None, "1K", 0.02), (None, "2K", 0.02)]),
    ];
    for (id, aspects, tiers, images, base, per_image, prices) in rows {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.media_type, MediaType::Image, "{id}");
        assert_eq!(m.docs_url.as_deref(), Some("https://docs.grok.com/developers/rest-api-reference/inference/images"), "{id}");
        assert!(m.capabilities.text_to_image && m.capabilities.image_to_image && !m.capabilities.inpainting, "{id}");
        assert_eq!(aspect_ratios(&reg, id), aspects, "{id}");
        assert_eq!((enum_values(&reg, id, "resolution"), m.string_default("resolution")), (tiers.iter().map(|t| t.to_string()).collect(), Some("1K")), "{id}");
        let qualities: &[&str] = if id.ends_with("-2.0") { &["low", "medium"] } else { &[] };
        assert_eq!(
            (enum_values(&reg, id, "quality"), m.string_default("quality")),
            (qualities.iter().map(|q| q.to_string()).collect(), qualities.first().copied()),
            "{id}"
        );
        assert!(m.prompt.required && m.prompt.max_length.is_none(), "{id}: xAI states no longest prompt");
        for absent in ["size", "seed", "negative_prompt", "style", "output_format", "background"] {
            assert!(!m.params.contains_key(absent), "{id} declares no {absent}: xAI has none");
        }
        let refs = m.ref_inputs.as_ref().expect("refs");
        assert_eq!((refs.max_total, refs.default_role.as_deref(), refs.roles.len(), refs.roles["init"].max_count), (images, Some("init"), 1, images), "{id}");
        assert!(matches!(refs.provider_format, RefProviderFormat::Base64) && !refs.roles["init"].required, "{id}");
        assert_eq!(m.extra_allowlist, ["user"], "{id}");
        assert!((m.pricing.base_cost_usd - base).abs() < 1e-9, "{id}: {}", m.pricing.base_cost_usd);
        for &(quality, tier, usd) in prices {
            for n in 0..=images as usize {
                let mut params = serde_json::json!({ "resolution": tier });
                if let Some(quality) = quality {
                    params["quality"] = quality.into();
                }
                let got = quote_with_roles(&reg, id, params, &vec!["init"; n]);
                let want = usd + per_image * n as f64;
                assert!((got - want).abs() < 1e-9, "{id} {quality:?} {tier} from {n} images: {got} (want {want})");
            }
        }
    }
}

/// Grok Imagine Video 1.5, 1.5 Lite and 1.0 (`POST /v1/videos/generations`), by
/// xAI's own "Capabilities and specifications" table: 1–15 s ("the default is
/// 8"), 480p by default, up to 1080p on the two 1.5 models and 720p on 1.0, nine
/// aspect ratios (16:9 by default), sound unless `generate_audio` is false.
/// From an image "The output always matches the still's aspect ratio;
/// `aspect_ratio` is ignored."
///
/// 1.5 takes a first and a last frame (either alone), "up to four `keyframes`",
/// up to 14 reference images beside them and 3 preset voices; 1.0 up to 7
/// reference images, but "rejects combining `image` with reference inputs"; Lite
/// a first frame only.
///
/// Prices per second at 480p / 720p / 1080p: 1.5 $0.08 / $0.14 / $0.25, Lite $0.02 /
/// $0.03 / $0.14, 1.0 $0.05 / $0.07. "You are also charged when using video or image
/// as an input": $0.01 an image, on 1.0 $0.002.
/// @see <https://docs.grok.com/developers/model-capabilities/video/overview.md> (2026-12-23)
/// @see <https://docs.grok.com/developers/model-capabilities/video/generation.md> (2026-12-23)
/// @see <https://docs.grok.com/developers/model-capabilities/video/reference-to-video.md> (2026-12-23)
/// @see <https://docs.grok.com/developers/models/grok-imagine-video-1.5> (2026-12-23)
/// @see <https://docs.grok.com/developers/models/grok-imagine-video-1.5-lite> (2026-12-23)
/// @see <https://docs.grok.com/developers/models/grok-imagine-video> (2026-12-23)
#[test]
fn xai_video_rows_are_carried_with_their_documented_contract() {
    use litegen::capabilities::{FramesSetShape, KeyframeTiming};
    let reg = registry();
    // A row: its dollars a second by resolution, the price of an image it is given, how many it
    // takes in each role and in all, and its extras.
    type Rates<'a> = &'a [(&'a str, f64)];
    type Roles<'a> = &'a [(&'a str, u32)];
    type Row<'a> = (&'a str, Rates<'a>, f64, Roles<'a>, u32, &'a [&'a str]);
    let rows: [Row; 3] = [
        (
            "xai/grok-imagine-video-1.5",
            &[("480p", 0.08), ("720p", 0.14), ("1080p", 0.25)],
            0.01,
            &[("first_frame", 1), ("keyframe", 4), ("last_frame", 1), ("reference", 14)],
            20,
            &["reference_audios", "user"],
        ),
        ("xai/grok-imagine-video-1.5-lite", &[("480p", 0.02), ("720p", 0.03), ("1080p", 0.14)], 0.01, &[("first_frame", 1)], 1, &["user"]),
        ("xai/grok-imagine-video", &[("480p", 0.05), ("720p", 0.07)], 0.002, &[("first_frame", 1), ("reference", 7)], 7, &["user"]),
    ];
    for (id, rates, per_image, roles, most, extras) in rows {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.media_type, MediaType::Video, "{id}");
        assert_eq!(m.docs_url.as_deref(), Some("https://docs.grok.com/developers/rest-api-reference/inference/videos"), "{id}");
        assert!(m.capabilities.text_to_video && m.capabilities.image_to_video, "{id}");
        match (m.params.get("duration_seconds"), m.params.get("audio"), m.params.get("aspect_ratio")) {
            (Some(ParamSpec::Int(d)), Some(ParamSpec::Bool(a)), Some(ParamSpec::AspectRatio(r))) => {
                assert_eq!((d.min, d.max, d.default, d.values.len()), (Some(1), Some(15), Some(8), 0), "{id}");
                assert_eq!(a.default, Some(true), "{id}");
                assert_eq!(r.allowed, ["1:1", "16:9", "9:16", "4:3", "3:4", "3:2", "2:3", "21:9", "5:2"], "{id}");
                assert_eq!((r.default.as_deref(), r.frames_set_shape), (Some("16:9"), Some(FramesSetShape::WithoutReferences)), "{id}");
            }
            other => panic!("{id}: {other:?}"),
        }
        let resolutions: Vec<&str> = rates.iter().map(|(r, _)| *r).collect();
        assert_eq!(
            (enum_values(&reg, id, "resolution"), m.string_default("resolution")),
            (resolutions.iter().map(|r| r.to_string()).collect(), Some("480p")),
            "{id}"
        );
        assert!(!m.prompt.required && m.prompt.required_for_text_to_video && m.prompt.max_length.is_none(), "{id}");
        for absent in ["seed", "negative_prompt", "fps", "loop", "camera"] {
            assert!(!m.params.contains_key(absent), "{id} declares no {absent}: xAI has none");
        }
        let refs = m.ref_inputs.as_ref().expect("refs");
        let mut taken: Vec<(&str, u32)> = refs.roles.iter().map(|(role, spec)| (role.as_str(), spec.max_count)).collect();
        taken.sort();
        assert_eq!((taken.as_slice(), refs.max_total, refs.default_role.as_deref()), (roles, most, Some("first_frame")), "{id}");
        assert!(refs.roles.values().all(|role| !role.required && !role.needs_first_frame), "{id}: each stands alone");
        if let Some(keyframe) = refs.roles.get("keyframe") {
            assert_eq!((keyframe.timing, keyframe.time_step_s), (Some(KeyframeTiming::Any), None), "{id}");
        }
        let apart: &[&str] = if id == "xai/grok-imagine-video" { &["first_frame"] } else { &[] };
        assert!(refs.roles.get("reference").is_none_or(|r| r.not_with == apart), "{id}");
        assert_eq!(m.extra_allowlist, extras, "{id}");
        assert!((m.pricing.base_cost_usd - 8.0 * rates[0].1).abs() < 1e-9, "{id}: 8 s at 480p, {}", m.pricing.base_cost_usd);
        let every_image: Vec<&str> = roles.iter().flat_map(|(role, n)| vec![*role; *n as usize]).collect();
        for &(resolution, rate) in rates {
            for seconds in [1, 8, 15] {
                for n in 0..=most as usize {
                    let params = serde_json::json!({ "resolution": resolution, "duration_seconds": seconds });
                    let got = quote_with_roles(&reg, id, params, &every_image[..n]);
                    let want = rate * f64::from(seconds) + per_image * n as f64;
                    assert!((got - want).abs() < 1e-9, "{id} {seconds} s {resolution} with {n} images: {got} (want {want})");
                }
            }
        }
    }
}

/// Alibaba's image rows on Model Studio, each by its own page, at the Singapore
/// region's International prices, per image made.
///
/// Sizes. Qwen-Image 3.0 and 2.1: "The pixel area ranges from 512*512 to
/// 2048*2048, and the aspect ratio ranges from 1:8 to 8:1." 2.0: "the total
/// pixels of the output image must be between `512*512` and `2048*2048`", adjusted
/// "to the nearest multiples of 16", so no other size is taken. Wan 2.7 Pro:
/// "Total pixels range from [768*768, 4096*4096]", its smaller model to
/// 2048*2048. Z-Image: "Range: 512×512 to 2048×2048". Vidu's: the ones it lists.
///
/// Images. "the qwen-image-2.1 series contains 1-10 `{"image": "..."}` objects,
/// the qwen-image-3.0 series contains 1-3"; 2.0 "one to three images"; Wan "0 to 9
/// images"; Vidu "Up to 14 reference images."; Z-Image none.
///
/// Qwen-Image 3.0 also bills each image it is given, $0.003, and 3.0 Pro by the
/// size it makes: "area ≤ 2,250,000 is `qima_output_1k`, and area > 2,250,000 is
/// `qima_output_2k`". Z-Image doubles with "Prompt rewriting enabled
/// (prompt_extend=true): $0.03/image".
/// @see <https://www.alibabacloud.com/help/en/model-studio/model-pricing> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/qwen-image-generation-and-editing-api-reference> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/qwen-image-api> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/qwen-image-edit-api> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/wan-image-generation-and-editing-api-reference> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/z-image-api-reference> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/vidu-image-generation-api-reference> (2026-12-23)
#[test]
fn alibaba_image_rows_are_carried_with_their_documented_contract() {
    use litegen::capabilities::{schema::SizeSpec, RefProviderFormat};
    struct Row<'a> {
        id: &'a str,
        page: &'a str,
        /// The fewest and most pixels of an exact size; `None` where it has none.
        pixels: Option<(u64, u64)>,
        /// Dollars an image by tier, and the tier a request gets by default.
        tiers: &'a [(&'a str, f64)],
        default: &'a str,
        /// How many images it takes, and dollars for each.
        images: u32,
        per_image: f64,
        longest_prompt: Option<usize>,
        negative_prompt: bool,
        extras: &'a [&'a str],
    }
    const QWEN: &str = "qwen-image-generation-and-editing-api-reference";
    const WAN: &str = "wan-image-generation-and-editing-api-reference";
    const REWRITES: &[&str] = &["prompt_extend", "prompt_extend_mode", "enable_thinking", "watermark"];
    let (qwen, two) = (Some((512 * 512, 2048 * 2048)), &["prompt_extend", "watermark"][..]);
    let rows = [
        Row {
            id: "qwen-image-3.0-pro",
            page: QWEN,
            pixels: qwen,
            tiers: &[("1K", 0.04), ("2K", 0.075)],
            default: "1K",
            images: 3,
            per_image: 0.003,
            longest_prompt: None,
            negative_prompt: true,
            extras: REWRITES,
        },
        Row {
            id: "qwen-image-3.0",
            page: QWEN,
            pixels: qwen,
            tiers: &[("1K", 0.03), ("2K", 0.03)],
            default: "1K",
            images: 3,
            per_image: 0.003,
            longest_prompt: None,
            negative_prompt: true,
            extras: REWRITES,
        },
        Row {
            id: "qwen-image-2.1-pro",
            page: QWEN,
            pixels: qwen,
            tiers: &[("1K", 0.04), ("2K", 0.04)],
            default: "1K",
            images: 10,
            per_image: 0.0,
            longest_prompt: None,
            negative_prompt: false,
            extras: REWRITES,
        },
        Row {
            id: "qwen-image-2.1-turbo",
            page: QWEN,
            pixels: qwen,
            tiers: &[("1K", 0.016), ("2K", 0.016)],
            default: "1K",
            images: 10,
            per_image: 0.0,
            longest_prompt: None,
            negative_prompt: false,
            extras: REWRITES,
        },
        Row {
            id: "qwen-image-2.0-pro",
            page: "qwen-image-api",
            pixels: qwen,
            tiers: &[("1K", 0.075), ("2K", 0.075)],
            default: "2K",
            images: 3,
            per_image: 0.0,
            longest_prompt: None,
            negative_prompt: true,
            extras: two,
        },
        Row {
            id: "qwen-image-2.0",
            page: "qwen-image-api",
            pixels: qwen,
            tiers: &[("1K", 0.035), ("2K", 0.035)],
            default: "2K",
            images: 3,
            per_image: 0.0,
            longest_prompt: None,
            negative_prompt: true,
            extras: two,
        },
        Row {
            id: "wan2.7-image-pro",
            page: WAN,
            pixels: Some((768 * 768, 4096 * 4096)),
            tiers: &[("1K", 0.075), ("2K", 0.075), ("4K", 0.075)],
            default: "2K",
            images: 9,
            per_image: 0.0,
            longest_prompt: Some(5000),
            negative_prompt: false,
            extras: &["thinking_mode", "watermark"],
        },
        Row {
            id: "wan2.7-image",
            page: WAN,
            pixels: Some((768 * 768, 2048 * 2048)),
            tiers: &[("1K", 0.03), ("2K", 0.03)],
            default: "2K",
            images: 9,
            per_image: 0.0,
            longest_prompt: Some(5000),
            negative_prompt: false,
            extras: &["thinking_mode", "watermark"],
        },
        Row {
            id: "z-image-turbo",
            page: "z-image-api-reference",
            pixels: Some((512 * 512, 2048 * 2048)),
            tiers: &[("1K", 0.015), ("1.5K", 0.015)],
            default: "1K",
            images: 0,
            per_image: 0.0,
            longest_prompt: Some(800),
            negative_prompt: false,
            extras: &["prompt_extend"],
        },
        Row {
            id: "vidu-image",
            page: "vidu-image-generation-api-reference",
            pixels: None,
            tiers: &[("1K", 0.1), ("2K", 0.16), ("4K", 0.24)],
            default: "1K",
            images: 14,
            per_image: 0.0,
            longest_prompt: Some(5000),
            negative_prompt: false,
            extras: &["watermark"],
        },
    ];
    let reg = registry();
    let mut listed: Vec<String> = rows.iter().map(|r| format!("alibaba/{}", r.id)).collect();
    let mut carried: Vec<String> = reg.for_provider("alibaba").filter(|m| m.media_type == MediaType::Image).map(|m| m.id.clone()).collect();
    listed.sort();
    carried.sort();
    assert_eq!(carried, listed);
    for row in rows {
        let id = format!("alibaba/{}", row.id);
        let m = reg.get(&id).unwrap();
        assert_eq!(m.docs_url.as_deref(), Some(format!("https://www.alibabacloud.com/help/en/model-studio/{}", row.page).as_str()), "{id}");
        assert_eq!((m.capabilities.text_to_image, m.capabilities.image_to_image), (true, row.images > 0), "{id}");
        assert_eq!((m.prompt.required, m.prompt.max_length), (true, row.longest_prompt), "{id}");
        assert_eq!(m.params.contains_key("negative_prompt"), row.negative_prompt, "{id}");
        assert_eq!(m.extra_allowlist, row.extras, "{id}");
        for off in ["prompt_extend", "watermark"] {
            let spec = serde_json::to_value(m).unwrap()["extra_params"][off].clone();
            assert!(!m.extra_allowlist.iter().any(|k| k == off) || spec["default"] == false, "{id}: {off} is sent as false: {spec}");
        }
        assert_eq!(
            (enum_values(&reg, &id, "resolution"), m.string_default("resolution")),
            (row.tiers.iter().map(|(t, _)| t.to_string()).collect(), Some(row.default)),
            "{id}"
        );
        match m.params.get("size") {
            Some(ParamSpec::Size(SizeSpec::Freeform(s))) => {
                let least = s.min_pixels.unwrap_or(u64::from(s.min_width) * u64::from(s.min_height));
                let most = s.max_pixels.unwrap_or(u64::from(s.max_width) * u64::from(s.max_height));
                assert_eq!(Some((least, most)), row.pixels, "{id}");
                assert!(s.max_aspect == Some(8.0) || s.max_width / s.min_width <= 8, "{id}");
                assert_eq!(s.multiple_of, row.id.starts_with("qwen-image-2.0").then_some(16), "{id}");
            }
            None => assert!(row.pixels.is_none(), "{id}"),
            other => panic!("{id}: {other:?}"),
        }
        match (&m.ref_inputs, row.images) {
            (None, 0) => {}
            (Some(refs), images) => {
                assert_eq!(
                    (refs.max_total, refs.default_role.as_deref(), refs.roles.len(), refs.roles["init"].max_count),
                    (images, Some("init"), 1, images),
                    "{id}"
                );
                assert!(!refs.roles["init"].required, "{id}");
                // A caller's link goes to Alibaba as it is, but for Qwen-Image, whose adapter
                // measures the image to keep its shape.
                let measured = row.id.starts_with("qwen-image-");
                assert!(matches!((&refs.provider_format, measured), (RefProviderFormat::Base64, true) | (RefProviderFormat::Url, false)), "{id}");
            }
            other => panic!("{id}: {other:?}"),
        }
        for &(tier, usd) in row.tiers {
            for n in 0..=row.images as usize {
                let got = quote_with_roles(&reg, &id, serde_json::json!({ "resolution": tier }), &vec!["init"; n]);
                let want = usd + row.per_image * n as f64;
                assert!((got - want).abs() < 1e-9, "{id} {tier} from {n} images: {got} (want {want})");
            }
            if tier == row.default {
                assert!((m.pricing.base_cost_usd - usd).abs() < 1e-9, "{id}: {}", m.pricing.base_cost_usd);
            }
        }
    }
    // An exact size on either side of the line between the two prices.
    for (size, images, want) in [("1500x1500", 0, 0.04), ("1504x1500", 0, 0.075), ("512x512", 3, 0.049), ("2048x2048", 3, 0.084)] {
        let got = quote_with_roles(&reg, "alibaba/qwen-image-3.0-pro", serde_json::json!({ "size": size }), &vec!["init"; images]);
        assert!((got - want).abs() < 1e-9, "{size} from {images} images: {got} (want {want})");
    }
    let rewritten = quote_with_roles(&reg, "alibaba/z-image-turbo", serde_json::json!({ "extra": { "prompt_extend": true } }), &[]);
    assert!((rewritten - 0.03).abs() < 1e-9, "{rewritten}");
}

/// Alibaba's video rows on Model Studio, each by its own page, at the Singapore
/// region's International prices per second of output.
///
/// - HappyWan: 2-45 s, a frame at either end or up to 50 references; "The price is
///   the same with audio enabled or disabled."; `hdr` "only when `resolution` is
///   set to `4K`", at its own rate.
/// - Wan 3.0: "an integer in the range [2, 30]", "Reference image. Maximum 10
///   images."; "Enabling or disabling audio does not affect pricing."
/// - HappyHorse 1.1: "An integer in the range [3, 15]", "Number of reference images:
///   1 to 9."
/// - Wan 2.7: 2-15 s, up to 5 references beside an optional first frame.
/// - Resold: PixVerse V6 "an integer in the range [1, 15]", "up to 7 images", dearer
///   with sound; Vidu Q3 Mix 1-16 s and Q3 Ad 3-15 s from 1 to 7 images; Vidu Q2 Pro
///   Fast 1-10 s from one.
///
/// @see <https://www.alibabacloud.com/help/en/model-studio/model-pricing> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/happywan-video-generation-api-reference> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/wan3-video-generation-api-reference> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/happyhorse-reference-to-video-api-reference> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/wan-video-to-video-api-reference> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/pixverse-reference-to-video-api-reference> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/vidu-reference-to-video-api-reference> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/vidu-image-to-video-api-reference> (2026-12-23)
#[test]
fn alibaba_video_rows_are_carried_with_their_documented_contract() {
    struct Row<'a> {
        id: &'a str,
        page: &'a str,
        /// Dollars a second by resolution, silent and with sound.
        rates: &'a [(&'a str, f64, f64)],
        default: &'a str,
        seconds: (i64, i64),
        /// How many images each role takes, and all of them together.
        roles: &'a [(&'a str, u32)],
        images: u32,
        ratios: usize,
        /// Whether sound is on by default; `None` where there is no switch.
        audio: Option<bool>,
        longest_prompt: usize,
        seed: bool,
        extras: &'a [&'a str],
    }
    const HAPPYWAN: &str = "happywan-video-generation-api-reference";
    const WAN3: &str = "wan3-video-generation-api-reference";
    const FRAMES_OR_50: &[(&str, u32)] = &[("first_frame", 1), ("last_frame", 1), ("reference", 50)];
    const FRAMES_OR_10: &[(&str, u32)] = &[("first_frame", 1), ("last_frame", 1), ("reference", 10)];
    let two = &["prompt_extend", "watermark"][..];
    let rows = [
        Row {
            id: "happywan",
            page: HAPPYWAN,
            rates: &[("480P", 0.05, 0.05), ("720P", 0.1, 0.1), ("1080P", 0.2, 0.2)],
            default: "1080P",
            seconds: (2, 45),
            roles: FRAMES_OR_50,
            images: 50,
            ratios: 6,
            audio: Some(true),
            longest_prompt: 25_000,
            seed: false,
            extras: &["watermark"],
        },
        Row {
            id: "happywan-prime",
            page: HAPPYWAN,
            rates: &[("480P", 0.068, 0.068), ("720P", 0.14, 0.14), ("1080P", 0.28, 0.28), ("4K", 0.51, 0.51)],
            default: "1080P",
            seconds: (2, 45),
            roles: FRAMES_OR_50,
            images: 50,
            ratios: 6,
            audio: Some(true),
            longest_prompt: 25_000,
            seed: false,
            extras: &["dynamic_range", "watermark"],
        },
        Row {
            id: "wan3.0-video",
            page: WAN3,
            rates: &[("480P", 0.05, 0.05), ("720P", 0.1, 0.1), ("1080P", 0.2, 0.2)],
            default: "1080P",
            seconds: (2, 30),
            roles: FRAMES_OR_10,
            images: 10,
            ratios: 6,
            audio: Some(true),
            longest_prompt: 20_000,
            seed: true,
            extras: two,
        },
        Row {
            id: "wan3.0-video-prime",
            page: WAN3,
            rates: &[("480P", 0.068, 0.068), ("720P", 0.14, 0.14), ("1080P", 0.28, 0.28)],
            default: "1080P",
            seconds: (2, 30),
            roles: FRAMES_OR_10,
            images: 10,
            ratios: 6,
            audio: Some(true),
            longest_prompt: 20_000,
            seed: true,
            extras: two,
        },
        Row {
            id: "happyhorse-1.1",
            page: "happyhorse-text-to-video-api-reference",
            rates: &[("480P", 0.07, 0.07), ("720P", 0.14, 0.14), ("1080P", 0.18, 0.18)],
            default: "1080P",
            seconds: (3, 15),
            roles: &[("first_frame", 1), ("reference", 9)],
            images: 9,
            ratios: 9,
            audio: None,
            longest_prompt: 5000,
            seed: true,
            extras: &["watermark"],
        },
        Row {
            id: "wan2.7-video",
            page: "text-to-video-api-reference",
            rates: &[("720P", 0.1, 0.1), ("1080P", 0.15, 0.15)],
            default: "1080P",
            seconds: (2, 15),
            roles: &[("first_frame", 1), ("last_frame", 1), ("reference", 5)],
            images: 6,
            ratios: 5,
            audio: None,
            longest_prompt: 5000,
            seed: true,
            extras: two,
        },
        Row {
            id: "pixverse-v6",
            page: "pixverse-text-to-video-api-reference",
            rates: &[("360P", 0.023, 0.032), ("540P", 0.032, 0.04), ("720P", 0.04, 0.054), ("1080P", 0.08, 0.103)],
            default: "540P",
            seconds: (1, 15),
            roles: &[("first_frame", 1), ("last_frame", 1), ("reference", 7)],
            images: 7,
            ratios: 8,
            audio: Some(false),
            longest_prompt: 5000,
            seed: true,
            extras: &["shot_type", "watermark"],
        },
        Row {
            id: "viduq3-mix",
            page: "vidu-reference-to-video-api-reference",
            rates: &[("540P", 0.08, 0.08), ("720P", 0.12, 0.12), ("1080P", 0.145, 0.145)],
            default: "720P",
            seconds: (1, 16),
            roles: &[("reference", 7)],
            images: 7,
            ratios: 5,
            audio: Some(false),
            longest_prompt: 5000,
            seed: true,
            extras: &["watermark"],
        },
        Row {
            id: "viduq3-ad",
            page: "vidu-reference-to-video-api-reference",
            rates: &[("720P", 0.125, 0.125), ("1080P", 0.15, 0.15)],
            default: "720P",
            seconds: (3, 15),
            roles: &[("reference", 7)],
            images: 7,
            ratios: 5,
            audio: Some(false),
            longest_prompt: 5000,
            seed: true,
            extras: &["watermark"],
        },
        Row {
            id: "viduq2-pro-fast",
            page: "vidu-image-to-video-api-reference",
            rates: &[("720P", 0.016, 0.016), ("1080P", 0.032, 0.032)],
            default: "720P",
            seconds: (1, 10),
            roles: &[("first_frame", 1)],
            images: 1,
            ratios: 0,
            audio: None,
            longest_prompt: 5000,
            seed: true,
            extras: &["watermark"],
        },
    ];
    let reg = registry();
    let mut listed: Vec<String> = rows.iter().map(|r| format!("alibaba/{}", r.id)).collect();
    // An edit's or an extension's are in `an_operation_billed_by_its_clip_takes_what_the_vendor_takes`.
    let generates = |m: &&litegen::capabilities::ModelSchema| m.media_type == MediaType::Video && m.task == litegen::capabilities::ModelTask::Generate;
    let mut carried: Vec<String> = reg.for_provider("alibaba").filter(generates).map(|m| m.id.clone()).collect();
    listed.sort();
    carried.sort();
    assert_eq!(carried, listed);
    for row in rows {
        let id = format!("alibaba/{}", row.id);
        let m = reg.get(&id).unwrap();
        assert_eq!(m.docs_url.as_deref(), Some(format!("https://www.alibabacloud.com/help/en/model-studio/{}", row.page).as_str()), "{id}");
        // Vidu's three make video from images only.
        assert_eq!((m.capabilities.text_to_video, m.capabilities.image_to_video), (!row.id.starts_with("vidu"), true), "{id}");
        assert_eq!(m.prompt.max_length, Some(row.longest_prompt), "{id}");
        assert_eq!((m.prompt.required, m.prompt.required_for_text_to_video), (row.id.starts_with("viduq3-"), !row.id.starts_with("vidu")), "{id}");
        assert_eq!(
            (m.extra_allowlist.as_slice(), m.params.contains_key("seed")),
            (row.extras.iter().map(|e| e.to_string()).collect::<Vec<_>>().as_slice(), row.seed),
            "{id}"
        );
        assert_eq!(
            (enum_values(&reg, &id, "resolution"), m.string_default("resolution")),
            (row.rates.iter().map(|(r, ..)| r.to_string()).collect(), Some(row.default)),
            "{id}"
        );
        assert_eq!(aspect_ratios(&reg, &id).len(), row.ratios, "{id}");
        match (m.params.get("audio"), row.audio) {
            (None, None) => {}
            (Some(ParamSpec::Bool(b)), on) => assert_eq!(b.default, on, "{id}"),
            other => panic!("{id}: {other:?}"),
        }
        match m.params.get("duration_seconds") {
            Some(ParamSpec::Int(d)) => assert_eq!((d.min, d.max, d.default), (Some(row.seconds.0), Some(row.seconds.1), Some(5)), "{id}"),
            other => panic!("{id}: {other:?}"),
        }
        let refs = m.ref_inputs.as_ref().expect("refs");
        let mut taken: Vec<(&str, u32)> = refs.roles.iter().map(|(role, spec)| (role.as_str(), spec.max_count)).collect();
        taken.sort();
        assert_eq!((taken.as_slice(), refs.max_total), (row.roles, row.images), "{id}");
        // A last frame alone is HappyWan's only.
        assert!(refs.roles.get("last_frame").is_none_or(|r| r.needs_first_frame != row.id.starts_with("happywan")), "{id}");
        // "Do not use Base64 encoding for large files.": a caller's link goes as it is.
        assert!(matches!(refs.provider_format, litegen::capabilities::RefProviderFormat::Url), "{id}");
        for &(resolution, silent, sound) in row.rates {
            for seconds in [row.seconds.0, 5, row.seconds.1] {
                for (audio, rate) in [(None, if row.audio == Some(true) { sound } else { silent }), (Some(true), sound), (Some(false), silent)] {
                    let mut params = serde_json::json!({ "resolution": resolution, "duration_seconds": seconds });
                    match audio {
                        Some(_) if row.audio.is_none() => continue,
                        Some(on) => params["audio"] = on.into(),
                        None => {}
                    }
                    for role in [&[][..], &[row.roles[0].0]] {
                        let (got, want) = (quote_with_roles(&reg, &id, params.clone(), role), rate * seconds as f64);
                        assert!((got - want).abs() < 1e-9, "{id} {params} {role:?}: {got} (want {want})");
                    }
                }
            }
            if resolution == row.default {
                let base = if row.audio == Some(true) { sound } else { silent } * 5.0;
                assert!((m.pricing.base_cost_usd - base).abs() < 1e-9, "{id}: 5 s at {resolution}, {}", m.pricing.base_cost_usd);
            }
        }
    }
    for (range, want) in [("sdr", 5.1), ("hdr", 5.9)] {
        let got = quote_with_roles(
            &reg,
            "alibaba/happywan-prime",
            serde_json::json!({ "resolution": "4K", "duration_seconds": 10, "extra": { "dynamic_range": range } }),
            &[],
        );
        assert!((got - want).abs() < 1e-9, "10 s of 4K {range}: {got} (want {want})");
    }
}

/// FLUX.2 bills an edit's references too: "input pricing per MP for each
/// reference image", "When multiple reference images are provided … each reference
/// image is charged as 1 MP regardless of the output resolution requested". One
/// reference bills at its own size, 1 to 4 MP, which the quote can't know, so it
/// is billed as 1. Per reference: [max] $0.03, [pro] $0.015, [flex] $0.05,
/// [klein] 9B $0.002 and 4B $0.001. The rows billed references nothing.
/// @see <https://bfl.ai/pricing> ("How are reference images charged?", 2026-12-23)
/// @see <https://docs.bfl.ml/quick_start/pricing> (2026-12-23)
#[test]
fn bfl_flux_2_rows_bill_each_reference_at_one_megapixel() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    let reg = registry();
    for (id, first_mp, per_reference) in [
        ("bfl/flux-2-pro", 0.03, 0.015),
        ("bfl/flux-2-max", 0.07, 0.03),
        ("bfl/flux-2-klein-9b", 0.015, 0.002),
        ("bfl/flux-2-klein-4b", 0.014, 0.001),
        ("bfl/flux-2-flex", 0.05, 0.05),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        let most = m.ref_inputs.as_ref().expect("references").max_total as usize;
        for n in 0..=most {
            let image = serde_json::json!({ "type": "url", "value": "https://x/a.png", "role": "init" });
            let req = serde_json::json!({ "model": id, "prompt": "x", "size": "1024x1024", "reference_images": vec![image; n] });
            let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
            let got = unit_price_usd(m, &PriceFacts::new(m, &base, &req));
            let want = first_mp + per_reference * n as f64;
            assert!((got - want).abs() < 1e-9, "{id} with {n} references: {got} (want {want})");
        }
    }
}

/// FLUX.2 [klein] 4B (`POST /v1/flux-2-klein-4b`) takes [klein] 9B's own body
/// (`Flux2KleinInputs`), so its row takes the same request: $0.014 for the first
/// megapixel, $0.001 for each further one.
/// @see <https://docs.bfl.ml/api-reference/models/generate-or-edit-an-image-with-flux2-%5Bklein%5D-4b.md> (2026-12-23)
/// @see <https://bfl.ai/pricing> (2026-12-23)
#[test]
fn bfl_flux_2_klein_4b_takes_what_9b_takes() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    let reg = registry();
    let id = "bfl/flux-2-klein-4b";
    let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
    let nine = reg.get("bfl/flux-2-klein-9b").expect("9B");
    assert_eq!(m.docs_url.as_deref(), Some("https://docs.bfl.ml/api-reference/models/generate-or-edit-an-image-with-flux2-%5Bklein%5D-4b"));
    let (small, large) = (serde_json::to_value(m).unwrap(), serde_json::to_value(nine).unwrap());
    for field in ["capabilities", "prompt", "params", "ref_inputs", "extra_allowlist", "extra_params"] {
        assert_eq!(small[field], large[field], "{field}: one request body, two models");
    }
    for (size, usd) in [("1024x1024", 0.014), ("1440x1440", 0.015), ("1536x2048", 0.016), ("2048x2048", 0.017)] {
        let req = serde_json::json!({ "model": id, "prompt": "x", "size": size });
        let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
        let got = unit_price_usd(m, &PriceFacts::new(m, &base, &req));
        assert!((got - usd).abs() < 1e-9, "{size}: {got} (want {usd})");
    }
}

/// FLUX.1 Fill [pro] (`POST /v1/flux-pro-1.0-fill`, `FluxProFillInputs`):
/// `image` and `mask` ("Black areas (0%) indicate no modification, while white
/// areas (100%) specify areas for inpainting"), an optional `prompt`, `steps`
/// 15-50 (default 50), `guidance` 1.5-100 (default 60), `seed`,
/// `prompt_upsampling`, `output_format` jpeg | png | webp. "Per image $0.05".
/// @see <https://docs.bfl.ml/api-reference/models/inpaint-an-image-with-flux1-fill-%5Bpro%5D-using-an-input-image-and-mask.md> (2026-12-23)
/// @see <https://bfl.ai/pricing> (2026-12-23)
#[test]
fn bfl_flux_1_fill_is_carried_with_its_documented_contract() {
    use litegen::capabilities::{MaskConvention, RegionInput};
    let reg = registry();
    let id = "bfl/flux-pro-1.0-fill";
    let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
    assert_eq!(
        m.docs_url.as_deref(),
        Some("https://docs.bfl.ml/api-reference/models/inpaint-an-image-with-flux1-fill-%5Bpro%5D-using-an-input-image-and-mask")
    );
    assert!((m.pricing.base_cost_usd - 0.05).abs() < 1e-9 && m.pricing.variable_pricing.is_empty(), "one price an image");
    assert!(m.capabilities.inpainting && m.capabilities.image_to_image && !m.capabilities.text_to_image, "it edits an image");
    assert!(!m.prompt.required, "`prompt` defaults to \"\"");
    assert_eq!(enum_values(&reg, id, "output_format"), ["png", "webp", "jpeg"]);
    match (m.params.get("steps"), m.params.get("guidance_scale"), m.params.get("region")) {
        (Some(ParamSpec::Int(s)), Some(ParamSpec::Float(g)), Some(ParamSpec::Region(r))) => {
            assert_eq!((s.min, s.max, s.default), (Some(15), Some(50), Some(50)));
            assert_eq!((g.min, g.max, g.default), (Some(1.5), Some(100.0), Some(60.0)));
            assert_eq!(r.input, RegionInput::Mask, "a region is drawn as the mask");
        }
        other => panic!("steps / guidance_scale / region: {other:?}"),
    }
    assert!(m.params.contains_key("seed") && !m.params.contains_key("size") && !m.params.contains_key("aspect_ratio"), "the image's own size");
    let roles = &m.ref_inputs.as_ref().expect("refs").roles;
    assert_eq!((roles["init"].required, roles["init"].max_count), (true, 1));
    assert_eq!((roles["mask"].max_count, roles["mask"].convention), (1, Some(MaskConvention::WhiteEdits)));
}

/// FLUX 3 on fal. FLUX 3 Image (`blackforestlabs/flux-3/text-to-image`,
/// `/edit-image`): resolution "768sq" … "4k", aspect_ratio "auto" + 14,
/// output_format jpeg | png, edits "image_urls … maxItems 10". fal prices each
/// tier since 2026-12-23: "$0.041 at 768×768, $0.048 at 1K, $0.07 at 1.5K,
/// $0.10 at 2K, and $0.607 at 4K per image", edits alike. "4k can take several
/// minutes", past the 120 s an image call gets by default, so the row runs on
/// fal's queue, which delivers it late. Klein
/// (`…/klein/text-to-image`, `/klein/edit-image`): image_size "Each side can be
/// 256 to 4096 pixels" (multiple_of 16, max_area 16777216), seed, output_format
/// jpeg | png | webp; "$0.008 at 768 × 768, $0.009 at 1K, $0.011 at 1.5K, $0.014
/// at 2K, and $0.036 at 4K" by output pixels.
///
/// The text-to-image endpoints take `bounding_boxes` ("maxItems": 32), which
/// litegen's `layout` is sent as.
/// @see <https://fal.ai/models/blackforestlabs/flux-3/text-to-image/llms.txt> (2026-12-23)
/// @see <https://fal.ai/models/blackforestlabs/flux-3/klein/text-to-image/llms.txt> (2026-12-23)
#[test]
fn fal_flux_3_rows_are_carried_with_fals_contract() {
    use litegen::capabilities::schema::SizeSpec;
    use litegen::capabilities::LayoutKind;
    let reg = registry();
    let image = reg.get("fal/flux-3-image").expect("fal/flux-3-image missing");
    assert!((image.pricing.base_cost_usd - 0.048).abs() < 1e-9);
    assert_eq!(enum_values(&reg, "fal/flux-3-image", "resolution"), ["0.75K", "1K", "1.5K", "2K", "4K"]);
    for (tier, usd) in [("0.75K", 0.041), ("1K", 0.048), ("1.5K", 0.07), ("2K", 0.10), ("4K", 0.607)] {
        let got = fal_price(&reg, "fal/flux-3-image", serde_json::json!({ "resolution": tier }));
        assert!((got - usd).abs() < 1e-9, "fal/flux-3-image at {tier}: {got} (want {usd})");
    }
    for id in ["fal/flux-3-image", "fal/flux-3-image-klein", "fal/flux-3-image-klein-base"] {
        match reg.get(id).and_then(|m| m.params.get("layout")) {
            Some(ParamSpec::Layout(l)) => assert_eq!((l.kinds.as_slice(), l.max_items), (&[LayoutKind::Object, LayoutKind::Text][..], 32), "{id}"),
            other => panic!("{id} layout: {other:?}"),
        }
    }
    assert_eq!(enum_values(&reg, "fal/flux-3-image", "output_format"), ["jpeg", "png"]);
    assert!(!image.params.contains_key("size") && !image.params.contains_key("seed"));
    let klein = reg.get("fal/flux-3-image-klein").expect("fal/flux-3-image-klein missing");
    assert!((klein.pricing.base_cost_usd - 0.009).abs() < 1e-9, "square_hd (1024²) by default");
    match klein.params.get("size") {
        Some(ParamSpec::Size(SizeSpec::Freeform(s))) => {
            assert_eq!((s.min_width, s.max_width, s.multiple_of, s.max_pixels), (256, 4096, Some(16), Some(16_777_216)));
        }
        other => panic!("klein size: {other:?}"),
    }
    assert!(!klein.params.contains_key("resolution"));
    assert_eq!(enum_values(&reg, "fal/flux-3-image-klein", "output_format"), ["png", "jpeg", "webp"]);
    assert!(klein
        .pricing
        .variable_pricing
        .iter()
        .any(|r| r.when.get("megapixels") == Some(&serde_json::json!({ "gt": 4.194304 })) && r.usd.is_some_and(|u| (u - 0.036).abs() < 1e-9)));
    for id in ["fal/flux-3-image", "fal/flux-3-image-klein"] {
        assert_eq!(reg.get(id).and_then(|m| m.ref_inputs.as_ref()).map(|r| r.max_total), Some(10), "{id}");
    }
}

/// What the row's rules charge for one request: `req` is its fields besides
/// the model and the prompt.
fn fal_price(reg: &CapabilityRegistry, id: &str, mut req: serde_json::Value) -> f64 {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
    req["model"] = id.into();
    req["prompt"] = "x".into();
    let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
    unit_price_usd(m, &PriceFacts::new(m, &base, &req))
}

/// FLUX 3 Klein *base* on fal ("undistilled, CFG"), a model of its own, which
/// fal serves only at `…/klein/base/text-to-image/lora` and
/// `…/klein/base/edit-image/lora`. `loras` is optional ("Default: `[]`"), so
/// the row calls them with none. "Same inputs as the text-to-image endpoint":
/// image_size 256 to 4096 a side (multiple_of 16), seed, output_format jpeg |
/// png | webp, edits from at most 10 `image_urls`. fal prices it by output
/// size since 2026-12-23: "$0.0311 at 768 × 768, $0.035 at 1K, $0.0428 at 1.5K,
/// $0.0544 at 2K, and $0.14 at 4K. The same rates apply to generation and
/// editing", so the row goes to the schema's max_area, 16,777,216 pixels.
/// @see <https://fal.ai/models/blackforestlabs/flux-3/klein/base/text-to-image/lora/llms.txt> (2026-12-23)
/// @see <https://fal.ai/models/blackforestlabs/flux-3/klein/base/edit-image/lora/llms.txt> (2026-12-23)
#[test]
fn fal_flux_3_klein_base_is_carried_with_fals_contract() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    use litegen::capabilities::schema::SizeSpec;
    let reg = registry();
    let id = "fal/flux-3-image-klein-base";
    let m = reg.get(id).expect("fal/flux-3-image-klein-base missing");
    assert_eq!(m.docs_url.as_deref(), Some("https://fal.ai/models/blackforestlabs/flux-3/klein/base/text-to-image/lora/api"));
    match m.params.get("size") {
        Some(ParamSpec::Size(SizeSpec::Freeform(s))) => {
            assert_eq!(
                (s.min_width, s.max_width, s.min_height, s.max_height, s.multiple_of, s.max_pixels),
                (256, 4096, 256, 4096, Some(16), Some(16_777_216)),
                "the schema's max_area, priced to 4K"
            );
        }
        other => panic!("klein base size: {other:?}"),
    }
    assert_eq!(enum_values(&reg, id, "output_format"), ["png", "jpeg", "webp"]);
    assert!(m.params.contains_key("seed") && !m.params.contains_key("resolution"));
    assert_eq!(m.ref_inputs.as_ref().map(|r| r.max_total), Some(10));
    assert!(!m.extra_allowlist.iter().any(|k| k == "loras"), "litegen takes no LoRA input: {:?}", m.extra_allowlist);
    // Both /lora queue specs list guidance_scale (0-20, default 3.5),
    // num_inference_steps (4-50, default 50) and negative_prompt, which fal.rs
    // forwards (model-drift review, 2026-11-16; the "Same inputs" line undersold them).
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/klein/base/text-to-image/lora> (2026-11-16)
    for k in ["guidance_scale", "steps", "negative_prompt"] {
        assert!(m.params.contains_key(k), "{id} declares {k}");
    }
    let price = |size: Option<&str>| {
        let mut req = serde_json::json!({ "model": id, "prompt": "x" });
        if let Some(s) = size {
            req["size"] = s.into();
        }
        let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
        unit_price_usd(m, &PriceFacts::new(m, &base, &req))
    };
    for (size, usd) in [
        (None, 0.035),
        (Some("768x768"), 0.0311),
        (Some("1024x1024"), 0.035),
        (Some("1536x1536"), 0.0428),
        (Some("2048x2048"), 0.0544),
        (Some("4096x1024"), 0.0544),
        (Some("4096x4096"), 0.14),
    ] {
        assert!((price(size) - usd).abs() < 1e-9, "{size:?}: {} (want {usd})", price(size));
    }
}

/// Recraft V4 and V4.1 on fal, carried as fal routes beside recraft/* (the
/// hub-route policy, 2026-11-04). Each takes a prompt up to 10,000 characters,
/// `image_size` and `colors`, and has no seed or style. The 1K models (standard,
/// vector, utility, flash) use Recraft's 1K size table and the pro models its
/// 2K one (Recraft's appendix, as on recraft/recraftv4_1 and _pro). Prices
/// "per images": V4 $0.04, pro $0.25, vector $0.08, pro vector $0.30; V4.1
/// $0.035, pro $0.21, vector $0.08, pro vector $0.30, utility $0.035, utility
/// pro $0.21, flash $0.007, flash V2 $0.007 (2026-12-23).
/// @see <https://fal.ai/models/fal-ai/recraft/v4/text-to-image/llms.txt> (2026-11-04)
/// @see <https://fal.ai/models/fal-ai/recraft/v4.1/pro/text-to-vector/llms.txt> (2026-11-04)
/// @see <https://fal.ai/models/recraft/v4.1/flash/text-to-image/llms.txt> (2026-11-04)
/// @see <https://www.recraft.ai/docs/api-reference/appendix.md> (2026-11-03)
#[test]
fn fal_recraft_v4_rows_are_carried_with_fals_contract() {
    use litegen::capabilities::schema::SizeSpec;
    let reg = registry();
    let one_k: Vec<(u32, u32)> = vec![
        (1024, 1024),
        (1536, 768),
        (768, 1536),
        (1280, 832),
        (832, 1280),
        (1216, 896),
        (896, 1216),
        (1152, 896),
        (896, 1152),
        (832, 1344),
        (1280, 896),
        (896, 1280),
        (1344, 768),
        (768, 1344),
    ];
    let two_k: Vec<(u32, u32)> = vec![
        (2048, 2048),
        (3072, 1536),
        (1536, 3072),
        (2560, 1664),
        (1664, 2560),
        (2432, 1792),
        (1792, 2432),
        (2304, 1792),
        (1792, 2304),
        (1664, 2688),
        (2560, 1792),
        (1792, 2560),
        (2688, 1536),
        (1536, 2688),
    ];
    for (id, usd, pro, vector) in [
        ("fal/recraft-v4", 0.04, false, false),
        ("fal/recraft-v4-pro", 0.25, true, false),
        ("fal/recraft-v4-vector", 0.08, false, true),
        ("fal/recraft-v4-pro-vector", 0.30, true, true),
        ("fal/recraft-v4.1", 0.035, false, false),
        ("fal/recraft-v4.1-pro", 0.21, true, false),
        ("fal/recraft-v4.1-vector", 0.08, false, true),
        ("fal/recraft-v4.1-pro-vector", 0.30, true, true),
        ("fal/recraft-v4.1-utility", 0.035, false, false),
        ("fal/recraft-v4.1-utility-pro", 0.21, true, false),
        ("fal/recraft-v4.1-flash", 0.007, false, false),
        ("fal/recraft-v4.1-flash-v2", 0.007, false, false),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!((m.pricing.base_cost_usd - usd).abs() < 1e-9, "{id}: {}", m.pricing.base_cost_usd);
        assert!(m.capabilities.text_to_image && !m.capabilities.image_to_image, "{id}");
        assert_eq!(m.prompt.max_length, Some(10000), "{id}");
        assert!(m.docs_url.as_deref().is_some_and(|u| u.starts_with("https://fal.ai/models/") && u.contains("recraft/v4")), "{id}: {:?}", m.docs_url);
        match m.params.get("size") {
            Some(ParamSpec::Size(SizeSpec::Enum(s))) => {
                assert_eq!(s.values, if pro { two_k.clone() } else { one_k.clone() }, "{id}: Recraft's {} table", if pro { "2K" } else { "1K" });
            }
            other => panic!("{id} size: {other:?}"),
        }
        assert!(matches!(m.params.get("palette"), Some(ParamSpec::Palette(p)) if p.max_colors == 10 && !p.forced), "{id}: palette as fal's colors");
        assert!(!m.params.contains_key("seed") && !m.params.contains_key("style"), "{id}: fal takes neither");
        assert_eq!(m.tags.iter().any(|t| t == "vector"), vector, "{id}");
    }
}

/// The rest of Recraft on fal (2026-11-04):
/// - V3 takes an image through its `/image-to-image` twin ("$0.04 per image (or
///   $0.08 if you are using a vector style)"), with `strength` 0-1 (default
///   0.5) and a negative prompt there only.
/// - V4 style references, `recraft/v4/style/{,pro/}text-to-{image,vector}`:
///   up to 10 `image_urls` as `style` references, at "$0.035", "$0.10",
///   "$0.05" and "$0.12" with a style_id, plus "$0.005 extra" when the style is
///   made from the images.
/// - vectorize "$0.01", vectorize pro "$0.04", upscale crisp "$0.004" and
///   creative "$0.25" an image: one image in, one out, no prompt.
///
/// @see <https://fal.ai/models/fal-ai/recraft/v3/image-to-image/llms.txt> (2026-11-04)
/// @see <https://fal.ai/models/recraft/v4/style/text-to-image/llms.txt> (2026-11-04)
/// @see <https://fal.ai/models/fal-ai/recraft/vectorize/llms.txt> (2026-11-04)
/// @see <https://fal.ai/models/fal-ai/recraft/upscale/creative/llms.txt> (2026-11-04)
#[test]
fn fal_recraft_operations_are_carried_with_fals_contract() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    let reg = registry();
    let v3 = reg.get("fal/recraft-v3").expect("fal/recraft-v3 missing");
    assert!(v3.capabilities.text_to_image && v3.capabilities.image_to_image, "V3: text, or an image through its twin");
    assert_eq!(v3.ref_inputs.as_ref().and_then(|r| r.roles.get("init")).map(|r| (r.required, r.max_count)), Some((false, 1)));
    assert!(matches!(v3.params.get("strength"), Some(ParamSpec::Float(s)) if (s.min, s.max, s.default) == (Some(0.0), Some(1.0), Some(0.5))));
    let price = |id: &str, refs: usize, extra: Option<serde_json::Value>| {
        let m = reg.get(id).unwrap();
        let mut req = serde_json::json!({ "model": id, "prompt": "x" });
        if refs > 0 {
            req["reference_images"] =
                (0..refs).map(|i| serde_json::json!({ "type": "url", "value": format!("https://cdn.example/{i}.png"), "role": "style" })).collect();
        }
        if let Some(e) = extra {
            req["extra"] = e;
        }
        let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
        unit_price_usd(m, &PriceFacts::new(m, &base, &req))
    };
    for (id, usd) in
        [("fal/recraft-v4-style", 0.035), ("fal/recraft-v4-style-pro", 0.10), ("fal/recraft-v4-style-vector", 0.05), ("fal/recraft-v4-style-pro-vector", 0.12)]
    {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!((m.pricing.base_cost_usd - usd).abs() < 1e-9, "{id}");
        assert_eq!(m.ref_inputs.as_ref().and_then(|r| r.roles.get("style")).map(|r| (r.required, r.max_count)), Some((false, 10)), "{id}: style references");
        assert!(m.extra_allowlist.iter().any(|k| k == "style_id"), "{id}");
        assert!((price(id, 2, None) - (usd + 0.005)).abs() < 1e-9, "{id}: a style made from the images");
        assert!((price(id, 0, Some(serde_json::json!({ "style_id": "s-1" }))) - usd).abs() < 1e-9, "{id}: a given style_id");
    }
    for (id, usd) in
        [("fal/recraft-vectorize", 0.01), ("fal/recraft-vectorize-pro", 0.04), ("fal/recraft-upscale-crisp", 0.004), ("fal/recraft-upscale-creative", 0.25)]
    {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!((m.pricing.base_cost_usd - usd).abs() < 1e-9, "{id}");
        assert!(m.capabilities.image_to_image && !m.capabilities.text_to_image, "{id}");
        assert_eq!(m.prompt.max_length, Some(0), "{id}: no prompt");
        assert_eq!(m.ref_inputs.as_ref().and_then(|r| r.roles.get("init")).map(|r| (r.required, r.max_count)), Some((true, 1)), "{id}");
    }
}

/// FLUX.1 [pro] on fal, carried as fal routes beside bfl/flux-kontext-* and
/// bfl/flux-pro-1.1-ultra (the hub-route policy, 2026-11-04):
/// - Kontext [pro] and [max]: "$0.04" and "$0.08 per images". No image goes to
///   `…/kontext[/max]/text-to-image`, one to `…/kontext[/max]` (`image_url`),
///   and 2 to 4 to `…/multi` (`image_urls`; BFL: `input_image` … `input_image_4`).
/// - 1.1 [pro] ultra: "$0.06 per images", with an optional image prompt
///   (`image_url`).
/// - Redux on 1.1 [pro] and on ultra: "$0.05 per megapixels"; ultra's output
///   is BFL's "4MP", billed as its 2752 × 1536.
/// - Fill: "$0.05 per megapixels", a mask where "white areas (100%) specify
///   areas for inpainting" (BFL).
/// - Erase: "$0.03 for the first megapixel generated … Each reference megapixel
///   also costs $0.004 set at 3 MP minimum", so $0.042 at least; its mask's
///   "white (255) marks pixels to erase", and it takes no prompt.
///
/// Fill and erase take a `region` too, drawn as their mask, as every
/// mask-taking row does.
/// @see <https://fal.ai/models/fal-ai/flux-pro/kontext/llms.txt> (2026-11-04)
/// @see <https://fal.ai/models/fal-ai/flux-pro/v1.1-ultra/llms.txt> (2026-11-04)
/// @see <https://fal.ai/models/fal-ai/flux-pro/v1.1/redux/llms.txt> (2026-11-04)
/// @see <https://fal.ai/models/fal-ai/flux-pro/v1/fill/llms.txt> (2026-11-04)
/// @see <https://fal.ai/models/fal-ai/flux-pro/v1/erase/llms.txt> (2026-11-04)
/// @see <https://api.bfl.ai/openapi.json> (2026-11-04)
#[test]
fn fal_flux_1_pro_rows_are_carried_with_fals_contract() {
    use litegen::capabilities::MaskConvention;
    let reg = registry();
    let kontext_ratios = ["21:9", "16:9", "4:3", "3:2", "1:1", "2:3", "3:4", "9:16", "9:21"];
    for (id, usd) in [("fal/flux-kontext-pro", 0.04), ("fal/flux-kontext-max", 0.08)] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!((m.pricing.base_cost_usd - usd).abs() < 1e-9, "{id}");
        assert!(m.capabilities.text_to_image && m.capabilities.image_to_image, "{id}");
        assert_eq!(m.ref_inputs.as_ref().map(|r| r.max_total), Some(4), "{id}: input_image … input_image_4");
        assert_eq!(aspect_ratios(&reg, id), kontext_ratios, "{id}");
        assert!(matches!(m.params.get("guidance_scale"), Some(ParamSpec::Float(g)) if (g.min, g.max, g.default) == (Some(1.0), Some(20.0), Some(3.5))), "{id}");
    }
    let ultra = reg.get("fal/flux-pro-1.1-ultra").expect("fal/flux-pro-1.1-ultra missing");
    assert!((ultra.pricing.base_cost_usd - 0.06).abs() < 1e-9);
    assert_eq!(ultra.ref_inputs.as_ref().and_then(|r| r.roles.get("redux")).map(|r| (r.required, r.max_count)), Some((false, 1)), "an optional image prompt");
    assert_eq!(aspect_ratios(&reg, "fal/flux-pro-1.1-ultra"), kontext_ratios);
    for (id, usd) in [("fal/flux-pro-1.1-redux", 0.05), ("fal/flux-pro-1.1-ultra-redux", 0.211_353_6)] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!((m.pricing.base_cost_usd - usd).abs() < 1e-9, "{id}: {}", m.pricing.base_cost_usd);
        assert!(m.capabilities.image_to_image && !m.capabilities.text_to_image && !m.prompt.required, "{id}: a variation of one image, the prompt optional");
        assert_eq!(m.ref_inputs.as_ref().and_then(|r| r.roles.get("init")).map(|r| (r.required, r.max_count)), Some((true, 1)), "{id}");
    }
    for (id, usd, prompt) in [("fal/flux-pro-fill", 0.05, true), ("fal/flux-pro-erase", 0.042, false)] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!((m.pricing.base_cost_usd - usd).abs() < 1e-9, "{id}");
        assert!(m.capabilities.inpainting, "{id}");
        let roles = &m.ref_inputs.as_ref().unwrap_or_else(|| panic!("{id} refs")).roles;
        assert_eq!(roles.get("init").map(|r| (r.required, r.max_count)), Some((true, 1)), "{id}");
        assert_eq!(roles.get("mask").map(|r| (r.max_count, r.convention)), Some((1, Some(MaskConvention::WhiteEdits))), "{id}");
        assert!(matches!(m.params.get("region"), Some(ParamSpec::Region(_))), "{id}: a region, drawn as the mask");
        assert_eq!(m.prompt.required, prompt, "{id}");
        assert_eq!(m.prompt.max_length == Some(0), !prompt, "{id}: erase takes no prompt");
    }
    // Erase grows its mask itself ("dilate_pixels … Number of pixels to expand the mask edges by",
    // 0 to 100, default 10): litegen's `mask_grow_px` goes to it, so no extra names it.
    // @see https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-pro/v1/erase (2026-12-23)
    let grows = |id: &str| reg.get(id).unwrap().ref_inputs.as_ref().unwrap().roles["mask"].native_grow;
    assert_eq!((grows("fal/flux-pro-fill"), grows("fal/flux-pro-erase")), (false, true));
    assert!(reg.get("fal/flux-pro-erase").unwrap().extra_allowlist.is_empty());
    // Try-on (2026-12-23): a person and one garment ("Multiple garments must be merged into a
    // single composite image"); "two 1024 × 1024 inputs and one 1024 × 1024 output cost $0.0475".
    // @see https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-pro/v1/vto (2026-12-23)
    // @see https://fal.ai/models/fal-ai/flux-pro/v1/vto/llms.txt (2026-12-23)
    let vto = reg.get("fal/flux-pro-vto").expect("fal/flux-pro-vto missing");
    assert!((vto.pricing.base_cost_usd - 0.0475).abs() < 1e-9);
    assert!(vto.capabilities.image_to_image && !vto.capabilities.text_to_image && vto.prompt.required);
    let roles = &vto.ref_inputs.as_ref().expect("fal/flux-pro-vto refs").roles;
    assert_eq!(roles.get("init").map(|r| (r.required, r.max_count)), Some((true, 1)), "the person");
    assert_eq!(roles.get("reference").map(|r| (r.required, r.max_count)), Some((true, 1)), "the garment");
    assert_eq!(enum_values(&reg, "fal/flux-pro-vto", "output_format"), ["jpeg", "png"]);
}

/// FLUX.2 [pro] outpaint on fal (`fal-ai/flux-2-pro/outpaint`): the init image
/// and "Pixels to expand on the left of the image" (`expand_left`, `_top`,
/// `_right`, `_bottom`, each 0 to 2048), with mode high | fast and auto_crop,
/// and no prompt. "$0.03 for the first megapixel of output, plus $0.015 per
/// extra megapixel of input and output": $0.045, one megapixel in and one out,
/// is the least an outpaint costs.
/// @see <https://fal.ai/models/fal-ai/flux-2-pro/outpaint/llms.txt> (2026-11-04)
#[test]
fn fal_flux_2_pro_outpaint_is_carried_with_fals_contract() {
    let reg = registry();
    let id = "fal/flux-2-pro-outpaint";
    let m = reg.get(id).expect("fal/flux-2-pro-outpaint missing");
    assert_eq!(m.docs_url.as_deref(), Some("https://fal.ai/models/fal-ai/flux-2-pro/outpaint/api"));
    assert!((m.pricing.base_cost_usd - 0.045).abs() < 1e-9);
    assert!(m.capabilities.image_to_image && !m.capabilities.text_to_image);
    match m.params.get("expand") {
        Some(ParamSpec::Expand(e)) => assert_eq!((e.max_px, e.centered_only), (Some(2048), false)),
        other => panic!("{id} expand: {other:?}"),
    }
    assert_eq!(m.prompt.max_length, Some(0), "the endpoint takes no prompt");
    let init = m.ref_inputs.as_ref().and_then(|r| r.roles.get("init")).map(|r| (r.required, r.min_count, r.max_count));
    assert_eq!(init, Some((true, 1, 1)));
    assert_eq!(enum_values(&reg, id, "output_format"), ["jpeg", "png"]);
    assert_eq!(m.extra_allowlist, ["mode", "auto_crop"]);
}

/// FLUX.2 on fal, carried as fal routes beside bfl/flux-2-* (the hub-route
/// policy, 2026-11-04). Each row is a text-to-image endpoint plus an `/edit`
/// twin that takes the images as `image_urls`.
/// - dev, turbo, flash (`fal-ai/flux-2[/turbo|/flash]`): "$0.012", "$0.008"
///   and "$0.005 per megapixel of input and output. Input images will be
///   resized to 1MP", with "A maximum of 4 images".
/// - [pro] (`fal-ai/flux-2-pro`): "$0.03 for the first output megapixel, plus
///   $0.015 per additional input or output megapixel, with megapixels rounded
///   up … 1 megapixel is 1024 × 1024 pixels".
/// - [max]: "$0.07. Each additional megapixel will cost $0.03. Input images
///   counted as processed megapixel".
/// - [flex]: "$0.05 per megapixel on both input and output side, rounded up".
///   An input counts at least one megapixel.
/// - [klein] 4B and 9B (`fal-ai/flux-2/klein/{4b,9b}`): "$0.005" and "$0.006"
///   per megapixel, their edits "$0.01" and "$0.011" per megapixel of input
///   and output. The base models are "$0.009" and "$0.011". All take at most
///   4 images.
///
/// Sides run 256 to 2048, BFL's FLUX.2 limit (fal states none for these, and
/// its own 1920×1080 price example is no multiple of 32), and 512 to 2048 on
/// dev, turbo and flash ("The width and height must be between 512 and 2048
/// pixels"). The 4 MP price bands cover that range.
/// @see <https://fal.ai/models/fal-ai/flux-2/edit/llms.txt> (2026-11-04)
/// @see <https://fal.ai/models/fal-ai/flux-2-pro/llms.txt> (2026-11-04)
/// @see <https://fal.ai/models/fal-ai/flux-2-max/edit/llms.txt> (2026-11-04)
/// @see <https://fal.ai/models/fal-ai/flux-2-flex/llms.txt> (2026-11-04)
/// @see <https://fal.ai/models/fal-ai/flux-2/klein/9b/edit/llms.txt> (2026-11-04)
/// @see <https://fal.ai/models/fal-ai/flux-2/klein/4b/base/edit/llms.txt> (2026-11-04)
#[test]
fn fal_flux_2_rows_are_carried_with_fals_contract() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    use litegen::capabilities::schema::SizeSpec;
    let reg = registry();
    /// One row's facts: the images it takes, its smallest side, its output
    /// formats, guidance and steps as (min, max, default), and whether it
    /// takes a negative prompt.
    struct Row {
        id: &'static str,
        images: u32,
        min_side: u32,
        formats: &'static [&'static str],
        guidance: Option<(f64, f64, f64)>,
        steps: Option<(i64, i64, i64)>,
        negative: bool,
    }
    const DEV: &[&str] = &["png", "webp", "jpeg"];
    const PRO: &[&str] = &["jpeg", "png"];
    // "New options: output_format (webp)", on [max] and its edit twin only (fal's changelog, 2026-12-02).
    const MAX: &[&str] = &["jpeg", "png", "webp"];
    let rows = [
        Row { id: "fal/flux-2", images: 4, min_side: 512, formats: DEV, guidance: Some((0.0, 20.0, 2.5)), steps: Some((4, 50, 28)), negative: false },
        Row { id: "fal/flux-2-turbo", images: 4, min_side: 512, formats: DEV, guidance: Some((0.0, 20.0, 2.5)), steps: None, negative: false },
        Row { id: "fal/flux-2-flash", images: 4, min_side: 512, formats: DEV, guidance: Some((0.0, 20.0, 2.5)), steps: None, negative: false },
        Row { id: "fal/flux-2-pro", images: 8, min_side: 256, formats: PRO, guidance: None, steps: None, negative: false },
        Row { id: "fal/flux-2-max", images: 8, min_side: 256, formats: MAX, guidance: None, steps: None, negative: false },
        Row { id: "fal/flux-2-flex", images: 8, min_side: 256, formats: PRO, guidance: Some((1.5, 10.0, 3.5)), steps: Some((2, 50, 28)), negative: false },
        Row { id: "fal/flux-2-klein-4b", images: 4, min_side: 256, formats: DEV, guidance: None, steps: Some((4, 8, 4)), negative: false },
        Row { id: "fal/flux-2-klein-9b", images: 4, min_side: 256, formats: DEV, guidance: None, steps: Some((4, 8, 4)), negative: false },
        Row {
            id: "fal/flux-2-klein-4b-base",
            images: 4,
            min_side: 256,
            formats: DEV,
            guidance: Some((0.0, 20.0, 5.0)),
            steps: Some((4, 50, 28)),
            negative: true,
        },
        Row {
            id: "fal/flux-2-klein-9b-base",
            images: 4,
            min_side: 256,
            formats: DEV,
            guidance: Some((0.0, 20.0, 5.0)),
            steps: Some((4, 50, 28)),
            negative: true,
        },
    ];
    for Row { id, images, min_side, formats, guidance, steps, negative } in rows {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert!(m.capabilities.text_to_image && m.capabilities.image_to_image, "{id}: text, and edits from images");
        assert!(m.docs_url.as_deref().is_some_and(|u| u.starts_with("https://fal.ai/models/fal-ai/flux-2")), "{id}: {:?}", m.docs_url);
        assert_eq!(m.ref_inputs.as_ref().map(|r| (r.max_total, r.roles.get("init").map(|i| i.max_count))), Some((images, Some(images))), "{id}");
        match m.params.get("size") {
            Some(ParamSpec::Size(SizeSpec::Freeform(s))) => {
                assert_eq!((s.min_width, s.max_width, s.min_height, s.max_height, s.multiple_of), (min_side, 2048, min_side, 2048, None), "{id}");
            }
            other => panic!("{id} size: {other:?}"),
        }
        assert_eq!(enum_values(&reg, id, "output_format"), formats, "{id}");
        match (m.params.get("guidance_scale"), guidance) {
            (Some(ParamSpec::Float(g)), Some((lo, hi, d))) => assert_eq!((g.min, g.max, g.default), (Some(lo), Some(hi), Some(d)), "{id} guidance"),
            (None, None) => {}
            (got, want) => panic!("{id} guidance_scale: {got:?}, want {want:?}"),
        }
        match (m.params.get("steps"), steps) {
            (Some(ParamSpec::Int(s)), Some((lo, hi, d))) => assert_eq!((s.min, s.max, s.default), (Some(lo), Some(hi), Some(d)), "{id} steps"),
            (None, None) => {}
            (got, want) => panic!("{id} steps: {got:?}, want {want:?}"),
        }
        assert_eq!(m.params.contains_key("negative_prompt"), negative, "{id}: only the klein base models take a negative prompt");
        assert!(m.params.contains_key("seed"), "{id}");
    }
    let price = |id: &str, size: Option<&str>, refs: usize| {
        let m = reg.get(id).unwrap();
        let mut req = serde_json::json!({ "model": id, "prompt": "x" });
        if let Some(s) = size {
            req["size"] = s.into();
        }
        if refs > 0 {
            req["reference_images"] =
                (0..refs).map(|i| serde_json::json!({ "type": "url", "value": format!("https://cdn.example/{i}.png"), "role": "init" })).collect();
        }
        let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
        unit_price_usd(m, &PriceFacts::new(m, &base, &req))
    };
    for (id, size, refs, usd) in [
        ("fal/flux-2", None, 0, 0.012),
        ("fal/flux-2", None, 1, 0.024),
        ("fal/flux-2-turbo", None, 1, 0.016),
        ("fal/flux-2-flash", None, 0, 0.005),
        ("fal/flux-2-flash", None, 2, 0.015),
        ("fal/flux-2-pro", None, 0, 0.03),
        ("fal/flux-2-pro", Some("1920x1080"), 0, 0.045),
        ("fal/flux-2-pro", Some("2048x2048"), 0, 0.075),
        ("fal/flux-2-pro", Some("1920x1080"), 2, 0.075),
        ("fal/flux-2-max", None, 0, 0.07),
        ("fal/flux-2-max", Some("1920x1080"), 1, 0.13),
        ("fal/flux-2-flex", Some("1920x1080"), 0, 0.10),
        ("fal/flux-2-flex", None, 1, 0.10),
        ("fal/flux-2-klein-4b", None, 0, 0.005),
        ("fal/flux-2-klein-4b", None, 1, 0.02),
        ("fal/flux-2-klein-9b", None, 0, 0.006),
        ("fal/flux-2-klein-9b", None, 1, 0.022),
        ("fal/flux-2-klein-4b-base", None, 1, 0.018),
        ("fal/flux-2-klein-9b-base", None, 0, 0.011),
        ("fal/flux-2-klein-9b-base", None, 1, 0.022),
    ] {
        let got = price(id, size, refs);
        assert!((got - usd).abs() < 1e-9, "{id} size {size:?} with {refs} images: {got} (want {usd})");
    }
}

/// FLUX 3 video on fal: three rows, each reached four ways (text, a first
/// frame, a first and a last frame, keyframes).
/// - `fal/flux-3-video`: `blackforestlabs/flux-3/{text,image,first-last-frame,keyframes}-to-video`,
///   5 to 20 s, 720p to 2160p. "$0.17 per second of generated video at 720p,
///   $0.29 per second at 1080p, $0.32 per second at 2K (1440p), and $0.47 per
///   second at 4K (2160p)". The first-last and keyframe endpoints price 720p and
///   1080p only, and the adapter refuses the rest there.
/// - `fal/flux-3-video-draft`: the four `/draft` twins, 720p with no resolution
///   field. "$0.06 per second of generated draft video (720p)".
/// - `fal/flux-3-max-video`: `blackforestlabs/flux-3-max/{text,image,keyframes}-to-video`,
///   720p | 1080p | 2K | 4K, a seed, and the last frame as image-to-video's
///   `end_image_url`. "Video costs $0.17 per second at 720p, $0.29 per second at
///   1080p, $0.40 per second at 2K and $0.80 per second at 4K" (all three pages).
///
/// Keyframes are "a position at 24 fps", at most 10.
/// @see <https://fal.ai/models/blackforestlabs/flux-3/text-to-video/llms.txt> (2026-12-23)
/// @see <https://fal.ai/models/blackforestlabs/flux-3/first-last-frame-to-video/llms.txt> (2026-12-23)
/// @see <https://fal.ai/models/blackforestlabs/flux-3/text-to-video/draft/llms.txt> (2026-12-23)
/// @see <https://fal.ai/models/blackforestlabs/flux-3-max/text-to-video/llms.txt> (2026-12-23)
/// @see <https://docs.bfl.ml/cookbook/video_start_from_images.md> (2026-11-04)
#[test]
fn fal_flux_3_video_rows_are_carried_with_fals_contract() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    let reg = registry();
    let ratios = ["21:9", "2:1", "16:9", "4:3", "1:1", "3:4", "9:16"];
    for (id, resolutions, extra, docs) in [
        ("fal/flux-3-video", vec!["720p", "1080p", "1440p", "2160p"], "safety_tolerance", "https://fal.ai/models/blackforestlabs/flux-3/text-to-video/api"),
        ("fal/flux-3-video-draft", vec![], "safety_tolerance", "https://fal.ai/models/blackforestlabs/flux-3/text-to-video/draft/api"),
        ("fal/flux-3-max-video", vec!["720p", "1080p", "2K", "4K"], "reasoning_level", "https://fal.ai/models/blackforestlabs/flux-3-max/text-to-video/api"),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.docs_url.as_deref(), Some(docs), "{id}");
        assert!(m.capabilities.text_to_video && m.capabilities.image_to_video, "{id}");
        match m.params.get("duration_seconds") {
            Some(ParamSpec::Int(d)) => assert_eq!((d.min, d.max, d.default), (Some(5), Some(20), Some(5)), "{id}"),
            other => panic!("{id} duration_seconds: {other:?}"),
        }
        assert_eq!(enum_values(&reg, id, "resolution"), resolutions, "{id}");
        assert_eq!(aspect_ratios(&reg, id), ratios, "{id}");
        assert!(matches!(m.params.get("audio"), Some(ParamSpec::Bool(b)) if b.default == Some(true)), "{id}: audio on by default");
        let refs = m.ref_inputs.as_ref().unwrap_or_else(|| panic!("{id} has no ref_inputs"));
        assert_eq!(refs.roles.get("keyframe").map(|r| r.max_count), Some(10), "{id}");
        for role in ["first_frame", "last_frame"] {
            assert_eq!(refs.roles.get(role).map(|r| (r.required, r.max_count)), Some((false, 1)), "{id} {role}");
        }
        assert_eq!(m.extra_allowlist, [extra], "{id}");
        assert_eq!(m.params.contains_key("seed"), id == "fal/flux-3-max-video", "{id}: only Max takes a seed");
    }
    let price = |id: &str, mut req: serde_json::Value| {
        let m = reg.get(id).unwrap();
        req["model"] = id.into();
        req["prompt"] = "x".into();
        let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
        unit_price_usd(m, &PriceFacts::new(m, &base, &req))
    };
    for (id, req, usd) in [
        ("fal/flux-3-video", serde_json::json!({}), 0.85),
        ("fal/flux-3-video", serde_json::json!({ "duration_seconds": 10, "resolution": "1080p" }), 2.9),
        ("fal/flux-3-video", serde_json::json!({ "resolution": "1440p" }), 1.6),
        ("fal/flux-3-video", serde_json::json!({ "duration_seconds": 20, "resolution": "2160p" }), 9.4),
        ("fal/flux-3-video-draft", serde_json::json!({}), 0.3),
        ("fal/flux-3-video-draft", serde_json::json!({ "duration_seconds": 20 }), 1.2),
        ("fal/flux-3-max-video", serde_json::json!({}), 0.85),
        ("fal/flux-3-max-video", serde_json::json!({ "duration_seconds": 8, "resolution": "1080p" }), 2.32),
        ("fal/flux-3-max-video", serde_json::json!({ "resolution": "2K" }), 2.0),
        ("fal/flux-3-max-video", serde_json::json!({ "duration_seconds": 10, "resolution": "4K" }), 8.0),
    ] {
        let got = price(id, req.clone());
        assert!((got - usd).abs() < 1e-9, "{id} {req}: {got} (want {usd})");
    }
}

// ─── fal: new image and video rows, vendor facts read 2026-12-23 ─────────────

/// FLUX 3.1 Image on fal and its fast mode: `blackforestlabs/flux-3.1/text-to-image`
/// with its `/edit-image` twin, and the same pair under `/fast`. resolution
/// "1k" | "2k" | "4k" (default 1k), aspect_ratio "auto" + 14, output_format
/// jpeg | png, bounding_boxes "maxItems": 32, edits "image_urls … maxItems": 10;
/// no seed and no size. "$0.03 at 1K, $0.06 at 2K, and $0.28 at 4K per image";
/// fast "$0.015 at 1K, $0.04 at 2K, and $0.11 at 4K". "aspect ratio and the
/// number of reference images (up to 10) do not change it".
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3.1/text-to-image> (2026-12-23)
/// @see <https://fal.ai/models/blackforestlabs/flux-3.1/edit-image/llms.txt> (2026-12-23)
/// @see <https://fal.ai/models/blackforestlabs/flux-3.1/fast/edit-image/llms.txt> (2026-12-23)
#[test]
fn fal_flux_3_1_image_rows_are_carried_with_fals_contract() {
    use litegen::capabilities::LayoutKind;
    let reg = registry();
    let ratios = ["21:9", "2:1", "16:9", "3:2", "7:5", "4:3", "5:4", "1:1", "4:5", "3:4", "5:7", "2:3", "9:16", "1:2"];
    for (id, prices, docs) in [
        ("fal/flux-3.1-image", [0.03, 0.06, 0.28], "https://fal.ai/models/blackforestlabs/flux-3.1/text-to-image/api"),
        ("fal/flux-3.1-image-fast", [0.015, 0.04, 0.11], "https://fal.ai/models/blackforestlabs/flux-3.1/fast/text-to-image/api"),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.docs_url.as_deref(), Some(docs), "{id}");
        assert!(m.capabilities.text_to_image && m.capabilities.image_to_image && m.prompt.required, "{id}");
        assert_eq!(enum_values(&reg, id, "resolution"), ["1K", "2K", "4K"], "{id}");
        assert_eq!(enum_values(&reg, id, "output_format"), ["jpeg", "png"], "{id}");
        assert_eq!(aspect_ratios(&reg, id), ratios, "{id}");
        assert!(!m.params.contains_key("size") && !m.params.contains_key("seed"), "{id}: neither endpoint takes one");
        match m.params.get("layout") {
            Some(ParamSpec::Layout(l)) => assert_eq!((l.kinds.as_slice(), l.max_items), (&[LayoutKind::Object, LayoutKind::Text][..], 32), "{id}"),
            other => panic!("{id} layout: {other:?}"),
        }
        assert_eq!(m.ref_inputs.as_ref().and_then(|r| r.roles.get("init")).map(|r| (r.required, r.max_count)), Some((false, 10)), "{id}");
        assert_eq!(m.extra_allowlist, ["safety_tolerance", "enable_prompt_expansion"], "{id}");
        for (tier, usd) in ["1K", "2K", "4K"].into_iter().zip(prices) {
            let got = fal_price(&reg, id, serde_json::json!({ "resolution": tier }));
            assert!((got - usd).abs() < 1e-9, "{id} at {tier}: {got} (want {usd})");
        }
        // An edit costs what a generation does.
        let edit = fal_price(&reg, id, serde_json::json!({ "reference_images": [{ "type": "url", "value": "https://cdn.example/a.png" }] }));
        assert!((edit - prices[0]).abs() < 1e-9, "{id} edit: {edit}");
    }
}

/// FLUX 3.1 Video on fal and its fast mode, each reached three ways: text, a
/// first frame, or up to 8 reference images
/// (`blackforestlabs/flux-3.1[/fast]/{text,image,reference}-to-video`). 5 to
/// 20 whole seconds, 720p to 2160p, aspect_ratio "auto" + 8 on all three; no
/// seed, no audio switch and no last frame. "$0.12 per second at 720p, $0.22 at
/// 1080p, $0.28 at 1440p, and $0.41 at 4K", with references "$0.13 … $0.23 …
/// $0.30 … $0.44"; fast "$0.10 … $0.20 … $0.26 … $0.39", with references
/// "$0.11 … $0.21 … $0.28 … $0.42". The rows bill these list prices: the
/// "Limited-time offer" (25% off until January 6, 2027) is left out.
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3.1/reference-to-video> (2026-12-23)
/// @see <https://fal.ai/models/blackforestlabs/flux-3.1/text-to-video/llms.txt> (2026-12-23)
/// @see <https://fal.ai/models/blackforestlabs/flux-3.1/reference-to-video/llms.txt> (2026-12-23)
/// @see <https://fal.ai/models/blackforestlabs/flux-3.1/fast/text-to-video/llms.txt> (2026-12-23)
/// @see <https://fal.ai/models/blackforestlabs/flux-3.1/fast/reference-to-video/llms.txt> (2026-12-23)
#[test]
fn fal_flux_3_1_video_rows_are_carried_with_fals_contract() {
    let reg = registry();
    let tiers = ["720p", "1080p", "1440p", "2160p"];
    for (id, plain, with_references, docs) in [
        ("fal/flux-3.1-video", [0.12, 0.22, 0.28, 0.41], [0.13, 0.23, 0.30, 0.44], "https://fal.ai/models/blackforestlabs/flux-3.1/text-to-video/api"),
        (
            "fal/flux-3.1-video-fast",
            [0.10, 0.20, 0.26, 0.39],
            [0.11, 0.21, 0.28, 0.42],
            "https://fal.ai/models/blackforestlabs/flux-3.1/fast/text-to-video/api",
        ),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.docs_url.as_deref(), Some(docs), "{id}");
        assert!(m.capabilities.text_to_video && m.capabilities.image_to_video && m.prompt.required, "{id}");
        match m.params.get("duration_seconds") {
            Some(ParamSpec::Int(d)) => assert_eq!((d.min, d.max, d.default), (Some(5), Some(20), Some(5)), "{id}"),
            other => panic!("{id} duration_seconds: {other:?}"),
        }
        assert_eq!(enum_values(&reg, id, "resolution"), tiers, "{id}");
        assert_eq!(aspect_ratios(&reg, id), ["21:9", "2:1", "16:9", "4:3", "1:1", "3:4", "9:16", "9:21"], "{id}");
        for k in ["seed", "audio", "fps", "negative_prompt"] {
            assert!(!m.params.contains_key(k), "{id}: no endpoint takes {k}");
        }
        let roles = &m.ref_inputs.as_ref().unwrap_or_else(|| panic!("{id} refs")).roles;
        assert_eq!(roles.get("first_frame").map(|r| (r.required, r.max_count)), Some((false, 1)), "{id}");
        assert_eq!(roles.get("reference").map(|r| (r.max_count, r.not_with.clone())), Some((8, vec!["first_frame".to_string()])), "{id}");
        assert_eq!(roles.len(), 2, "{id}: no last frame and no keyframes");
        assert_eq!(m.extra_allowlist, ["safety_tolerance"], "{id}");
        for (i, tier) in tiers.into_iter().enumerate() {
            for (seconds, refs, usd) in [
                (5.0, serde_json::json!([]), plain[i] * 5.0),
                (12.0, serde_json::json!([{ "type": "url", "value": "https://cdn.example/a.png", "role": "first_frame" }]), plain[i] * 12.0),
                (5.0, serde_json::json!([{ "type": "url", "value": "https://cdn.example/a.png", "role": "reference" }]), with_references[i] * 5.0),
            ] {
                let got = fal_price(&reg, id, serde_json::json!({ "resolution": tier, "duration_seconds": seconds, "reference_images": refs }));
                assert!((got - usd).abs() < 1e-9, "{id} {tier} {seconds} s {refs}: {got} (want {usd})");
            }
        }
    }
}

/// FLUX 3's extend-video on fal, a litegen `extend` operation, and its draft
/// twin: "Extend a video, continuing from the source clip's final frames". The
/// source is "MP4, under 50 MB and under 15 seconds"; the answer is the new
/// footage alone (BFL's cookbook joins the source and the continuation itself),
/// 5 to 20 whole seconds. "$0.41 per second of generated video at 720p, and
/// $0.53 per second at 1080p": the schema's 1440p and 2160p have no price, so
/// the row leaves them out. The draft is "$0.12 per second of generated draft
/// video (720p)", with no resolution field.
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/extend-video> (2026-12-23)
/// @see <https://fal.ai/models/blackforestlabs/flux-3/extend-video/llms.txt> (2026-12-23)
/// @see <https://fal.ai/models/blackforestlabs/flux-3/extend-video/draft/llms.txt> (2026-12-23)
/// @see <https://docs.bfl.ml/cookbook/video_edit_recast_continue.md> (2026-12-23)
#[test]
fn fal_flux_3_extend_video_rows_are_carried_with_fals_contract() {
    use litegen::capabilities::{ExtendOutput, ModelTask};
    let reg = registry();
    // "under 50 MB and under 15 seconds"; the draft's "at most 50 MiB" names no length.
    for (id, resolutions, longest, docs) in [
        ("fal/flux-3-extend-video", vec!["720p", "1080p"], Some(15.0), "https://fal.ai/models/blackforestlabs/flux-3/extend-video/api"),
        ("fal/flux-3-extend-video-draft", vec![], None, "https://fal.ai/models/blackforestlabs/flux-3/extend-video/draft/api"),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!((m.task, m.docs_url.as_deref()), (ModelTask::Extend, Some(docs)), "{id}");
        match m.params.get("source_video") {
            Some(ParamSpec::SourceVideo(s)) => assert_eq!(
                (s.formats.as_slice(), s.max_duration_s, s.own_generations_only, s.extend_output),
                (&["mp4".to_string()][..], longest, false, Some(ExtendOutput::Added)),
                "{id}"
            ),
            other => panic!("{id} source_video: {other:?}"),
        }
        assert_eq!(enum_values(&reg, id, "direction"), ["forward"], "{id}: it continues the clip's final frames");
        match m.params.get("duration_seconds") {
            Some(ParamSpec::Int(d)) => assert_eq!((d.min, d.max, d.default), (Some(5), Some(20), Some(5)), "{id}"),
            other => panic!("{id} duration_seconds: {other:?}"),
        }
        assert_eq!(enum_values(&reg, id, "resolution"), resolutions, "{id}");
        assert_eq!(aspect_ratios(&reg, id), ["21:9", "2:1", "16:9", "4:3", "1:1", "3:4", "9:16"], "{id}");
        assert!(matches!(m.params.get("audio"), Some(ParamSpec::Bool(b)) if b.default == Some(true)), "{id}");
        assert!(m.prompt.required && m.ref_inputs.is_none(), "{id}: a prompt and the clip, no images");
        assert_eq!(m.extra_allowlist, ["safety_tolerance"], "{id}");
    }
    for (id, req, usd) in [
        ("fal/flux-3-extend-video", serde_json::json!({}), 2.05),
        ("fal/flux-3-extend-video", serde_json::json!({ "duration_seconds": 10, "resolution": "1080p" }), 5.3),
        ("fal/flux-3-extend-video-draft", serde_json::json!({}), 0.6),
        ("fal/flux-3-extend-video-draft", serde_json::json!({ "duration_seconds": 20 }), 2.4),
    ] {
        let got = fal_price(&reg, id, req.clone());
        assert!((got - usd).abs() < 1e-9, "{id} {req}: {got} (want {usd})");
    }
}

/// LTX-2.5 on fal, the generation after fal/ltx-2.3, in its two tiers
/// (`lightricks/ltx-2.5/{text,image}-to-video/{pro,fast}`): 16:9 | 9:16, audio
/// by default, a last frame as image-to-video's `end_image_url`, no seed.
/// - Pro: 6 | 8 | 10 s, 24 | 25 | 50 fps, 720p | 1080p (default 1080p), "$0.12
///   per second for 720p or $0.17 per second for 1080p".
/// - Fast: 6 to 20 s in twos, 24 | 25 | 48 | 50 fps, 720p to 2160p, "$0.09 at
///   720p, $0.13 at 1080p, $0.19 at 1440p, and $0.30 at 4K" a second. Its clips
///   over 10 s are 720p or 1080p at 24 or 25 fps only (fal.rs `route`).
///
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=lightricks/ltx-2.5/image-to-video/pro> (2026-12-23)
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=lightricks/ltx-2.5/image-to-video/fast> (2026-12-23)
/// @see <https://fal.ai/models/lightricks/ltx-2.5/text-to-video/pro/llms.txt> (2026-12-23)
/// @see <https://fal.ai/models/lightricks/ltx-2.5/text-to-video/fast/llms.txt> (2026-12-23)
#[test]
fn fal_ltx_2_5_rows_are_carried_with_fals_contract() {
    let reg = registry();
    for (id, seconds, fps, resolutions, docs) in [
        ("fal/ltx-2.5-pro", vec![6.0, 8.0, 10.0], vec![24, 25, 50], vec!["720p", "1080p"], "https://fal.ai/models/lightricks/ltx-2.5/text-to-video/pro/api"),
        (
            "fal/ltx-2.5-fast",
            vec![6.0, 8.0, 10.0, 12.0, 14.0, 16.0, 18.0, 20.0],
            vec![24, 25, 48, 50],
            vec!["720p", "1080p", "1440p", "2160p"],
            "https://fal.ai/models/lightricks/ltx-2.5/text-to-video/fast/api",
        ),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.docs_url.as_deref(), Some(docs), "{id}");
        assert!(m.capabilities.text_to_video && m.capabilities.image_to_video, "{id}");
        assert_eq!((m.prompt.required, m.prompt.max_length), (true, Some(5000)), "{id}");
        match m.params.get("duration_seconds") {
            Some(ParamSpec::Float(d)) => assert_eq!((d.values.clone(), d.default), (seconds, Some(6.0)), "{id}"),
            other => panic!("{id} duration_seconds: {other:?}"),
        }
        match m.params.get("fps") {
            Some(ParamSpec::Int(f)) => assert_eq!((f.values.clone(), f.default), (fps, Some(25)), "{id}"),
            other => panic!("{id} fps: {other:?}"),
        }
        assert_eq!(enum_values(&reg, id, "resolution"), resolutions, "{id}");
        assert_eq!(aspect_ratios(&reg, id), ["16:9", "9:16"], "{id}: what both modes take");
        assert!(matches!(m.params.get("audio"), Some(ParamSpec::Bool(b)) if b.default == Some(true)), "{id}");
        assert!(!m.params.contains_key("seed"), "{id}: LTX-2.5 takes none");
        let roles = &m.ref_inputs.as_ref().unwrap_or_else(|| panic!("{id} refs")).roles;
        assert_eq!(roles.get("first_frame").map(|r| (r.required, r.max_count)), Some((false, 1)), "{id}");
        assert_eq!(roles.get("last_frame").map(|r| (r.max_count, r.needs_first_frame)), Some((1, true)), "{id}");
        assert_eq!(m.extra_allowlist, ["camera_motion"], "{id}");
    }
    for (id, req, usd) in [
        ("fal/ltx-2.5-pro", serde_json::json!({}), 1.02),
        ("fal/ltx-2.5-pro", serde_json::json!({ "duration_seconds": 10.0, "resolution": "720p" }), 1.2),
        ("fal/ltx-2.5-fast", serde_json::json!({}), 0.78),
        ("fal/ltx-2.5-fast", serde_json::json!({ "duration_seconds": 20.0, "resolution": "720p" }), 1.8),
        ("fal/ltx-2.5-fast", serde_json::json!({ "duration_seconds": 10.0, "resolution": "1440p" }), 1.9),
        ("fal/ltx-2.5-fast", serde_json::json!({ "duration_seconds": 8.0, "resolution": "2160p" }), 2.4),
    ] {
        let got = fal_price(&reg, id, req.clone());
        assert!((got - usd).abs() < 1e-9, "{id} {req}: {got} (want {usd})");
    }
}

/// Bria's FIBO models on fal, a generation and an edit row for each of 2.0 and
/// 1.5:
/// - FIBO 2 (`bria/fibo-2/generate`): 21 aspect ratios, four styles (never
///   beside a reference image), "Each 1K (approximately 1MP) image costs $0.04,
///   and each 2K image costs $0.06"; one reference image ("inspire mode").
/// - FIBO 2 Edit (`bria/fibo-2/edit`): "1-4 images to edit", an optional mask,
///   "white where the model should edit", "Single-image requests only", its
///   edit "with its own pixels outside the mask"; "$0.04 per image".
/// - FIBO Gen 1.5 (`bria/fibo-gen-1.5/text-to-image`): nine ratios, "1MP" |
///   "4MP" (litegen's 1K and 2K), $0.04 an image either way.
/// - FIBO Edit 1.5 (`bria/fibo-edit-1.5/edit`): "1-4 reference images", the
///   same mask, nine ratios, $0.04 an image.
///
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-2/generate> (2026-12-23)
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-2/edit> (2026-12-23)
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-gen-1.5/text-to-image> (2026-12-23)
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-edit-1.5/edit> (2026-12-23)
/// @see <https://fal.ai/models/bria/fibo-2/generate/llms.txt> (2026-12-23)
#[test]
fn fal_bria_fibo_rows_are_carried_with_fals_contract() {
    use litegen::capabilities::{MaskConvention, PreservesUnmasked};
    let reg = registry();
    let fibo_2 = [
        "1:1", "1:2", "1:3", "1:4", "1:5", "2:1", "2:3", "3:1", "3:2", "3:4", "4:1", "4:3", "4:5", "5:1", "5:4", "9:16", "9:21", "10:16", "16:9", "16:10",
        "21:9",
    ];
    let fibo_1_5 = ["1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9"];
    for (id, endpoint, ratios, one_k, two_k) in [
        ("fal/bria-fibo-2", "bria/fibo-2/generate", &fibo_2[..], 0.04, 0.06),
        ("fal/bria-fibo-gen-1.5", "bria/fibo-gen-1.5/text-to-image", &fibo_1_5[..], 0.04, 0.04),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.docs_url.as_deref(), Some(format!("https://fal.ai/models/{endpoint}/api").as_str()), "{id}");
        assert!(m.capabilities.text_to_image && !m.capabilities.image_to_image && m.prompt.required, "{id}");
        assert_eq!(aspect_ratios(&reg, id), ratios, "{id}");
        assert_eq!(enum_values(&reg, id, "resolution"), ["1K", "2K"], "{id}");
        assert!(matches!(m.params.get("seed"), Some(ParamSpec::Seed(s)) if (s.min, s.max) == (0, 2_147_483_647)), "{id}");
        for (tier, usd) in [("1K", one_k), ("2K", two_k)] {
            let got = fal_price(&reg, id, serde_json::json!({ "resolution": tier }));
            assert!((got - usd).abs() < 1e-9, "{id} at {tier}: {got} (want {usd})");
        }
    }
    assert_eq!(enum_values(&reg, "fal/bria-fibo-2", "style"), ["Kodak Film", "Hard Flash", "Hazy Dreamy", "Rough Realism"]);
    let reference = reg.get("fal/bria-fibo-2").and_then(|m| m.ref_inputs.as_ref()).and_then(|r| r.roles.get("redux"));
    assert_eq!(reference.map(|r| (r.required, r.max_count)), Some((false, 1)), "an image prompt, not an image to edit");
    assert!(reg.get("fal/bria-fibo-gen-1.5").unwrap().ref_inputs.is_none(), "text only");
    for (id, endpoint, ratios, preserves) in [
        ("fal/bria-fibo-2-edit", "bria/fibo-2/edit", &fibo_2[..], Some(PreservesUnmasked::Exact)),
        ("fal/bria-fibo-edit-1.5", "bria/fibo-edit-1.5/edit", &fibo_1_5[..], Some(PreservesUnmasked::Unspecified)),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.docs_url.as_deref(), Some(format!("https://fal.ai/models/{endpoint}/api").as_str()), "{id}");
        assert!((m.pricing.base_cost_usd - 0.04).abs() < 1e-9 && m.pricing.variable_pricing.is_empty(), "{id}");
        assert!(m.capabilities.image_to_image && m.capabilities.inpainting && !m.capabilities.text_to_image && m.prompt.required, "{id}");
        assert_eq!(aspect_ratios(&reg, id), ratios, "{id}");
        let roles = &m.ref_inputs.as_ref().unwrap_or_else(|| panic!("{id} refs")).roles;
        assert_eq!(roles.get("init").map(|r| (r.required, r.max_count)), Some((true, 4)), "{id}");
        assert_eq!(roles.get("mask").map(|r| (r.required, r.max_count, r.convention)), Some((false, 1, Some(MaskConvention::WhiteEdits))), "{id}");
        assert_eq!(m.preserves_unmasked, preserves, "{id}");
        assert!(!m.params.contains_key("resolution") && !m.params.contains_key("style"), "{id}: neither edit endpoint takes one");
    }
}

/// Bria's FIBO-Edit-1.5 people endpoints on fal: one person (`init`) and one
/// to three images of what they wear or hold (`reference`), an optional
/// prompt, and "$0.04, regardless of resolution". "Left unset, the output
/// keeps the ratio of the person image."
///
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-edit-1.5/virtual-try-on> (2026-12-23)
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-edit-1.5/product-holding> (2026-12-23)
/// @see <https://fal.ai/models/bria/fibo-edit-1.5/virtual-try-on/llms.txt> (2026-12-23)
/// @see <https://fal.ai/models/bria/fibo-edit-1.5/product-holding/llms.txt> (2026-12-23)
#[test]
fn fal_bria_people_rows_are_carried_with_fals_contract() {
    let reg = registry();
    for (id, endpoint) in [("fal/bria-virtual-try-on", "bria/fibo-edit-1.5/virtual-try-on"), ("fal/bria-product-holding", "bria/fibo-edit-1.5/product-holding")]
    {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.docs_url.as_deref(), Some(format!("https://fal.ai/models/{endpoint}/api").as_str()), "{id}");
        assert!((m.pricing.base_cost_usd - 0.04).abs() < 1e-9 && m.pricing.variable_pricing.is_empty(), "{id}");
        assert!(m.capabilities.image_to_image && !m.capabilities.text_to_image && !m.capabilities.inpainting, "{id}");
        assert!(!m.prompt.required && m.prompt.max_length != Some(0), "{id}: the instruction is optional");
        assert_eq!(aspect_ratios(&reg, id), ["1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9"], "{id}");
        assert!(matches!(m.params.get("seed"), Some(ParamSpec::Seed(s)) if (s.min, s.max) == (0, 2_147_483_647)), "{id}");
        let refs = m.ref_inputs.as_ref().unwrap_or_else(|| panic!("{id} refs"));
        assert_eq!(refs.roles.get("init").map(|r| (r.required, r.max_count)), Some((true, 1)), "{id}: the person");
        assert_eq!(refs.roles.get("reference").map(|r| (r.required, r.min_count, r.max_count)), Some((true, 1, 3)), "{id}");
        assert_eq!(refs.max_total, 4, "{id}");
    }
}

/// Bria's image operations on fal:
/// - GenFill v2: a prompt fills a mask (255 white is filled, Bria), "steps_num"
///   20 to 50 (default 30); $0.04 a megapixel.
/// - Eraser: "White marks what to remove, black what to keep", no prompt;
///   "$0.04 per image".
/// - Expand: litegen's `expand` as a canvas "under 25 megapixels", an
///   optional prompt; "$0.04 per image".
/// - Replace Background: a `background_swap`; $0.04 an image.
/// - Increase Resolution: 2x or 4x, png | jpeg; "$0.04 per image".
/// - Upscale Exact: "$0.08 for output images up to 24 MP"; the scale fields
///   would move the price, so the row has none.
/// - Guided Remove Background ("$0.03 per image") and Extract Object ($0.02 an
///   image): a cutout the prompt describes.
///
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/genfill/v2> (2026-12-23)
/// @see <https://docs.bria.ai/image-editing/editing/gen-fill.md> (2026-12-23)
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-edit-1.5/eraser> (2026-12-23)
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-edit-1.5/expand> (2026-12-23)
/// @see <https://fal.ai/models/bria/upscale/image/exact/llms.txt> (2026-12-23)
#[test]
fn fal_bria_operations_are_carried_with_fals_contract() {
    use litegen::capabilities::{MaskConvention, ModelTask};
    let reg = registry();
    for (id, endpoint, usd, takes_prompt) in [
        ("fal/bria-genfill-v2", "bria/genfill/v2", 0.04, true),
        ("fal/bria-eraser", "bria/fibo-edit-1.5/eraser", 0.04, false),
        ("fal/bria-expand", "bria/fibo-edit-1.5/expand", 0.04, true),
        ("fal/bria-replace-background", "bria/replace-background", 0.04, true),
        ("fal/bria-increase-resolution", "bria/increase-resolution", 0.04, false),
        ("fal/bria-upscale-exact", "bria/upscale/image/exact", 0.08, false),
        ("fal/bria-guided-remove-background", "bria/guided-remove-background", 0.03, true),
        ("fal/bria-extract-object", "bria/extract-object", 0.02, true),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.docs_url.as_deref(), Some(format!("https://fal.ai/models/{endpoint}/api").as_str()), "{id}");
        assert!((m.pricing.base_cost_usd - usd).abs() < 1e-9 && m.pricing.variable_pricing.is_empty(), "{id}: {}", m.pricing.base_cost_usd);
        assert!(m.capabilities.image_to_image && !m.capabilities.text_to_image, "{id}");
        assert_eq!(m.prompt.max_length != Some(0), takes_prompt, "{id}: prompt");
        // The outpainter alone makes do without its prompt.
        assert_eq!(m.prompt.required, takes_prompt && id != "fal/bria-expand", "{id}: prompt required");
        assert_eq!(m.ref_inputs.as_ref().and_then(|r| r.roles.get("init")).map(|r| (r.required, r.max_count)), Some((true, 1)), "{id}");
        assert_eq!(m.task == ModelTask::BackgroundSwap, id == "fal/bria-replace-background", "{id}: {:?}", m.task);
    }
    for id in ["fal/bria-genfill-v2", "fal/bria-eraser"] {
        let m = reg.get(id).unwrap();
        assert!(m.capabilities.inpainting, "{id}");
        assert_eq!(
            m.ref_inputs.as_ref().and_then(|r| r.roles.get("mask")).map(|r| (r.max_count, r.convention)),
            Some((1, Some(MaskConvention::WhiteEdits))),
            "{id}"
        );
    }
    assert!(
        matches!(reg.get("fal/bria-genfill-v2").unwrap().params.get("steps"), Some(ParamSpec::Int(s)) if (s.min, s.max, s.default) == (Some(20), Some(50), Some(30)))
    );
    match reg.get("fal/bria-expand").unwrap().params.get("expand") {
        Some(ParamSpec::Expand(x)) => assert_eq!((x.required, x.centered_only, x.max_px), (true, false, None), "a canvas area is the only limit"),
        other => panic!("fal/bria-expand: {other:?}"),
    }
    for id in ["fal/bria-increase-resolution", "fal/bria-upscale-exact"] {
        assert_eq!(enum_values(&reg, id, "output_format"), ["png", "jpeg"], "{id}");
    }
    let exact = reg.get("fal/bria-upscale-exact").unwrap();
    assert_eq!(exact.extra_allowlist, ["preserve_alpha"], "no upscale_factor or output size: they set the price");
}

// ─── 2026-11-09 provider audit (docs/superpowers/2026-11-09-provider-audit.md) ───

/// Ideogram 4.5's v2 schema caps the prompt: `prompt` "minLength: 1",
/// "maxLength: 10000". A longer prompt is refused here, not by Ideogram.
/// @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (2026-11-09)
#[test]
fn ideogram_4_5_prompt_is_capped_at_the_v2_schema_limit() {
    let reg = registry();
    let schema = reg.get("ideogram/ideogram-4-5").expect("ideogram/ideogram-4-5 missing");
    assert_eq!(schema.prompt.max_length, Some(10000), "/v2/image/generate/ideogram-4-5 prompt maxLength");
}

/// AnimateDiff's pinned version documents its seed as "Seed (0 = random,
/// maximum: 2147483647)".
/// @see <https://replicate.com/lucataco/animate-diff/versions/beecf59c4aee8d81bf04f0381033dfa10dc16e845b4ae00d281e2fa377e48a9f> (2026-11-09)
#[test]
fn replicate_animatediff_seed_stops_at_the_versions_maximum() {
    let reg = registry();
    let schema = reg.get("replicate/video").expect("replicate/video missing");
    match schema.params.get("seed") {
        Some(ParamSpec::Seed(s)) => assert_eq!(s.max, 2_147_483_647, "AnimateDiff seed maximum"),
        other => panic!("replicate/video seed is {other:?}"),
    }
}

/// The rows whose frame image sets the clip's shape (E5): with a
/// `first_frame`, `last_frame` or `init` image their adapter sends no ratio,
/// because the vendor takes none, so the validator refuses (`strict`) or drops
/// and names `aspect_ratio` instead of the adapter leaving it out unreported.
/// `always` where a `reference` image beside the frame changes nothing;
/// `without_references` everywhere else (a reference goes to a mode that takes
/// a ratio, or the vendor refuses the mix before anything is made).
#[test]
fn every_row_whose_frames_set_the_shape_declares_it() {
    use litegen::capabilities::FramesSetShape::{self, Always, WithoutReferences};
    use std::collections::BTreeMap;
    let expected: BTreeMap<String, FramesSetShape> = [
        // Kling: `kling_settings` puts `aspect_ratio` in text-to-video only.
        ("kling/video-kling-v2-5-turbo", WithoutReferences),
        ("kling/video-kling-v2-6", WithoutReferences),
        ("kling/video-kling-v3", WithoutReferences),
        ("kling/video-kling-v3-turbo", WithoutReferences),
        ("kling/video-kling-v4", WithoutReferences),
        ("kling/video-kling-v4-flash", WithoutReferences),
        ("kling/video-kling-v4-5-preview", WithoutReferences),
        // Kling's omni-video asks 3.0 Omni and O1 for a ratio only "When there is
        // no first frame or reference video", references or not.
        ("kling/video-kling-v3-omni", Always),
        ("kling/video-kling-o1", Always),
        // Seedance 2.5 and 2.6: with a first frame `ratio` "only supports
        // `adaptive`"; frames and references are never sent together.
        ("bytedance/dreamina-seedance-2-6-261215", WithoutReferences),
        ("bytedance/dreamina-seedance-2-6-flash-261215", WithoutReferences),
        ("bytedance/dreamina-seedance-2-5-260628", WithoutReferences),
        ("bytedance/dreamina-seedance-2-5-flash-261115", WithoutReferences),
        // TokenHub's Kling routes, through the same `kling_settings`.
        ("tokenhub/kling-video-v2.5-turbo", WithoutReferences),
        ("tokenhub/kling-video-v2.6", WithoutReferences),
        ("tokenhub/kling-video-v3", WithoutReferences),
        ("tokenhub/kling-video-v3-turbo", WithoutReferences),
        ("tokenhub/kling-video-v4", WithoutReferences),
        ("tokenhub/kling-video-v4-flash", WithoutReferences),
        // "V3 Omni / O1 在无首帧且无参考视频时必填": a ratio is for a request with no first frame.
        ("tokenhub/kling-video-v3-omni", Always),
        ("tokenhub/kling-video-o1", Always),
        // Vidu: only text2video and reference2video take an aspect ratio.
        ("vidu/viduq1", WithoutReferences),
        ("vidu/vidu2.0", WithoutReferences),
        ("vidu/viduq2-pro", WithoutReferences),
        ("vidu/viduq3-turbo", WithoutReferences),
        ("vidu/viduq3-pro", WithoutReferences),
        ("vidu/viduq4-preview", WithoutReferences),
        // PixVerse: only text/ takes an aspect ratio.
        ("pixverse/v3.5", WithoutReferences),
        ("pixverse/v4.5", WithoutReferences),
        ("pixverse/v5", WithoutReferences),
        ("pixverse/v6", WithoutReferences),
        ("pixverse/c1", WithoutReferences),
        ("pixverse/v6-max", WithoutReferences),
        // PixVerse's fusion/ takes one too, for reference images.
        ("pixverse/v7", WithoutReferences),
        ("pixverse/v5.6", WithoutReferences),
        ("pixverse/v5.5", WithoutReferences),
        // TokenHub: Hy, PixVerse, Vidu and MiniMax H3 take a ratio on text (and references) only.
        ("tokenhub/hy-video-v1.5", WithoutReferences),
        ("tokenhub/pixverse-video-v6.0", WithoutReferences),
        ("tokenhub/pixverse-video-v6.0-max", WithoutReferences),
        ("tokenhub/pixverse-video-c1", WithoutReferences),
        ("tokenhub/pixverse-video-v5.6", WithoutReferences),
        ("tokenhub/vidu-video-q4-preview", WithoutReferences),
        ("tokenhub/vidu-video-q3-pro", WithoutReferences),
        ("tokenhub/vidu-video-q3-turbo", WithoutReferences),
        ("tokenhub/vidu-video-q2-pro", WithoutReferences),
        ("tokenhub/minimax-video-h3", WithoutReferences),
        ("tokenhub/minimax-video-h3-max", WithoutReferences),
        ("tokenhub/minimax-video-h3-highspeed", WithoutReferences),
        ("tokenhub/minimax-video-h3-lite", WithoutReferences),
        // Ideogram: the three models without `frame_aspect`.
        ("ideogram/kling-3-standard", WithoutReferences),
        ("ideogram/minimax-h3", WithoutReferences),
        ("ideogram/seedance-2-5", WithoutReferences),
        // Runway resold: image-to-video's ratio is `Shape::None`, `Shape::AutoTier` or
        // `Shape::TierBySize` (Seedance: "the video keeps the frame's shape and `ratio` only sets
        // the resolution tier"). Kling 4 and 4 Flash stay on image-to-video with their references.
        // @see <https://docs.dev.runwayml.com/openapi.json> (2026-12-23)
        ("runway/seedance2", WithoutReferences),
        ("runway/seedance2_fast", WithoutReferences),
        ("runway/seedance2_mini", WithoutReferences),
        ("runway/seedance2_5", WithoutReferences),
        ("runway/seedance2_5_flash", WithoutReferences),
        ("runway/seedance2_6", WithoutReferences),
        ("runway/wan3", WithoutReferences),
        ("runway/wan3_prime", WithoutReferences),
        ("runway/kling_4_5", WithoutReferences),
        ("runway/pixverse_v7", WithoutReferences),
        ("runway/kling2.5_turbo_pro", WithoutReferences),
        ("runway/kling_4", Always),
        ("runway/kling_4_flash", Always),
        ("runway/grok_imagine_1_5", WithoutReferences),
        ("runway/grok_imagine_1_5_lite", WithoutReferences),
        ("runway/happyhorse_1_0", WithoutReferences),
        // MiniMax H3 direct: a first/last-frame request's ratio is "ignored and
        // treated as `adaptive`", and frames and references "cannot be mixed".
        ("minimax/MiniMax-H3", WithoutReferences),
        // The models fal resells whose image-to-video has no `aspect_ratio` (Seedance: "Always \"auto\" for
        // image-to-video"); Kling's reference-to-video takes one, beside a frame or not.
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=kling/v4/image-to-video> (2026-12-23)
        ("fal/seedance-2.6", WithoutReferences),
        ("fal/seedance-2.6-flash", WithoutReferences),
        ("fal/seedance-2.5", WithoutReferences),
        ("fal/seedance-2.5-flash", WithoutReferences),
        ("fal/kling-video-v4.5-preview", WithoutReferences),
        ("fal/kling-video-v4", WithoutReferences),
        ("fal/kling-video-v4-flash", WithoutReferences),
        ("fal/kling-video-v3-standard", WithoutReferences),
        ("fal/kling-video-v3-pro", WithoutReferences),
        ("fal/kling-video-v3-4k", WithoutReferences),
        ("fal/kling-video-v3-turbo-standard", WithoutReferences),
        ("fal/kling-video-v3-turbo-pro", WithoutReferences),
        ("fal/kling-video-o3-standard", WithoutReferences),
        ("fal/kling-video-o3-pro", WithoutReferences),
        ("fal/kling-video-o3-4k", WithoutReferences),
        ("fal/happy-horse-1.1", WithoutReferences),
        ("fal/wan-2.7-video", WithoutReferences),
        ("fal/minimax-h3", WithoutReferences),
        ("fal/minimax-h3-max", WithoutReferences),
        ("fal/minimax-h3-max-turbo", WithoutReferences),
        ("fal/pixverse-v7", WithoutReferences),
        ("fal/pixverse-v6-max", WithoutReferences),
        ("fal/vidu-q4", WithoutReferences),
        ("fal/vidu-q3", WithoutReferences),
        ("fal/vidu-q3-turbo", WithoutReferences),
        ("fal/grok-imagine-video-1.5", WithoutReferences),
        ("fal/grok-imagine-video-1.5-lite", WithoutReferences),
        ("fal/heygen-video", WithoutReferences),
        ("minimax/MiniMax-H3-Highspeed", WithoutReferences),
        ("minimax/MiniMax-H3-Lite", WithoutReferences),
        ("minimax/MiniMax-H3-Max", WithoutReferences),
        ("minimax/MiniMax-H3-Max-Turbo", WithoutReferences),
        ("minimax/MiniMax-H3-MG", WithoutReferences),
        ("minimax/MiniMax-H3-NC", WithoutReferences),
        // xAI: "Image-to-video output always matches the input image's aspect ratio; `aspect_ratio`
        // is ignored." References (and, on 1.5, a frame beside them) are reference-to-video, which
        // takes one.
        ("xai/grok-imagine-video-1.5", WithoutReferences),
        ("xai/grok-imagine-video-1.5-lite", WithoutReferences),
        ("xai/grok-imagine-video", WithoutReferences),
        // Alibaba: `ratio` is no field of HappyHorse's or PixVerse's models of a frame, and Wan 2.7's
        // reference-to-video too says "If a first frame image is provided: the `ratio` parameter is
        // automatically ignored".
        ("alibaba/happyhorse-1.1", WithoutReferences),
        ("alibaba/pixverse-v6", WithoutReferences),
        ("alibaba/wan2.7-video", Always),
    ]
    .into_iter()
    .map(|(id, shape)| (id.to_string(), shape))
    .collect();
    let declared: BTreeMap<String, FramesSetShape> = registry()
        .all()
        .filter_map(|m| match m.params.get("aspect_ratio") {
            Some(ParamSpec::AspectRatio(a)) => a.frames_set_shape.map(|shape| (m.id.clone(), shape)),
            _ => None,
        })
        .collect();
    let missing: Vec<_> = expected.iter().filter(|(id, shape)| declared.get(*id) != Some(*shape)).collect();
    let unexpected: Vec<_> = declared.iter().filter(|(id, _)| !expected.contains_key(*id)).collect();
    assert!(
        missing.is_empty() && unexpected.is_empty(),
        "{} of {} rows lack (or differ from) their frames_set_shape: {missing:?}; declared but not expected: {unexpected:?}",
        missing.len(),
        expected.len()
    );
}

// ─── TokenHub: what a row takes, tokenhub.rs sends ───────────────────────────

/// What tokenhub.rs refuses where its row takes the request: a rule of
/// TokenHub's tables across two of the request's fields (or a field and the
/// images), which the catalog has no way to say. Its `preflight` refuses it,
/// which the quote and the generation run before anything is quoted or
/// reserved (they used to quote and reserve it, then refuse it at submit).
/// Each entry: the row, its images' roles (`+`-joined; `text` for none, `*`
/// for any) and the adapter's words.
/// @see <https://cloud.tencent.com/document/product/1823/135742> (Kling, 2026-11-09)
/// @see <https://cloud.tencent.com/document/product/1823/135737> (MiniMax, 2026-11-09)
/// @see <https://cloud.tencent.com/document/product/1823/135325> (PixVerse, 2026-11-09)
/// @see <https://cloud.tencent.com/document/product/1823/135756> (Vidu, 2026-11-09)
const TOKENHUB_CROSS_FIELD_RULES: &[(&str, &str, &str)] = &[
    // "V2.5 Turbo 使用首尾帧生成时仅支持 1080p" (the row's default is 720p).
    ("tokenhub/kling-video-v2.5-turbo", "first_frame+last_frame", "first and last frames need resolution 1080p"),
    // "V2.6 使用首尾帧生成时仅支持 720p、audio=native 时仅支持 1080p".
    ("tokenhub/kling-video-v2.6", "first_frame+last_frame", "first and last frames need resolution 720p"),
    ("tokenhub/kling-video-v2.6", "*", "native audio needs resolution 1080p, and no last frame"),
    // "O1 仅用首帧且无其他参考时仅支持 5 / 10"; "O1 使用首尾帧时不可再加参考图与元素".
    ("tokenhub/kling-video-o1", "first_frame", "a first frame alone makes 5 or 10 s on Kling O1"),
    ("tokenhub/kling-video-o1", "first_frame+last_frame+reference", "a first and a last frame go without reference images on Kling O1"),
    // "多镜头开关，仅 … 文生视频、图生视频支持；首尾帧、参考生不支持".
    ("tokenhub/pixverse-video-v6.0", "first_frame+last_frame", "generate_multi_clip_switch goes with text or one first frame"),
    ("tokenhub/pixverse-video-v6.0", "reference", "generate_multi_clip_switch goes with text or one first frame"),
    // "768P：6 或 10；1080P：仅 6".
    ("tokenhub/minimax-video-v2.3", "*", "makes 1080P only at 6 s"),
    ("tokenhub/minimax-video-v2.3-fast", "*", "makes 1080P only at 6 s"),
    // "v5.6：5/8/10（1080p 不支持 10）".
    ("tokenhub/pixverse-video-v5.6", "*", "10 s is not made at 1080p"),
    // "首尾帧生视频 | … q2 系列 … 1 ~ 8"; "audio … 仅 q3 系列支持".
    ("tokenhub/vidu-video-q2-pro", "first_frame+last_frame", "a first/last-frame clip is at most 8 s on Vidu Q2"),
    ("tokenhub/vidu-video-q2-pro", "first_frame+last_frame", "no sound on first/last-frame clips"),
    ("tokenhub/vidu-video-q2-turbo", "first_frame+last_frame", "a first/last-frame clip is at most 8 s on Vidu Q2"),
    ("tokenhub/vidu-video-q2-turbo", "first_frame+last_frame", "no sound on first/last-frame clips"),
    // "非主体调用时仅 q3 支持" (sound with reference images).
    ("tokenhub/vidu-video-q2-pro", "reference", "no sound with reference images"),
    ("tokenhub/vidu-video-q3-turbo", "reference", "no sound with reference images"),
    ("tokenhub/vidu-video-q4-preview", "reference", "no sound with reference images"),
    // "直接参考方式 ≤ 2000 字符" (the rows take 5000 without references).
    ("tokenhub/vidu-video-q2", "reference", "a prompt with reference images is at most 2000 characters"),
    ("tokenhub/vidu-video-q2-pro", "reference", "a prompt with reference images is at most 2000 characters"),
    ("tokenhub/vidu-video-q3-turbo", "reference", "a prompt with reference images is at most 2000 characters"),
    ("tokenhub/vidu-video-q4-preview", "reference", "a prompt with reference images is at most 2000 characters"),
];

/// One request of the TokenHub sweep: its name, its images' roles, its
/// prompt and the fields it sets.
type SweepCase<'a> = (String, Vec<&'a str>, String, Vec<(String, serde_json::Value)>);

/// The request fields a TokenHub sweep sets a param through (each has the
/// param's own name).
const SWEPT_REQUEST_FIELDS: [&str; 12] =
    ["aspect_ratio", "audio", "camera", "direction", "duration_seconds", "fps", "loop", "negative_prompt", "replace", "resolution", "seed", "time_range"];

/// The window a sweep gives a retake, which takes nothing without one, where the case names none.
fn give_a_retake_its_window(m: &litegen::capabilities::ModelSchema, body: &mut serde_json::Value) {
    if m.task == litegen::capabilities::ModelTask::Retake && body.get("time_range").is_none() {
        body["time_range"] = serde_json::json!({ "start_s": 1, "end_s": 4 });
    }
}

/// The values a sweep sends for a param: an int or float range's ends and
/// default (or its list), every enum value and aspect ratio, both bools, a
/// seed's ends, a free string's sample, the shortest window at a clip's start,
/// inside it and far into it, and the longest; `None` for a kind it doesn't send.
fn sweep_values(spec: &ParamSpec) -> Option<Vec<serde_json::Value>> {
    use serde_json::json;
    let mut values: Vec<serde_json::Value> = match spec {
        ParamSpec::Int(s) => s.min.into_iter().chain(s.default).chain(s.max).chain(s.values.iter().copied()).map(|v| json!(v)).collect(),
        ParamSpec::Float(s) => s.min.into_iter().chain(s.default).chain(s.max).chain(s.values.iter().copied()).map(|v| json!(v)).collect(),
        ParamSpec::String(s) if s.enum_values.is_empty() => vec![json!("litegen-sample")],
        ParamSpec::String(s) => s.enum_values.iter().map(|v| json!(v)).collect(),
        ParamSpec::AspectRatio(a) => a.allowed.iter().map(|v| json!(v)).collect(),
        ParamSpec::Bool(_) => vec![json!(true), json!(false)],
        ParamSpec::Seed(s) => vec![json!(s.min), json!(s.max)],
        ParamSpec::TimeRange(window) => {
            let least = window.min_window_s.unwrap_or(1.0);
            [(0.0, least), (1.3, 1.3 + least), (25.0, 25.0 + least), (0.0, 20.0)].map(|(start_s, end_s)| json!({ "start_s": start_s, "end_s": end_s })).to_vec()
        }
        _ => return None,
    };
    let mut seen = Vec::new();
    values.retain(|v| {
        let new = !seen.contains(v);
        if new {
            seen.push(v.clone());
        }
        new
    });
    Some(values)
}

/// catalog-rules (the 11-11 review: "TokenHub has no adapter-versus-catalog
/// guard like Runway's"): every request a TokenHub video row lets through
/// validation, tokenhub.rs sends to TokenHub, so a row can't promise what
/// the adapter refuses after the quote. For each row, each combination of
/// its roles (one image each; a role that takes more, also at its most) is
/// sent at the row's defaults, without a prompt, with the longest prompt,
/// with each value of each param and allowlisted extra, and with each pair
/// of param values, to a mock TokenHub that takes every submit. A request
/// `validate_video` refuses goes nowhere (/cost refuses it too); every other
/// one must reach TokenHub with every image on the wire and every string
/// value as sent, and two values of one param or extra must go out as two
/// different requests (an adapter that drops a field sends the same one).
/// The adapter's `preflight`, which the quote runs, refuses exactly what its
/// submit refuses, in the same words: TokenHub's own rules across two fields,
/// TOKENHUB_CROSS_FIELD_RULES. A new one fails until it is listed, and a
/// listed one that stops happening fails too.
#[tokio::test]
async fn every_request_a_tokenhub_video_row_takes_reaches_tokenhub() {
    use base64::Engine;
    use litegen::providers::video::tokenhub::TokenHubVideoProvider;
    use litegen::providers::{ProviderError, ProviderInstanceConfig, VideoProvider};
    use litegen::proxy::materializer::{MaterializedRef, MaterializedRefForm, MaterializedRequest};
    use serde_json::{json, Value};
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};
    use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};

    // One answer every submit shape reads as taken: `task_id` (Hy, MiniMax,
    // Vidu), `id` (WAND-Vega, YouTu), Kling's `{code: 0, data: {id}}`,
    // PixVerse's `{ErrCode: 0, Resp: {video_id}}`, MiniMax v2.3's `base_resp`.
    let server = MockServer::builder().disable_request_recording().start().await;
    let bodies: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
    let seen = bodies.clone();
    let answer = json!({
        "task_id": "t1", "id": "t1", "code": 0, "message": "SUCCEED", "data": { "id": "t1", "status": "submitted" },
        "ErrCode": 0, "Resp": { "video_id": "t1" }, "base_resp": { "status_code": 0 },
    });
    Mock::given(method("POST"))
        .respond_with(move |r: &wiremock::Request| {
            seen.lock().unwrap().push(r.body.clone());
            ResponseTemplate::new(200).set_body_json(answer.clone())
        })
        .mount(&server)
        .await;
    let mut provider = TokenHubVideoProvider::new();
    provider.configure(ProviderInstanceConfig {
        api_base: Some(server.uri()),
        api_keys: vec![litegen::types::ApiKeyEntry { key: "th-conformance".into(), weight: 1, label: None }],
        ..Default::default()
    });
    let payload = |i: usize| base64::engine::general_purpose::STANDARD.encode(format!("litegen-ref-{i:02}"));

    let reg = registry();
    let mut rows: Vec<&litegen::capabilities::ModelSchema> = reg.all().filter(|m| m.provider == "tokenhub" && m.media_type == MediaType::Video).collect();
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    let mut wrong: Vec<String> = Vec::new();
    // (row, mode, case, the adapter's words)
    let mut refused: Vec<(String, String, String, String)> = Vec::new();
    let mut sent = 0usize;
    for m in &rows {
        let mut roles: Vec<(&str, u32)> = m.ref_inputs.as_ref().map(|r| r.roles.iter().map(|(k, s)| (k.as_str(), s.max_count)).collect()).unwrap_or_default();
        roles.sort();
        let mut names: Vec<&String> = m.params.keys().collect();
        names.sort();
        let mut params: Vec<(String, Vec<Value>)> = Vec::new();
        for name in names {
            let spec = &m.params[name];
            match sweep_values(spec).filter(|_| SWEPT_REQUEST_FIELDS.contains(&name.as_str())) {
                Some(values) => params.push((name.clone(), values)),
                None => wrong.push(format!("{}: param {name} ({}) is not swept: say how a request sets it", m.id, spec.kind())),
            }
        }
        let extras: Vec<(String, Vec<Value>)> = m
            .extra_allowlist
            .iter()
            .map(|k| (format!("extra.{k}"), m.extra_params.get(k).and_then(sweep_values).unwrap_or_else(|| vec![json!("litegen-sample")])))
            .collect();
        let mut row_sent = 0usize;
        for mask in 0u32..(1 << roles.len()) {
            let combo: Vec<(&str, u32)> = roles.iter().enumerate().filter(|(i, _)| mask & (1u32 << *i) != 0).map(|(_, r)| *r).collect();
            let mode = if combo.is_empty() { "text".to_string() } else { combo.iter().map(|(r, _)| *r).collect::<Vec<_>>().join("+") };
            let one_each: Vec<&str> = combo.iter().map(|(r, _)| *r).collect();
            let mut cases: Vec<SweepCase<'_>> = Vec::new();
            let prompt = "a lighthouse at dusk".to_string();
            cases.push(("defaults".into(), one_each.clone(), prompt.clone(), vec![]));
            for (role, max) in combo.iter().filter(|(_, max)| *max > 1) {
                let mut images: Vec<&str> = one_each.iter().copied().filter(|r| r != role).collect();
                images.extend(std::iter::repeat_n(*role, *max as usize));
                cases.push((format!("{max} {role} images"), images, prompt.clone(), vec![]));
            }
            cases.push(("no prompt".into(), one_each.clone(), String::new(), vec![]));
            if let Some(n) = m.prompt.max_length {
                cases.push((format!("a {n}-character prompt"), one_each.clone(), "a".repeat(n), vec![]));
            }
            for (field, values) in params.iter().chain(&extras) {
                for v in values {
                    cases.push((format!("{field}={v}"), one_each.clone(), prompt.clone(), vec![(field.clone(), v.clone())]));
                }
            }
            for (i, (f1, values1)) in params.iter().enumerate() {
                for (f2, values2) in &params[i + 1..] {
                    for v1 in values1 {
                        for v2 in values2 {
                            let fields = vec![(f1.clone(), v1.clone()), (f2.clone(), v2.clone())];
                            cases.push((format!("{f1}={v1}, {f2}={v2}"), one_each.clone(), prompt.clone(), fields));
                        }
                    }
                }
            }
            // What one field's values sent, for the comparison below.
            let mut by_field: BTreeMap<String, Vec<(Value, String)>> = BTreeMap::new();
            for (case, images, prompt, fields) in cases {
                let mut body = json!({
                    "model": m.id, "prompt": prompt, "strict": true,
                    "reference_images": images.iter().enumerate().map(|(i, role)| json!({ "type": "base64", "value": payload(i), "role": role })).collect::<Vec<_>>(),
                });
                for (field, v) in &fields {
                    match field.strip_prefix("extra.") {
                        Some(key) => body["extra"][key] = v.clone(),
                        None => body[field.as_str()] = v.clone(),
                    }
                }
                let req: litegen::types::VideoGenerationRequest = serde_json::from_value(body).unwrap();
                // Refused at validation: never quoted, reserved or sent.
                let Ok(valid) = litegen::api::middleware::validator::validate_video(m, req) else { continue };
                let r = valid.request;
                // As the quote and the generation build them.
                let extras = litegen::api::middleware::validator::video_extras(m, &r, None);
                let materialized = MaterializedRequest {
                    refs: r
                        .base
                        .reference_images
                        .iter()
                        .map(|i| MaterializedRef {
                            role: i.role.clone().unwrap_or_default(),
                            form: MaterializedRefForm::Base64(i.value.clone()),
                            time_s: i.time_s,
                        })
                        .collect(),
                };
                // What the quote (and the generation, before it reserves) asks the adapter.
                let roles: Vec<&str> = r.base.reference_images.iter().filter_map(|i| i.role.as_deref()).collect();
                let quoted = match provider.preflight(m, &r.base, &extras, &roles) {
                    Ok(()) => None,
                    Err(ProviderError::InvalidRequest(words)) => Some(words),
                    Err(e) => {
                        wrong.push(format!("{} {mode}, {case}: the preflight answered {e:?}", m.id));
                        continue;
                    }
                };
                bodies.lock().unwrap().clear();
                let out = provider.generate(m, &r.base, &extras, &materialized).await;
                let wire = bodies.lock().unwrap().pop().map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
                if let (Some(words), Ok(_)) = (&quoted, &out) {
                    wrong.push(format!("{} {mode}, {case}: refused at the quote, sent at submit: {words}", m.id));
                }
                match out {
                    Err(ProviderError::InvalidRequest(words)) if quoted.as_ref() == Some(&words) => refused.push((m.id.clone(), mode.clone(), case, words)),
                    Err(ProviderError::InvalidRequest(words)) => {
                        wrong.push(format!("{} {mode}, {case}: refused at submit, not at the quote ({quoted:?}): {words}", m.id));
                    }
                    Err(e) => wrong.push(format!("{} {mode}, {case}: {e:?}", m.id)),
                    Ok(_) => {
                        sent += 1;
                        row_sent += 1;
                        for (i, role) in images.iter().enumerate() {
                            if !wire.contains(&payload(i)) {
                                wrong.push(format!("{} {mode}, {case}: image {i} ({role}) never reached TokenHub", m.id));
                            }
                        }
                        for (field, v) in &fields {
                            let shown = match field.strip_prefix("extra.") {
                                Some(key) => wire.contains(&format!("\"{key}\"")),
                                None => v.as_str().is_none_or(|s| wire.contains(s)),
                            };
                            if !shown {
                                wrong.push(format!("{} {mode}, {case}: {field} never reached TokenHub", m.id));
                            }
                        }
                        if let [(field, v)] = fields.as_slice() {
                            by_field.entry(field.clone()).or_default().push((v.clone(), wire));
                        }
                    }
                }
            }
            for (field, sends) in &by_field {
                for (i, (v1, w1)) in sends.iter().enumerate() {
                    if let Some((v2, _)) = sends[i + 1..].iter().find(|(_, w2)| w2 == w1) {
                        wrong.push(format!("{} {mode}: {field} {v1} and {v2} go out as the same request: the adapter drops {field}", m.id));
                    }
                }
            }
        }
        if row_sent == 0 {
            wrong.push(format!("{}: no request reached TokenHub", m.id));
        }
    }
    let mut listed = vec![false; TOKENHUB_CROSS_FIELD_RULES.len()];
    for (row, mode, case, words) in &refused {
        match TOKENHUB_CROSS_FIELD_RULES.iter().position(|(r, md, w)| r == row && (*md == "*" || md == mode) && words.contains(w)) {
            Some(i) => listed[i] = true,
            None => wrong.push(format!("{row} {mode}, {case}: the row takes it, tokenhub.rs refuses it: {words}")),
        }
    }
    for (rule, _) in TOKENHUB_CROSS_FIELD_RULES.iter().zip(&listed).filter(|(_, hit)| !**hit) {
        wrong.push(format!("{rule:?}: listed, but tokenhub.rs refuses no request its row takes with those words"));
    }
    assert!(rows.len() > 20 && sent > 1000, "{} rows, {sent} requests sent", rows.len());
    wrong.sort();
    assert!(wrong.is_empty(), "{} findings over {} rows ({sent} requests sent):\n{}", wrong.len(), rows.len(), wrong.join("\n"));
}

// ─── Direct video adapters: refused at the quote, or sent ───────────────────

/// What a direct video adapter refuses where its row takes the request: a
/// vendor rule across the request's fields, or of the endpoint its images
/// choose, which the catalog has no way to say. The adapter's `preflight`
/// refuses it, which the quote and the generation run before anything is
/// quoted or reserved. Each entry: the row, its images' roles (`+`-joined;
/// `text` for none, `*` for any) and the adapter's words. The vendors' own
/// words are at each adapter's `preflight`.
const DIRECT_VIDEO_RULES: &[(&str, &str, &str)] = &[
    // Ray 2, direct and on Bedrock: "Loop is not supported for keyframes".
    ("bedrock/luma.ray-v2:0", "*", "a loop can't end on a last frame"),
    // FLUX 3 at BFL: "each image becomes the frame at that second", in a 24 fps
    // clip whose first frame is second 0 and last frame its duration.
    ("bfl/flux-3-video", "*", "two images fall on"),
    // FLUX 3 on Replicate: "Requests with image or video inputs are limited to 2".
    ("replicate/flux-3-video", "*", "safety_tolerance is at most 2 with an image"),
    ("luma/dream-machine", "*", "a loop cannot have a last frame"),
    ("luma/ray-2", "*", "a loop cannot have a last frame"),
    ("luma/ray-flash-2", "*", "a loop cannot have a last frame"),
    // FLUX 3 on fal: keyframes go to their own endpoint, which has no first
    // or last frame, on a 24 fps clock; fal prices FLUX 3's first-last and
    // keyframe endpoints "at 720p, and … at 1080p" only.
    ("fal/flux-3-max-video", "*", "keyframes don't mix with a first or last frame"),
    ("fal/flux-3-video", "*", "keyframes don't mix with a first or last frame"),
    ("fal/flux-3-video-draft", "*", "keyframes don't mix with a first or last frame"),
    ("fal/flux-3-max-video", "keyframe", "two keyframes fall on frame"),
    ("fal/flux-3-video", "keyframe", "two keyframes fall on frame"),
    ("fal/flux-3-video-draft", "keyframe", "two keyframes fall on frame"),
    ("fal/flux-3-video", "*", "fal prices first-last and keyframe videos at 720p and 1080p only"),
    // LTX-2.5 Fast on fal: "At 720p and 1080p, 24 or 25 FPS supports up to 20 seconds, while 48 or 50 FPS
    // supports up to 10 seconds. At 1440p and 2160p, all frame rates support up to 10 seconds."
    ("fal/ltx-2.5-fast", "*", "makes clips over 10 s only at 720p or 1080p and 24 or 25 fps"),
    // LTX-2.3 Quality on fal: "at 24 fps roughly 20s at 480p-class, 11s at 720p-class and 5s at 1080p-class".
    ("fal/ltx-2.3-quality", "*", "makes clips over 5 s only at 480p or 720p"),
    ("fal/ltx-2.3-quality", "*", "makes clips over 11 s only at 480p"),
    // The models fal resells, where the endpoint the images choose takes less than the row (video/fal/models.rs `MODELS`
    // quotes fal's words): Kling's references and its 4.5's last frame need a prompt; Veo's references make "8s" alone
    // and take no seed or negative prompt; a last frame caps Omni 1.2 at 10 s; HappyWan's HDR "Requires 4k resolution".
    ("fal/kling-video-v4", "*", "reference images need a prompt"),
    ("fal/kling-video-v4-flash", "first_frame+reference", "reference images need a prompt"),
    ("fal/kling-video-v4.5-preview", "first_frame+last_frame", "a first and a last frame need a prompt"),
    ("fal/veo-3.1", "reference", "makes 8 s clips only with reference images"),
    ("fal/veo-3.1", "reference", "takes no seed with reference images"),
    ("fal/veo-3.1", "reference", "takes no negative_prompt with reference images"),
    ("fal/veo-3.1-fast", "reference", "makes 8 s clips only with reference images"),
    ("fal/veo-3.1-fast", "reference", "takes no seed with reference images"),
    ("fal/veo-3.1-fast", "reference", "takes no negative_prompt with reference images"),
    ("fal/gemini-omni-flash-1.2", "first_frame+last_frame", "makes clips of 3 to 10 s with a first and a last frame"),
    ("fal/happy-wan-prime", "*", "makes HDR at 4k only"),
    // Wan 2.7's references: 2 to 10 s, and no prompt expansion. PixVerse's transition takes a ratio, its
    // image-to-video none. Vidu Q4's switch is for references; Q3 makes no 360p with a last frame.
    ("fal/wan-2.7-video", "reference", "makes clips of 2 to 10 s with reference images"),
    ("fal/wan-2.7-video", "reference", "takes no enable_prompt_expansion with reference images"),
    ("fal/pixverse-v6", "first_frame", "takes no aspect_ratio with a first frame alone"),
    ("fal/pixverse-c1", "first_frame", "takes no aspect_ratio with a first frame alone"),
    ("fal/vidu-q4", "first_frame", "takes no audio with a first frame alone"),
    ("fal/vidu-q4", "reference", "reference images need a prompt"),
    ("fal/vidu-q3", "first_frame+last_frame", "makes 540p, 720p or 1080p only with a first and a last frame"),
    ("fal/vidu-q3-turbo", "first_frame+last_frame", "makes 540p, 720p or 1080p only with a first and a last frame"),
    // Grok Imagine's references: 480p and 720p on 1.5, 1 to 10 s on 1.0. Luma's loop is "Only valid for 5s,
    // standard-dynamic-range generations without an end frame."; H3 Max's has endpoints of its own, which take a first
    // frame at most and no audio switch, and list its lengths.
    ("fal/grok-imagine-video-1.5", "reference", "makes 480p or 720p only with reference images"),
    ("fal/grok-imagine-video", "reference", "makes clips of 1 to 10 s with reference images"),
    ("fal/luma-ray-3.2", "first_frame+last_frame", "a loop takes no image but a first frame"),
    ("fal/minimax-h3-max", "*", "a loop takes no image but a first frame"),
    ("fal/minimax-h3-max", "*", "takes no audio with a loop"),
    ("fal/minimax-h3-max", "*", "a loop lasts 2.125, 4.25, 6.375, 8.5, 10.625 or 12.75 s"),
    // Kling 2.5 Turbo and 2.6: first-last "Only supports 1080P"; 2.6's native
    // audio "only 1080P".
    ("kling/video-kling-v2-5-turbo", "first_frame+last_frame", "first and last frames need resolution 1080p"),
    ("kling/video-kling-v2-6", "first_frame+last_frame", "first and last frames need resolution 1080p"),
    ("kling/video-kling-v2-6", "*", "native audio needs resolution 1080p, and no last frame"),
    // Kling O1: from a first frame alone "only 5-second or 10-second videos can
    // be generated"; "When using both the first and last frames, no additional
    // reference images can be added."
    ("kling/video-kling-o1", "first_frame", "is not a length it makes from a first frame alone (5 or 10 s)"),
    ("kling/video-kling-o1", "first_frame+last_frame+reference", "no reference images go with a first and last frame"),
    // Hailuo 02 and 2.3: 6 or 10 s at 768P, 6 s at 1080P.
    ("minimax/MiniMax-Hailuo-02", "*", "makes 6 or 10 s, and only 6 s at 1080P"),
    ("minimax/MiniMax-Hailuo-2.3", "*", "makes 6 or 10 s, and only 6 s at 1080P"),
    ("minimax/MiniMax-Hailuo-2.3-Fast", "*", "makes 6 or 10 s, and only 6 s at 1080P"),
    // PixVerse: v3.5 and v4.5 make no 8 s clip at 1080p, v5.5 and v5.6 no 10 s
    // one; v5.5's references come without sound or the multi-clip switch.
    ("pixverse/v3.5", "*", "8 s is not a length it makes at 1080p"),
    ("pixverse/v4.5", "*", "8 s is not a length it makes at 1080p"),
    ("pixverse/v5.5", "*", "10 s is not a length it makes at 1080p"),
    ("pixverse/v5.5", "reference", "no sound with reference images"),
    ("pixverse/v5.5", "reference", "no multi-clip with reference images"),
    ("pixverse/v5.6", "*", "10 s is not a length it makes at 1080p"),
    // Runway's resold models: Kling 4.0's and 4.0 Flash's prompt "may be omitted only
    // for image-to-video without references"; Kling 4.5's "a last frame requires
    // `promptText`"; Grok Imagine's "requests with image references are capped at 720p";
    // HappyWan Prime's "Only 4K supports `hdr`" and "Keyframes cannot use `3840:2160`".
    ("runway/kling_4", "*", "reference images need a prompt"),
    ("runway/kling_4_flash", "*", "reference images need a prompt"),
    ("runway/kling_4_5", "first_frame+last_frame", "a last frame needs a prompt"),
    ("runway/grok_imagine_1_5", "reference", "makes at most 720p with reference images"),
    ("runway/happywan_prime", "*", "`dynamicRange: hdr` needs resolution 4k"),
    ("runway/happywan_prime", "*", "a frame takes no 16:9 at 4k"),
    // Operations on a clip. HappyWan Prime's HDR "Requires 4k resolution", on fal and at Alibaba; a reframe needs the
    // shape it is for; Wan's edit "truncates from the start", so it makes no more seconds than the clip has. That one
    // is refused once the clip is read, which a quote whose price doesn't follow the clip doesn't do.
    ("alibaba/happywan-prime-edit-video", "*", "dynamic_range hdr needs resolution 4K"),
    ("alibaba/happywan-prime-extend-video", "*", "dynamic_range hdr needs resolution 4K"),
    ("fal/happy-wan-prime-edit-video", "*", "makes HDR at 4k only"),
    ("fal/happy-wan-prime-extend-video", "*", "makes HDR at 4k only"),
    ("fal/luma-ray-3.2-reframe-video", "*", "needs an aspect_ratio"),
    ("fal/wan-2.7-edit-video", "*", "edits no more than the source has"),
    // vidu2.0 makes only the lengths Vidu prices on each endpoint, and Q4
    // Preview's text and first/last-frame clips are 4 to 15 s at 720p and up;
    // an audio switch is on some endpoints of a model only.
    ("vidu/viduq4-preview", "text", "viduq4-preview makes no"),
    ("vidu/viduq4-preview", "first_frame+last_frame", "viduq4-preview makes no"),
    ("vidu/vidu2.0", "*", "vidu2.0 makes no"),
    ("vidu/viduq1", "*", "has no audio switch on"),
    ("vidu/viduq1-classic", "first_frame+last_frame", "has no audio switch on start-end2video"),
    ("vidu/viduq2-pro", "*", "has no audio switch on"),
    ("vidu/viduq2-turbo", "first_frame+last_frame", "has no audio switch on start-end2video"),
    // xAI: reference-to-video goes "Up to **720p**", and "up to **10 seconds** on `grok-imagine-video`";
    // pinned images stay "at least 1/3 s apart"; a clip from one image alone keeps its shape (a
    // keyframe at 0 s is that image); a voice is a preset, "Up to **3** per request".
    ("xai/grok-imagine-video-1.5", "*", "makes at most 720p with reference images, voices, a last frame or keyframes"),
    ("xai/grok-imagine-video-1.5", "*", "keep them at least 1/3 s apart"),
    ("xai/grok-imagine-video-1.5", "keyframe", "the clip takes its first frame's shape: send no aspect_ratio"),
    ("xai/grok-imagine-video-1.5", "*", "reference_audios is a list of up to 3 of xAI's preset voices"),
    ("xai/grok-imagine-video", "reference", "makes at most 10 s with reference images"),
    // Alibaba. HappyWan Prime: "You can select `hdr` only when `resolution` is set to `4K`"; Wan 2.7's reference-to-video has a
    // `first_frame` type and no last one, and requires a `prompt`, as PixVerse V6's models of two frames
    // and of references do, the second of "no more than 2048 characters".
    ("alibaba/happywan-prime", "*", "dynamic_range hdr needs resolution 4K"),
    ("alibaba/wan2.7-video", "*", "reference images go with a first frame, not a last one"),
    ("alibaba/wan2.7-video", "*", "reference images need a prompt"),
    ("alibaba/pixverse-v6", "*", "a last frame or reference images need a prompt"),
    ("alibaba/pixverse-v6", "reference", "with reference images a prompt has at most 2048 characters"),
    // LTX's retake on fal: `start_time` "0–20".
    ("fal/ltx-2.3-retake-video", "text", "a retake starts at most 20 s into the clip"),
];

/// One request of the direct video sweep: its images' roles (the mode), its
/// name, its images as (role, time_s), its prompt and the fields it sets.
type DirectCase<'a> = (String, String, Vec<(&'a str, Option<f64>)>, String, Vec<(String, serde_json::Value)>);

/// The vendors whose video adapters [`a_direct_video_adapter_refuses_at_submit_only_what_its_preflight_refuses`]
/// leaves to another guard, and why.
const DIRECT_VIDEO_SWEEP_SKIPS: &[(&str, &str)] =
    &[("tokenhub", "every_request_a_tokenhub_video_row_takes_reaches_tokenhub sweeps it"), ("mock", "not a vendor: it makes its clip in-process")];

/// round 3 (catalog-rules): a direct video adapter refuses at submit only
/// what its `preflight` refuses, in the same words, so nothing the quote
/// takes is refused after the reservation for a reason the request alone
/// shows. Every row of every direct vendor is sent as the TokenHub
/// sweep sends its rows (each combination of roles, at the defaults, without
/// and with the longest prompt, with each value of each param and extra, and
/// each pair of param values; keyframes a 0.5 s apart, and two on one frame
/// of a 24 fps clock; an edit or an extension with a 5 s clip to work on) to a
/// mock vendor that answers every call. A request
/// `validate_video` refuses goes nowhere; every other one is refused by the
/// preflight and by the submit alike, before any call, or reaches the
/// vendor. The rules seen are DIRECT_VIDEO_RULES: a new one fails until it
/// is listed, and a listed one that stops happening fails too.
#[tokio::test]
async fn a_direct_video_adapter_refuses_at_submit_only_what_its_preflight_refuses() {
    use base64::Engine;
    use litegen::capabilities::{KeyframeTiming, RefProviderFormat};
    use litegen::providers::video::{
        bedrock::BedrockVideoProvider, bfl::BflVideoProvider, bytedance::ByteDanceVideoProvider, fal::FalVideoProvider, hunyuan::HunyuanVideoProvider,
        ideogram::IdeogramVideoProvider, kling::KlingVideoProvider, leonardo::LeonardoVideoProvider, luma::LumaProvider, minimax::MiniMaxVideoProvider,
        pixverse::PixverseProvider, replicate::ReplicateVideoProvider, runway::RunwayProvider, vidu::ViduProvider,
    };
    use litegen::providers::{ProviderError, ProviderInstanceConfig, VideoProvider, VideoSource};
    use litegen::proxy::materializer::{MaterializedRef, MaterializedRefForm, MaterializedRequest};
    use serde_json::{json, Value};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use wiremock::{matchers::any, Mock, MockServer, ResponseTemplate};

    /// Each image's time: keyframes `step` apart from 0 s, where the row
    /// takes times (an `even` row's are spaced by the validator).
    fn with_times(images: Vec<&str>, timed: bool, step: f64) -> Vec<(&str, Option<f64>)> {
        let mut k = 0;
        images
            .into_iter()
            .map(|role| match role {
                "keyframe" if timed => {
                    k += 1;
                    (role, Some(step * (k - 1) as f64))
                }
                _ => (role, None),
            })
            .collect()
    }

    // Every call is answered; what an adapter makes of the answer doesn't
    // matter here, only whether it called.
    let server = MockServer::builder().disable_request_recording().start().await;
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let answer = json!({
        "id": "t1", "task_id": "t1", "request_id": "t1", "generation_id": "t1", "invocationArn": "arn:aws:bedrock:t1",
        "code": 0, "data": { "task_id": "t1", "id": "t1" }, "ErrCode": 0, "Resp": { "video_id": 1 },
        "base_resp": { "status_code": 0 }, "Response": { "JobId": "t1" },
    });
    Mock::given(any())
        .respond_with(move |_: &wiremock::Request| {
            counted.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_json(answer.clone())
        })
        .mount(&server)
        .await;
    let adapter = |vendor: &str| -> Option<Box<dyn VideoProvider>> {
        let mut a: Box<dyn VideoProvider> = match vendor {
            "bedrock" => Box::new(BedrockVideoProvider::new()),
            "bfl" => Box::new(BflVideoProvider::new()),
            "bytedance" => Box::new(ByteDanceVideoProvider::new()),
            "fal" => Box::new(FalVideoProvider::new()),
            "hunyuan" => Box::new(HunyuanVideoProvider::new()),
            "ideogram" => Box::new(IdeogramVideoProvider::new()),
            "kling" => Box::new(KlingVideoProvider::new()),
            "leonardo" => Box::new(LeonardoVideoProvider::new()),
            "luma" => Box::new(LumaProvider::new()),
            "minimax" => Box::new(MiniMaxVideoProvider::new()),
            "pixverse" => Box::new(PixverseProvider::new()),
            "replicate" => Box::new(ReplicateVideoProvider::new()),
            "runway" => Box::new(RunwayProvider::new()),
            "vidu" => Box::new(ViduProvider::new()),
            "xai" => Box::new(litegen::providers::video::xai::XaiVideoProvider::new()),
            "alibaba" => Box::new(litegen::providers::video::alibaba::AlibabaVideoProvider::new()),
            _ => return None,
        };
        let mut cfg = ProviderInstanceConfig {
            api_key: "conformance-key".into(),
            api_keys: vec![litegen::types::ApiKeyEntry { key: "conformance-key".into(), weight: 1, label: None }],
            api_base: Some(server.uri()),
            ..Default::default()
        };
        cfg.credentials.api_key = Some("conformance-key".into());
        cfg.credentials.key_id = Some("AKIDconformance".into());
        cfg.credentials.key_secret = Some("conformance-secret".into());
        cfg.credentials.region = Some("us-east-1".into());
        if vendor == "bedrock" {
            cfg.options = Some(json!({ "s3_api_base": server.uri(), "s3_output_uri": "s3://conformance/out/" }));
        }
        a.configure(cfg);
        Some(a)
    };
    // A real PNG: an adapter that reads the bytes' type (Bedrock's keyframes,
    // Leonardo's uploads) refuses anything else, rightly, at submit.
    let mut png = Vec::new();
    image::RgbaImage::new(8, 8).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let png_b64 = base64::engine::general_purpose::STANDARD.encode(&png);

    let reg = registry();
    let mut rows: Vec<&litegen::capabilities::ModelSchema> =
        reg.all().filter(|m| m.media_type == MediaType::Video).filter(|m| !DIRECT_VIDEO_SWEEP_SKIPS.iter().any(|(vendor, _)| *vendor == m.provider)).collect();
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    let mut wrong: Vec<String> = Vec::new();
    // (row, mode, case, the adapter's words)
    let mut refused: Vec<(String, String, String, String)> = Vec::new();
    let mut sent = 0usize;
    for m in &rows {
        let Some(provider) = adapter(&m.provider) else {
            wrong.push(format!("{}: say how this test builds the {} adapter, or why it is skipped", m.id, m.provider));
            continue;
        };
        let ri = m.ref_inputs.as_ref();
        let mut roles: Vec<(&str, u32)> = ri.map(|r| r.roles.iter().map(|(k, s)| (k.as_str(), s.max_count)).collect()).unwrap_or_default();
        roles.sort();
        let keyframe_spec = ri.and_then(|r| r.roles.get("keyframe"));
        let timed = keyframe_spec.is_some_and(|s| s.timing != Some(KeyframeTiming::Even));
        let step = keyframe_spec.and_then(|s| s.time_step_s).unwrap_or(0.5);
        // What an edit or an extension works on, sent with every request.
        let clip = m.params.contains_key("source_video").then(|| VideoSource {
            bytes: b"MP4".to_vec().into(),
            content_type: "video/mp4".into(),
            duration_s: 5.0,
            fps: Some(24.0),
            width: Some(1280),
            height: Some(720),
        });
        let mut names: Vec<&String> = m.params.keys().filter(|name| *name != "source_video").collect();
        names.sort();
        let mut params: Vec<(String, Vec<Value>)> = Vec::new();
        for name in names {
            let spec = &m.params[name];
            match sweep_values(spec).filter(|_| SWEPT_REQUEST_FIELDS.contains(&name.as_str())) {
                Some(values) => params.push((name.clone(), values)),
                None => wrong.push(format!("{}: param {name} ({}) is not swept: say how a request sets it", m.id, spec.kind())),
            }
        }
        let extras: Vec<(String, Vec<Value>)> = m
            .extra_allowlist
            .iter()
            .map(|k| (format!("extra.{k}"), m.extra_params.get(k).and_then(sweep_values).unwrap_or_else(|| vec![json!("litegen-sample")])))
            .collect();
        let prompt = "a lighthouse at dusk".to_string();
        let mut cases: Vec<DirectCase<'_>> = Vec::new();
        for mask in 0u32..(1 << roles.len()) {
            let combo: Vec<(&str, u32)> = roles.iter().enumerate().filter(|(i, _)| mask & (1u32 << *i) != 0).map(|(_, r)| *r).collect();
            let mode = if combo.is_empty() { "text".to_string() } else { combo.iter().map(|(r, _)| *r).collect::<Vec<_>>().join("+") };
            let one_each: Vec<&str> = combo.iter().map(|(r, _)| *r).collect();
            cases.push((mode.clone(), "defaults".into(), with_times(one_each.clone(), timed, step), prompt.clone(), vec![]));
            for (role, max) in combo.iter().filter(|(_, max)| *max > 1) {
                let mut images: Vec<&str> = one_each.iter().copied().filter(|r| r != role).collect();
                images.extend(std::iter::repeat_n(*role, *max as usize));
                cases.push((mode.clone(), format!("{max} {role} images"), with_times(images, timed, step), prompt.clone(), vec![]));
            }
            cases.push((mode.clone(), "no prompt".into(), with_times(one_each.clone(), timed, step), String::new(), vec![]));
            if let Some(n) = m.prompt.max_length {
                cases.push((mode.clone(), format!("a {n}-character prompt"), with_times(one_each.clone(), timed, step), "a".repeat(n), vec![]));
            }
            for (field, values) in params.iter().chain(&extras) {
                for v in values {
                    cases.push((
                        mode.clone(),
                        format!("{field}={v}"),
                        with_times(one_each.clone(), timed, step),
                        prompt.clone(),
                        vec![(field.clone(), v.clone())],
                    ));
                }
            }
            for (i, (f1, values1)) in params.iter().enumerate() {
                for (f2, values2) in &params[i + 1..] {
                    for v1 in values1 {
                        for v2 in values2 {
                            let fields = vec![(f1.clone(), v1.clone()), (f2.clone(), v2.clone())];
                            cases.push((mode.clone(), format!("{f1}={v1}, {f2}={v2}"), with_times(one_each.clone(), timed, step), prompt.clone(), fields));
                        }
                    }
                }
            }
        }
        if timed && keyframe_spec.is_some_and(|s| s.time_step_s.is_none() && s.max_count > 1) {
            cases.push((
                "keyframe".into(),
                "two keyframes 0.01 s apart".into(),
                vec![("keyframe", Some(0.0)), ("keyframe", Some(0.01))],
                prompt.clone(),
                vec![],
            ));
        }
        let format = ri.map(|r| &r.provider_format);
        let mut row_sent = 0usize;
        for (mode, case, images, prompt, fields) in cases {
            let mut body = json!({
                "model": m.id, "prompt": prompt, "strict": true,
                "reference_images": images
                    .iter()
                    .map(|(role, at)| {
                        let mut r = json!({ "type": "base64", "value": png_b64, "role": role });
                        if let Some(at) = at {
                            r["time_s"] = json!(at);
                        }
                        r
                    })
                    .collect::<Vec<_>>(),
            });
            if clip.is_some() {
                body["source_video"] = json!({ "type": "url", "value": "https://cdn.example/clip.mp4", "format": "mp4" });
            }
            for (field, v) in &fields {
                match field.strip_prefix("extra.") {
                    Some(key) => body["extra"][key] = v.clone(),
                    None => body[field.as_str()] = v.clone(),
                }
            }
            give_a_retake_its_window(m, &mut body);
            let req: litegen::types::VideoGenerationRequest = serde_json::from_value(body).unwrap();
            // Refused at validation: never quoted, reserved or sent.
            let Ok(valid) = litegen::api::middleware::validator::validate_video(m, req) else { continue };
            let r = valid.request;
            // As the quote and the generation build them.
            let extras = litegen::api::middleware::validator::video_extras(m, &r, clip.clone());
            // Each image in the form the materializer hands this row's adapter.
            let materialized = MaterializedRequest {
                refs: r
                    .base
                    .reference_images
                    .iter()
                    .enumerate()
                    .map(|(i, img)| {
                        let role = img.role.clone().unwrap_or_default();
                        let form = match format {
                            Some(RefProviderFormat::Url) => MaterializedRefForm::Url(format!("{}/refs/{i}.png", server.uri())),
                            Some(RefProviderFormat::Multipart(f)) => MaterializedRefForm::MultipartField {
                                field_name: f.field_map.get(&role).cloned().unwrap_or_else(|| role.clone()),
                                bytes: png.clone().into(),
                                content_type: "image/png".into(),
                            },
                            _ => MaterializedRefForm::Base64(img.value.clone()),
                        };
                        MaterializedRef { role, form, time_s: img.time_s }
                    })
                    .collect(),
            };
            // What the quote (and the generation, before it reserves) asks the adapter.
            let roles: Vec<&str> = r.base.reference_images.iter().filter_map(|i| i.role.as_deref()).collect();
            let quoted = match provider.preflight(m, &r.base, &extras, &roles) {
                Ok(()) => None,
                Err(ProviderError::InvalidRequest(words)) => Some(words),
                Err(e) => {
                    wrong.push(format!("{} {mode}, {case}: the preflight answered {e:?}", m.id));
                    continue;
                }
            };
            calls.store(0, Ordering::SeqCst);
            let out = provider.generate(m, &r.base, &extras, &materialized).await;
            let called = calls.load(Ordering::SeqCst) > 0;
            match (out, called) {
                (Err(ProviderError::InvalidRequest(words)), false) => match &quoted {
                    Some(q) if *q == words => refused.push((m.id.clone(), mode.clone(), case, words)),
                    _ => wrong.push(format!("{} {mode}, {case}: refused at submit, not at the quote ({quoted:?}): {words}", m.id)),
                },
                (Err(e), false) => wrong.push(format!("{} {mode}, {case}: never called the vendor: {e:?}", m.id)),
                (Err(ProviderError::InvalidRequest(words)), true) => {
                    wrong.push(format!("{} {mode}, {case}: refused after calling the vendor: {words}", m.id));
                }
                (_, true) | (Ok(_), false) => match &quoted {
                    Some(words) => wrong.push(format!("{} {mode}, {case}: refused at the quote, sent at submit: {words}", m.id)),
                    None => {
                        sent += 1;
                        row_sent += 1;
                    }
                },
            }
        }
        if row_sent == 0 {
            wrong.push(format!("{}: no request reached {}", m.id, m.provider));
        }
    }
    let mut listed = vec![false; DIRECT_VIDEO_RULES.len()];
    for (row, mode, case, words) in &refused {
        match DIRECT_VIDEO_RULES.iter().position(|(r, md, w)| r == row && (*md == "*" || md == mode) && words.contains(w)) {
            Some(i) => listed[i] = true,
            None => wrong.push(format!("{row} {mode}, {case}: the row takes it, the adapter refuses it: {words}")),
        }
    }
    for (rule, _) in DIRECT_VIDEO_RULES.iter().zip(&listed).filter(|(_, hit)| !**hit) {
        wrong.push(format!("{rule:?}: listed, but its adapter refuses no request its row takes with those words"));
    }
    let vendors: std::collections::BTreeSet<&str> = rows.iter().map(|m| m.provider.as_str()).collect();
    assert!(vendors.len() >= 12 && sent > 2000, "{} rows of {vendors:?}, {sent} requests sent", rows.len());
    wrong.sort();
    assert!(wrong.is_empty(), "{} findings over {} rows ({sent} requests sent):\n{}", wrong.len(), rows.len(), wrong.join("\n"));
}

// ─── Image adapters: refused at the quote, or sent ──────────────────────────

/// What an image adapter refuses where its row takes the request: a vendor
/// rule across the request's fields, or of the images it carries, which the
/// catalog has no way to say. The adapter's `preflight` refuses it, which the
/// quote and the generation run before anything is quoted or reserved. Each
/// entry: the row, its images' roles (`+`-joined; `text` for none, `*` for
/// any) and the adapter's words. The vendors' own words are at each
/// adapter's `preflight`.
const IMAGE_RULES: &[(&str, &str, &str)] = &[
    // fal's resold models. Google: "Cannot be combined with `mask_url`, because masked edits always
    // keep the dimensions of the base image", and "`transparent` requires `output_format='png'`".
    ("fal/nano-banana-3", "*", "with a mask the output keeps the image's own size"),
    ("fal/nano-banana-3", "*", "a transparent background needs output_format png"),
    // Seedream's tier is a value of the one `image_size` ("auto_2K").
    ("fal/seedream-5.5", "*", "send a size or a resolution, not both"),
    ("fal/seedream-5-pro", "*", "send a size or a resolution, not both"),
    ("fal/seedream-5-flash", "*", "send a size or a resolution, not both"),
    ("fal/seedream-4.5", "*", "send a size or a resolution, not both"),
    // Ideogram's edit: `image_url` is required, "Only unmasked regular edits accept named presets
    // or custom sizes", `background` is "Regular edits only", and each endpoint has a field of its own.
    ("fal/ideogram-4.6", "reference", "send the image to edit with role init"),
    ("fal/ideogram-4.6", "*", "with a mask the output keeps the image's own size"),
    ("fal/ideogram-4.6", "*", "an edit takes no enable_prompt_expansion"),
    ("fal/ideogram-4.6", "text", "edit_precision is for an edit"),
    // "very_low renders at most 2K, so it rejects an explicit image_size larger than 2048x2048 in area."
    ("fal/ideogram-4.6", "*", "quality very_low makes at most 2048x2048 pixels"),
    ("fal/ideogram-4.5", "reference", "send the image to edit with role init"),
    ("fal/ideogram-4.5", "*", "with a mask the output keeps the image's own size"),
    ("fal/ideogram-4.5", "*", "an edit takes no enable_prompt_expansion"),
    ("fal/ideogram-4.5", "text", "edit_precision is for an edit"),
    // From text its quality is "low, medium, high".
    ("fal/ideogram-4.5", "text", "quality very_low is for an edit"),
    // Muse's `image_size` "Takes precedence over `aspect_ratio`."
    ("fal/muse-image-2", "*", "send a size or an aspect_ratio, not both"),
    // Fields only one of a model's two endpoints has.
    ("fal/wan-2.7-image", "text", "enable_prompt_expansion is for an edit"),
    ("fal/wan-2.7-image-pro", "text", "enable_prompt_expansion is for an edit"),
    ("fal/kling-image-v3", "init", "an edit takes no negative_prompt"),
    ("fal/minimax-h3-image", "init", "an edit takes no enable_prompt_expansion"),
    ("fal/minimax-h3-image-highspeed", "init", "an edit takes no enable_prompt_expansion"),
    ("fal/krea-3", "text", "reasoning_level ultra is for an edit"),
    ("fal/luma-uni-1", "*", "an edit takes no aspect_ratio"),
    ("fal/luma-uni-1-max", "*", "an edit takes no aspect_ratio"),
    ("fal/z-image-turbo", "text", "strength is for an edit"),
    ("fal/krea-2-turbo", "text", "style_scale is for an edit"),
    ("fal/kling-image-v4-long", "*", "length is an ecommerce page's"),
    // Its object removal: "required": ["image_url", "mask_url"].
    ("fal/ideogram-object-removal", "init", "send a mask, or a region to edit"),
    // FLUX 3 Image: "at most 16822272 pixels, and at most 4194304 with
    // reference images" (the row's one size list serves both).
    ("bfl/flux-3-image", "*", "makes at most 4194304 pixels with reference images"),
    // FLUX.1 Fill, direct and on Replicate: "Optional if you provide an alpha mask
    // in the original image", which litegen doesn't read, so a mask or a region it is.
    ("bfl/flux-pro-1.0-fill", "*", "send a mask, or a region to edit"),
    ("replicate/flux-fill-pro", "*", "send a mask, or a region to edit"),
    // Kontext on Replicate: "2 is currently the maximum allowed when input images are used."
    ("replicate/flux-kontext-max", "init", "safety_tolerance is at most 2 with an image"),
    ("replicate/flux-kontext-pro", "init", "safety_tolerance is at most 2 with an image"),
    // FLUX.1 Fill and erase on fal need `mask_url`: a mask, or a region
    // litegen draws as one.
    ("fal/flux-pro-erase", "*", "send a mask, or a region to edit"),
    ("fal/flux-pro-fill", "*", "send a mask, or a region to edit"),
    // Bria on fal: GenFill and Eraser need `mask_url` too; a FIBO 2 style is "not with 'image_url'"; a FIBO
    // edit's mask is for "Single-image requests only", and "A single image always keeps its own ratio".
    ("fal/bria-genfill-v2", "*", "send a mask, or a region to edit"),
    ("fal/bria-eraser", "*", "send a mask, or a region to edit"),
    ("fal/bria-fibo-2", "*", "a style can't go with a reference image"),
    ("fal/bria-fibo-2-edit", "*", "a mask edits a single image"),
    ("fal/bria-fibo-2-edit", "*", "keeps a single image's framing: an aspect_ratio needs at least 2 images"),
    ("fal/bria-fibo-edit-1.5", "*", "a mask edits a single image"),
    ("fal/bria-fibo-edit-1.5", "*", "keeps a single image's framing: an aspect_ratio needs at least 2 images"),
    // Ideogram 4.5: `very_low` needs source images; with a mask (or a region
    // drawn as one) the output is the source's size, beside at most three
    // other images.
    ("ideogram/ideogram-4-5", "*", "quality very_low needs a source image"),
    ("ideogram/ideogram-4-5", "*", "with a mask the output is the source image's size; send no size"),
    ("ideogram/ideogram-4-5", "*", "takes at most 3 other images beside a mask"),
    // Ideogram 4.6: the same with a mask; its tier and an exact size are one
    // field, `size`; `very_low` stops at 2K. Its Seedream 5.5: `resolution`
    // "Cannot be combined with `aspect_ratio` or `resolution_tier`."
    ("ideogram/ideogram-4-6", "*", "with a mask the output is the source image's size; send no size or resolution"),
    ("ideogram/ideogram-4-6", "*", "takes at most 3 other images beside a mask"),
    ("ideogram/ideogram-4-6", "*", "send an exact size or a resolution, not both"),
    ("ideogram/ideogram-4-6", "*", "quality very_low makes at most 2048x2048 pixels"),
    ("ideogram/ideogram-4-6-remix", "*", "send an exact size or a resolution, not both"),
    ("ideogram/seedream-5-5", "*", "send an exact size, or resolution and/or aspect_ratio"),
    // Kling's image API, direct and on TokenHub: no negative prompt with an image.
    ("kling/kling-v2-1", "*", "a negative_prompt cannot go with a reference image"),
    ("kling/kling-v3", "*", "a negative_prompt cannot go with a reference image"),
    ("tokenhub/kling-image-v3", "*", "a negative_prompt cannot go with a reference image"),
    // MiniMax-H3-Image: "Setting `aspect_ratio` or `area` while `size` is
    // `WIDTHxHEIGHT` returns 400"; prompt enhancement goes off only for
    // text-to-image, and only with a shape.
    ("minimax/MiniMax-H3-Image", "*", "send an exact size, or resolution and/or aspect_ratio"),
    ("minimax/MiniMax-H3-Image", "text", "disable_prompt_enhanced needs a size or an aspect_ratio"),
    ("minimax/MiniMax-H3-Image", "init", "disable_prompt_enhanced is for text-to-image only"),
    ("minimax/MiniMax-H3-Image-Highspeed", "*", "send an exact size, or resolution and/or aspect_ratio"),
    ("minimax/MiniMax-H3-Image-Highspeed", "text", "disable_prompt_enhanced needs a size or an aspect_ratio"),
    ("minimax/MiniMax-H3-Image-Highspeed", "init", "disable_prompt_enhanced is for text-to-image only"),
    // PixelLab: Inpaint redraws inside a mask; Pixen's transparent images
    // take "Up to 65,536 px of area".
    ("pixellab/inpaint", "init", "send a mask, or a region to edit"),
    ("pixellab/pixen", "text", "a transparent image has at most 65536 pixels"),
    // Recraft: three tools work inside a mask; V3's image to image has no
    // `size`; V4 Styles take style images "**or** `style_id`", never neither,
    // and no zero data retention with the images.
    ("recraft/inpaint", "init", "send a mask, or a region to edit"),
    ("recraft/generate-background", "init", "send a mask, or a region to edit"),
    ("recraft/erase-region", "init", "send a mask, or a region to edit"),
    ("recraft/recraftv3", "init", "keeps its image's shape: send no size or aspect_ratio"),
    ("recraft/recraftv3_vector", "init", "keeps its image's shape: send no size or aspect_ratio"),
    ("recraft/recraftv4_styles", "text", "needs a style"),
    ("recraft/recraftv4_styles", "style", "takes style images or a style_id, not both"),
    ("recraft/recraftv4_styles", "style", "zero data retention (zdr) can't go with style images"),
    ("recraft/recraftv4_styles_vector", "text", "needs a style"),
    ("recraft/recraftv4_styles_vector", "style", "takes style images or a style_id, not both"),
    ("recraft/recraftv4_styles_vector", "style", "zero data retention (zdr) can't go with style images"),
    ("recraft/recraftv4_styles_pro", "text", "needs a style"),
    ("recraft/recraftv4_styles_pro", "style", "takes style images or a style_id, not both"),
    ("recraft/recraftv4_styles_pro", "style", "zero data retention (zdr) can't go with style images"),
    ("recraft/recraftv4_styles_pro_vector", "text", "needs a style"),
    ("recraft/recraftv4_styles_pro_vector", "style", "takes style images or a style_id, not both"),
    ("recraft/recraftv4_styles_pro_vector", "style", "zero data retention (zdr) can't go with style images"),
    // Runway's resold models: an editing switch or `very_low` needs a
    // reference image; Bria FIBO Edit keeps one image's framing.
    ("runway/bria_fibo_edit_1_5", "*", "keeps a single image's framing: an aspect_ratio needs at least 2 images"),
    ("runway/grok_imagine_image_2", "*", "`edit` needs a reference image"),
    ("runway/ideogram_4_5", "*", "`preciseEdit` needs a reference image"),
    ("runway/ideogram_4_5", "*", "quality very_low needs a reference image and no preciseEdit"),
    // With a mask, Ideogram 4.5 edits the first of at most four images and Nano Banana 3
    // its one image, each at that image's own size.
    ("runway/ideogram_4_5", "*", "this edit keeps its image's size: send no aspect_ratio or resolution"),
    ("runway/ideogram_4_5", "*", "takes at most 4 images beside a mask"),
    ("runway/nano_banana_3", "*", "this edit keeps its image's size: send no aspect_ratio or resolution"),
    ("runway/nano_banana_3", "*", "takes at most 1 image beside a mask"),
    // TokenHub: Hy-Image takes a size, or a tier and/or a ratio; Seedream a
    // tier or a size ("不可混用").
    ("tokenhub/hy-image-v3.5-preview", "*", "send an exact size, or resolution and/or aspect_ratio"),
    ("tokenhub/seedream-image-v5.0-flash", "*", "Seedream takes a resolution tier or an exact size, not both"),
    ("tokenhub/seedream-image-v5.0-pro", "*", "Seedream takes a resolution tier or an exact size, not both"),
    ("tokenhub/seedream-image-v5.5", "*", "Seedream takes a resolution tier or an exact size, not both"),
    // Hy-Image-3.5's modes each belong to one `task_type` ("两者必须匹配，否则返回参数错误").
    ("tokenhub/hy-image-v3.5", "*", "send an exact size, or resolution and/or aspect_ratio"),
    ("tokenhub/hy-image-v3.5", "text", "works on an image you send"),
    ("tokenhub/hy-image-v3.5", "init", "makes an image from text alone"),
    // Kling's long images: "settings.length … 仅 `skill=ecommerce` 生效", and product photos
    // (init) are what makes one.
    ("tokenhub/kling-image-v4-long", "*", "extra.length is an ecommerce page's"),
    // MiniMax H3-Image: "size … 此时不能再传 aspect_ratio 或 area".
    ("tokenhub/minimax-image-h3", "*", "send an exact size, or resolution and/or aspect_ratio"),
    ("tokenhub/minimax-image-h3-highspeed", "*", "send an exact size, or resolution and/or aspect_ratio"),
    // HiDream-O1's ratios are its sizes.
    ("tokenhub/hidream-image-o1-1.5", "*", "send a size or an aspect_ratio, not both"),
    ("tokenhub/hidream-image-o1-1.5-edit", "*", "send a size or an aspect_ratio, not both"),
    // xAI: "For single image editing, do not set this. It will always auto-detect from the input image."
    ("xai/grok-imagine-image-2.0", "init", "keeps a single image's framing: an aspect_ratio needs at least 2 images"),
    ("xai/grok-imagine-image", "init", "keeps a single image's framing: an aspect_ratio needs at least 2 images"),
    // Alibaba: Wan's `size` is a tier or exact pixels ("Two methods are supported and cannot be mixed"),
    // and litegen's tiers and ratios are sizes on the others. "wan2.7-image-pro supports 4K resolution only
    // in text-to-image scenarios", and Qwen-Image's `agent` rewriting is for text-to-image too.
    ("alibaba/qwen-image-3.0-pro", "*", "send an exact size, or resolution and/or aspect_ratio"),
    ("alibaba/qwen-image-3.0", "*", "send an exact size, or resolution and/or aspect_ratio"),
    ("alibaba/qwen-image-2.1-pro", "*", "send an exact size, or resolution and/or aspect_ratio"),
    ("alibaba/qwen-image-2.1-turbo", "*", "send an exact size, or resolution and/or aspect_ratio"),
    ("alibaba/qwen-image-2.0-pro", "*", "send an exact size, or resolution and/or aspect_ratio"),
    ("alibaba/qwen-image-2.0", "*", "send an exact size, or resolution and/or aspect_ratio"),
    ("alibaba/wan2.7-image-pro", "*", "send an exact size, or resolution and/or aspect_ratio"),
    ("alibaba/wan2.7-image", "*", "send an exact size, or resolution and/or aspect_ratio"),
    ("alibaba/z-image-turbo", "*", "send an exact size, or resolution and/or aspect_ratio"),
    ("alibaba/wan2.7-image-pro", "init", "with images it makes at most 2048x2048 pixels: send resolution 1K or 2K"),
    ("alibaba/qwen-image-3.0-pro", "init", "prompt_extend_mode agent is for text-to-image only"),
    ("alibaba/qwen-image-3.0", "init", "prompt_extend_mode agent is for text-to-image only"),
    ("alibaba/qwen-image-2.1-pro", "init", "prompt_extend_mode agent is for text-to-image only"),
    ("alibaba/qwen-image-2.1-turbo", "init", "prompt_extend_mode agent is for text-to-image only"),
];

/// The vendors whose image adapters [`an_image_adapter_refuses_at_submit_only_what_its_preflight_refuses`]
/// leaves out, and why.
const IMAGE_SWEEP_SKIPS: &[(&str, &str)] =
    &[("mock", "not a vendor: it makes its image in-process, and some of its rows wait or fail on purpose (mock/slow-image waits a day)")];

/// The image params the image sweep doesn't send, and why.
const IMAGE_SWEEP_UNSENT: &[(&str, &str)] = &[("layout", "boxes checked against the canvas they go on")];

/// The values the image sweep sends for a param: [`sweep_values`]', and a
/// size list's sizes or a freeform size's corners, middle and half its most,
/// each view alone and the default set, one `expand`, one palette, one
/// region inside the init image.
fn image_sweep_values(spec: &ParamSpec) -> Option<Vec<serde_json::Value>> {
    use litegen::capabilities::schema::SizeSpec;
    use serde_json::json;
    Some(match spec {
        ParamSpec::Size(SizeSpec::Enum(e)) => e.values.iter().map(|(w, h)| json!(format!("{w}x{h}"))).collect(),
        ParamSpec::Size(SizeSpec::Freeform(f)) => {
            let half = |n: u32| (n / 2).max(1).div_ceil(f.multiple_of.unwrap_or(1).max(1)) * f.multiple_of.unwrap_or(1).max(1);
            [(f.min_width, f.min_height), (1024, 1024), (1536, 1024), (half(f.max_width), half(f.max_height)), (f.max_width, f.max_height)]
                .iter()
                .map(|(w, h)| json!(format!("{w}x{h}")))
                .collect()
        }
        ParamSpec::Region(_) => vec![json!({ "x": 0, "y": 0, "w": 64, "h": 64 })],
        ParamSpec::StringArray(s) => {
            let mut v: Vec<serde_json::Value> = s.enum_values.iter().map(|e| json!([e])).collect();
            v.push(json!(if s.default.is_empty() { &s.enum_values } else { &s.default }));
            v
        }
        ParamSpec::Expand(_) => vec![json!({ "left": 64, "top": 0, "right": 64, "bottom": 0 })],
        ParamSpec::Palette(_) => vec![json!(["#000000", "#ffffff"])],
        other => return sweep_values(other),
    })
}

/// round 3 (catalog-rules): an image adapter refuses at submit only what
/// its `preflight` refuses, in the same words, so nothing the quote takes
/// (the Playground quotes before it generates) is refused after the
/// reservation for a reason the request alone shows. Every row
/// `/v1/images/generations` serves is sent as the video sweeps send theirs
/// (each combination of roles, at the defaults, without and with the
/// longest prompt, with each value of each param and extra, and each pair of
/// param values) to a mock vendor that answers every call. A request
/// `validate_image` refuses goes nowhere; every other one is refused by the
/// preflight and by the submit alike, before any call, or reaches the
/// vendor. The rules seen are
/// IMAGE_RULES: a new one fails until it is listed, and a listed one that
/// stops happening fails too.
#[tokio::test]
async fn an_image_adapter_refuses_at_submit_only_what_its_preflight_refuses() {
    use base64::Engine;
    use litegen::capabilities::RefProviderFormat;
    use litegen::providers::image::{
        bedrock::BedrockImageProvider, bfl::BflProvider, bytedance::ByteDanceImageProvider, fal::FalProvider, google::GoogleProvider,
        ideogram::IdeogramProvider, kling::KlingImageProvider, leonardo::LeonardoImageProvider, luma::LumaImageProvider, minimax::MiniMaxImageProvider,
        openai::OpenAiProvider, pixellab::PixelLabProvider, recraft::RecraftProvider, replicate::ReplicateProvider, runway::RunwayImageProvider,
        tokenhub::TokenHubImageProvider, tripo::TripoImageProvider, vidu::ViduImageProvider,
    };
    use litegen::providers::{ImageProvider, ProviderError, ProviderInstanceConfig};
    use litegen::proxy::materializer::{MaterializedRef, MaterializedRefForm, MaterializedRequest};
    use serde_json::{json, Value};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use wiremock::{matchers::any, Mock, MockServer, ResponseTemplate};

    // Every call is answered 503, so no adapter waits on a job: only
    // whether it called matters here.
    let server = MockServer::builder().disable_request_recording().start().await;
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    Mock::given(any())
        .respond_with(move |_: &wiremock::Request| {
            counted.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(503).set_body_json(json!({ "error": "conformance" }))
        })
        .mount(&server)
        .await;
    let adapter = |vendor: &str| -> Option<Box<dyn ImageProvider>> {
        let mut a: Box<dyn ImageProvider> = match vendor {
            "bedrock" => Box::new(BedrockImageProvider::new()),
            "bfl" => Box::new(BflProvider::new()),
            "bytedance" => Box::new(ByteDanceImageProvider::new()),
            "fal" => Box::new(FalProvider::new()),
            "google" => Box::new(GoogleProvider::new()),
            "ideogram" => Box::new(IdeogramProvider::new()),
            "kling" => Box::new(KlingImageProvider::new()),
            "leonardo" => Box::new(LeonardoImageProvider::new()),
            "luma" => Box::new(LumaImageProvider::new()),
            "minimax" => Box::new(MiniMaxImageProvider::new()),
            "openai" => Box::new(OpenAiProvider::new()),
            "pixellab" => Box::new(PixelLabProvider::new()),
            "recraft" => Box::new(RecraftProvider::new()),
            "replicate" => Box::new(ReplicateProvider::new()),
            "runway" => Box::new(RunwayImageProvider::new()),
            "tokenhub" => Box::new(TokenHubImageProvider::new()),
            "tripo" => Box::new(TripoImageProvider::new()),
            "vidu" => Box::new(ViduImageProvider::new()),
            "xai" => Box::new(litegen::providers::image::xai::XaiImageProvider::new()),
            "alibaba" => Box::new(litegen::providers::image::alibaba::AlibabaImageProvider::new()),
            _ => return None,
        };
        let mut cfg = ProviderInstanceConfig {
            api_key: "conformance-key".into(),
            api_keys: vec![litegen::types::ApiKeyEntry { key: "conformance-key".into(), weight: 1, label: None }],
            api_base: Some(server.uri()),
            ..Default::default()
        };
        cfg.credentials.api_key = Some("conformance-key".into());
        cfg.credentials.key_id = Some("AKIDconformance".into());
        cfg.credentials.key_secret = Some("conformance-secret".into());
        cfg.credentials.region = Some("us-east-1".into());
        a.configure(cfg);
        Some(a)
    };
    // A real PNG, so a rule that reads the bytes (rightly at submit) isn't met.
    let mut png = Vec::new();
    image::RgbaImage::new(512, 512).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let png_b64 = base64::engine::general_purpose::STANDARD.encode(&png);

    let reg = registry();
    let mut rows: Vec<&litegen::capabilities::ModelSchema> = reg
        .all()
        .filter(|m| m.media_type == MediaType::Image && m.task != litegen::capabilities::ModelTask::Segment)
        .filter(|m| !IMAGE_SWEEP_SKIPS.iter().any(|(vendor, _)| *vendor == m.provider))
        .collect();
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    let mut wrong: Vec<String> = Vec::new();
    // (row, mode, case, the adapter's words)
    let mut refused: Vec<(String, String, String, String)> = Vec::new();
    let mut sent = 0usize;
    for m in &rows {
        let Some(provider) = adapter(&m.provider) else {
            wrong.push(format!("{}: say how this test builds the {} adapter", m.id, m.provider));
            continue;
        };
        let ri = m.ref_inputs.as_ref();
        let mut roles: Vec<(&str, u32)> = ri.map(|r| r.roles.iter().map(|(k, s)| (k.as_str(), s.max_count)).collect()).unwrap_or_default();
        roles.sort();
        let mut names: Vec<&String> = m.params.keys().collect();
        names.sort();
        let mut params: Vec<(String, Vec<Value>)> = Vec::new();
        for name in names {
            if IMAGE_SWEEP_UNSENT.iter().any(|(unsent, _)| unsent == name) {
                continue;
            }
            match image_sweep_values(&m.params[name]) {
                Some(values) => params.push((name.clone(), values)),
                None => wrong.push(format!("{}: param {name} ({}) is not swept: say how a request sets it", m.id, m.params[name].kind())),
            }
        }
        let extras: Vec<(String, Vec<Value>)> = m
            .extra_allowlist
            .iter()
            .map(|k| (format!("extra.{k}"), m.extra_params.get(k).and_then(sweep_values).unwrap_or_else(|| vec![json!("litegen-sample")])))
            .collect();
        // A row that takes no prompt (`max_length: 0`) is sent none.
        let prompt = if m.prompt.max_length == Some(0) { String::new() } else { "a lighthouse at dusk".to_string() };
        let mut cases: Vec<SweepCase<'_>> = Vec::new();
        let mut modes: Vec<String> = Vec::new();
        for mask in 0u32..(1 << roles.len()) {
            let combo: Vec<(&str, u32)> = roles.iter().enumerate().filter(|(i, _)| mask & (1u32 << *i) != 0).map(|(_, r)| *r).collect();
            let mode = if combo.is_empty() { "text".to_string() } else { combo.iter().map(|(r, _)| *r).collect::<Vec<_>>().join("+") };
            let one_each: Vec<&str> = combo.iter().map(|(r, _)| *r).collect();
            let mut add = |case: String, images, prompt: String, fields| {
                cases.push((case, images, prompt, fields));
                modes.push(mode.clone());
            };
            add("defaults".into(), one_each.clone(), prompt.clone(), vec![]);
            for (role, max) in combo.iter().filter(|(_, max)| *max > 1) {
                let mut images: Vec<&str> = one_each.iter().copied().filter(|r| r != role).collect();
                images.extend(std::iter::repeat_n(*role, *max as usize));
                add(format!("{max} {role} images"), images, prompt.clone(), vec![]);
            }
            add("no prompt".into(), one_each.clone(), String::new(), vec![]);
            if let Some(n) = m.prompt.max_length {
                add(format!("a {n}-character prompt"), one_each.clone(), "a".repeat(n), vec![]);
            }
            for (field, values) in params.iter().chain(&extras) {
                for v in values {
                    add(format!("{field}={v}"), one_each.clone(), prompt.clone(), vec![(field.clone(), v.clone())]);
                }
            }
            for (i, (f1, values1)) in params.iter().enumerate() {
                for (f2, values2) in &params[i + 1..] {
                    for v1 in values1 {
                        for v2 in values2 {
                            let fields = vec![(f1.clone(), v1.clone()), (f2.clone(), v2.clone())];
                            add(format!("{f1}={v1}, {f2}={v2}"), one_each.clone(), prompt.clone(), fields);
                        }
                    }
                }
            }
        }
        let format = ri.map(|r| &r.provider_format);
        let mut row_sent = 0usize;
        for ((case, images, prompt, fields), mode) in cases.into_iter().zip(modes) {
            let mut body = json!({
                "model": m.id, "prompt": prompt, "strict": true,
                "reference_images": images.iter().map(|role| json!({ "type": "base64", "value": png_b64, "role": role })).collect::<Vec<_>>(),
            });
            for (field, v) in &fields {
                match field.strip_prefix("extra.") {
                    Some(key) => body["extra"][key] = v.clone(),
                    None => body[field.as_str()] = v.clone(),
                }
            }
            let Ok(req) = serde_json::from_value::<litegen::types::ImageGenerationRequest>(body) else {
                wrong.push(format!("{} {mode}, {case}: the request doesn't parse", m.id));
                continue;
            };
            // Refused at validation: never quoted, reserved or sent.
            let Ok(valid) = litegen::api::middleware::validator::validate_image(m, req) else { continue };
            let r = valid.request;
            // As the quote and the generation build them.
            let extras = litegen::api::middleware::validator::image_extras(m, &r);
            let roles = litegen::api::middleware::validator::image_roles(m, &r);
            // Each image in the form the materializer hands this row's adapter,
            // and the mask litegen draws from a region on a row that takes the
            // region as a mask (`apply_image_edit`).
            let form = |i: usize, role: &str| match format {
                Some(RefProviderFormat::Url) => MaterializedRefForm::Url(format!("{}/refs/{i}.png", server.uri())),
                Some(RefProviderFormat::Multipart(f)) => MaterializedRefForm::MultipartField {
                    field_name: f.field_map.get(role).cloned().unwrap_or_else(|| role.to_string()),
                    bytes: png.clone().into(),
                    content_type: "image/png".into(),
                },
                _ => MaterializedRefForm::Base64(png_b64.clone()),
            };
            let mut refs: Vec<MaterializedRef> = r
                .base
                .reference_images
                .iter()
                .enumerate()
                .map(|(i, img)| {
                    let role = img.role.clone().unwrap_or_default();
                    MaterializedRef { form: form(i, &role), role, time_s: None }
                })
                .collect();
            if roles.contains(&"mask") && !refs.iter().any(|r| r.role == "mask") {
                refs.push(MaterializedRef { form: form(refs.len(), "mask"), role: "mask".into(), time_s: None });
            }
            let materialized = MaterializedRequest { refs };
            let quoted = match provider.preflight(m, &r.base, &extras, &roles) {
                Ok(()) => None,
                Err(ProviderError::InvalidRequest(words)) => Some(words),
                Err(e) => {
                    wrong.push(format!("{} {mode}, {case}: the preflight answered {e:?}", m.id));
                    continue;
                }
            };
            calls.store(0, Ordering::SeqCst);
            let out = provider.generate(m, &r.base, &extras, &materialized).await;
            let called = calls.load(Ordering::SeqCst) > 0;
            match (out, called) {
                (Err(ProviderError::InvalidRequest(words)), false) => match &quoted {
                    Some(q) if *q == words => refused.push((m.id.clone(), mode.clone(), case, words)),
                    _ => wrong.push(format!("{} {mode}, {case}: refused at submit, not at the quote ({quoted:?}): {words}", m.id)),
                },
                (Err(e), false) => wrong.push(format!("{} {mode}, {case}: never called the vendor: {e:?}", m.id)),
                (Err(ProviderError::InvalidRequest(words)), true) => {
                    wrong.push(format!("{} {mode}, {case}: refused after calling the vendor: {words}", m.id));
                }
                (_, true) | (Ok(_), false) => match &quoted {
                    Some(words) => wrong.push(format!("{} {mode}, {case}: refused at the quote, sent at submit: {words}", m.id)),
                    None => {
                        sent += 1;
                        row_sent += 1;
                    }
                },
            }
        }
        if row_sent == 0 {
            wrong.push(format!("{}: no request reached {}", m.id, m.provider));
        }
    }
    let mut listed = vec![false; IMAGE_RULES.len()];
    for (row, mode, case, words) in &refused {
        match IMAGE_RULES.iter().position(|(r, md, w)| r == row && (*md == "*" || md == mode) && words.contains(w)) {
            Some(i) => listed[i] = true,
            None => wrong.push(format!("{row} {mode}, {case}: the row takes it, the adapter refuses it: {words}")),
        }
    }
    for (rule, _) in IMAGE_RULES.iter().zip(&listed).filter(|(_, hit)| !**hit) {
        wrong.push(format!("{rule:?}: listed, but its adapter refuses no request its row takes with those words"));
    }
    let vendors: std::collections::BTreeSet<&str> = rows.iter().map(|m| m.provider.as_str()).collect();
    assert!(vendors.len() >= 18 && sent > 2000, "{} rows of {vendors:?}, {sent} requests sent", rows.len());
    wrong.sort();
    assert!(wrong.is_empty(), "{} findings over {} rows ({sent} requests sent):\n{}", wrong.len(), rows.len(), wrong.join("\n"));
}

// ─── Outpaint rows: an expand the adapter needs is required ─────────────────

/// round 3: an image row whose adapter refuses a request without `expand`
/// (an outpaint endpoint that needs its sides) says so (`expand.required`),
/// so the validator refuses that request before the quote and the
/// reservation; and a row that says so has an adapter that refuses it. Each
/// row with an `expand` param is sent its init image and no `expand` against
/// a mock vendor that answers 503: refused before any call, or sent.
#[tokio::test]
async fn every_row_whose_adapter_needs_an_expand_requires_one() {
    use base64::Engine;
    use litegen::capabilities::RefProviderFormat;
    use litegen::providers::image::{fal::FalProvider, mock::MockProvider, recraft::RecraftProvider};
    use litegen::providers::{ImageExtras, ImageProvider, ProviderError, ProviderInstanceConfig};
    use litegen::proxy::materializer::{MaterializedRef, MaterializedRefForm, MaterializedRequest};
    use serde_json::json;
    use wiremock::{matchers::any, Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(any()).respond_with(ResponseTemplate::new(503).set_body_json(json!({ "error": "conformance" }))).mount(&server).await;
    let mut png = Vec::new();
    image::RgbaImage::new(8, 8).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let reg = registry();
    let mut rows: Vec<&litegen::capabilities::ModelSchema> = reg.all().filter(|m| matches!(m.params.get("expand"), Some(ParamSpec::Expand(_)))).collect();
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    let mut wrong = Vec::new();
    for m in &rows {
        let mut adapter: Box<dyn ImageProvider> = match m.provider.as_str() {
            "fal" => Box::new(FalProvider::new()),
            "mock" => Box::new(MockProvider::new()),
            "recraft" => Box::new(RecraftProvider::new()),
            other => {
                wrong.push(format!("{}: say how this test builds the {other} adapter", m.id));
                continue;
            }
        };
        adapter.configure(ProviderInstanceConfig { api_key: "conformance-key".into(), api_base: Some(server.uri()), ..Default::default() });
        let form = match m.ref_inputs.as_ref().map(|r| &r.provider_format) {
            Some(RefProviderFormat::Url) => MaterializedRefForm::Url(format!("{}/init.png", server.uri())),
            Some(RefProviderFormat::Multipart(f)) => MaterializedRefForm::MultipartField {
                field_name: f.field_map.get("init").cloned().unwrap_or_else(|| "image".into()),
                bytes: png.clone().into(),
                content_type: "image/png".into(),
            },
            _ => MaterializedRefForm::Base64(base64::engine::general_purpose::STANDARD.encode(&png)),
        };
        let materialized = MaterializedRequest { refs: vec![MaterializedRef { role: "init".into(), form, time_s: None }] };
        let base: litegen::types::BaseGenerationRequest = serde_json::from_value(json!({ "prompt": "", "model": m.id })).unwrap();
        let extras = ImageExtras {
            vendor_job: Default::default(),
            size: None,
            resolution: None,
            aspect_ratio: None,
            quality: None,
            style: None,
            steps: None,
            guidance_scale: None,
            strength: None,
            response_format: "b64_json".to_string(),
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
        };
        let out = adapter.generate(m, &base, &extras, &materialized).await;
        let refused = matches!(&out, Err(ProviderError::InvalidRequest(_)));
        let required = matches!(m.params.get("expand"), Some(ParamSpec::Expand(e)) if e.required);
        if refused != required {
            let answer = out.as_ref().err().map(|e| format!("{e:?}")).unwrap_or_else(|| "it was made".into());
            wrong.push(format!(
                "{}: expand.required is {required}, but the adapter {} a request without expand ({answer})",
                m.id,
                if refused { "refuses" } else { "sends" }
            ));
        }
    }
    let ids: Vec<&str> = rows.iter().map(|m| m.id.as_str()).collect();
    // fal's outpaint and the mock's (Stability's went with its API, 2026-12-10).
    assert!(ids.len() >= 2, "{ids:?}");
    assert!(wrong.is_empty(), "{} of {} rows:\n{}", wrong.len(), ids.len(), wrong.join("\n"));
}

// ─── fal: the image models other vendors make and it resells, read 2026-12-23 ───
//
// Each row is one model, whose text-to-image and edit endpoints fal's adapter
// picks by whether images are sent. The facts are fal's own, never the
// vendor's or another hub's:
// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=<endpoint>> (each endpoint's schema)
// @see <https://fal.ai/models/<endpoint>/llms.txt> and the model page itself (each endpoint's price)

/// (id, the endpoint its API page is for, its image roles and the most of
/// each, its enumerated params with their defaults, the longest prompt, its
/// vendor-only fields).
type FalResold = (
    &'static str,
    &'static str,
    &'static [(&'static str, u32)],
    &'static [(&'static str, &'static [&'static str], Option<&'static str>)],
    Option<usize>,
    &'static [&'static str],
);

/// Google's 14 ratios: "Supports extreme ratios: 4:1, 1:4, 8:1, 1:8".
const NANO_BANANA_RATIOS: &[&str] = &["21:9", "16:9", "3:2", "4:3", "5:4", "1:1", "4:5", "3:4", "2:3", "9:16", "4:1", "1:4", "8:1", "1:8"];
const UPSCALE_TIERS: (&str, &[&str], Option<&str>) = ("resolution", &["2K", "4K"], Some("2K"));
const PNG_FIRST: (&str, &[&str], Option<&str>) = ("output_format", &["png", "jpeg", "webp"], Some("png"));
const JPEG_FIRST: (&str, &[&str], Option<&str>) = ("output_format", &["jpeg", "png", "webp"], Some("jpeg"));
const PNG_OR_JPEG: (&str, &[&str], Option<&str>) = ("output_format", &["png", "jpeg"], Some("png"));
const JPEG_OR_PNG: (&str, &[&str], Option<&str>) = ("output_format", &["jpeg", "png"], Some("jpeg"));
const CUTOUT: (&str, &[&str], Option<&str>) = ("background", &["transparent", "opaque"], None);

const FAL_RESOLD: &[FalResold] = &[
    // "Up to 14 reference images"; "thinking_level … high uses more thinking tokens and costs
    // more", with no figure, so the token-priced rows stop at medium. 8K is off litegen's scale.
    (
        "fal/nano-banana-3",
        "google/nano-banana-3",
        &[("init", 14), ("mask", 1)],
        &[("resolution", &["1K", "2K", "4K"], Some("1K")), PNG_FIRST, CUTOUT],
        Some(50_000),
        &["thinking_level", "safety_tolerance", "system_prompt"],
    ),
    (
        "fal/nano-banana-2.1",
        "google/nano-banana-2.1",
        &[("init", 14)],
        &[("resolution", &["1K", "2K", "4K"], Some("1K")), PNG_FIRST],
        Some(50_000),
        &["thinking_level", "safety_tolerance", "system_prompt"],
    ),
    ("fal/nano-banana-lite", "google/nano-banana-lite", &[("init", 14)], &[PNG_FIRST], Some(50_000), &["safety_tolerance", "system_prompt"]),
    (
        "fal/nano-banana-2",
        "fal-ai/nano-banana-2",
        &[("init", 14)],
        &[("resolution", &["0.5K", "1K", "2K", "4K"], Some("1K")), PNG_FIRST],
        Some(50_000),
        &["enable_web_search", "enable_image_search", "thinking_level", "safety_tolerance", "system_prompt"],
    ),
    (
        "fal/nano-banana-pro",
        "fal-ai/nano-banana-pro",
        &[("init", 14)],
        &[("resolution", &["1K", "2K", "4K"], Some("1K")), PNG_FIRST],
        Some(50_000),
        &["enable_web_search", "safety_tolerance", "system_prompt"],
    ),
    // "A maximum of 16 images are allowed." `auto` has no price: "the model picks the quality,
    // so the cost can reach the max column".
    (
        "fal/gpt-image-2.6-sunburst",
        "openai/gpt-image-2.6/sunburst/text-to-image",
        &[("init", 16), ("mask", 1)],
        &[("quality", &["low", "medium", "high", "xhigh", "max"], Some("high")), PNG_FIRST, CUTOUT],
        Some(32_000),
        &["reasoning_effort", "output_compression"],
    ),
    (
        "fal/gpt-image-2.6-flare",
        "openai/gpt-image-2.6/flare/text-to-image",
        &[("init", 16), ("mask", 1)],
        &[("quality", &["low", "medium", "high", "xhigh", "max"], Some("high")), PNG_FIRST, CUTOUT],
        Some(32_000),
        &["reasoning_effort", "output_compression"],
    ),
    (
        "fal/gpt-image-2.5-sunburst",
        "openai/gpt-image-2.5/sunburst/text-to-image",
        &[("init", 16), ("mask", 1)],
        &[("quality", &["low", "medium", "high", "xhigh", "max"], Some("high")), PNG_FIRST, CUTOUT],
        Some(32_000),
        &["output_compression"],
    ),
    (
        "fal/gpt-image-2.5-flare",
        "openai/gpt-image-2.5/flare/text-to-image",
        &[("init", 16), ("mask", 1)],
        &[("quality", &["low", "medium", "high", "xhigh", "max"], Some("high")), PNG_FIRST, CUTOUT],
        Some(32_000),
        &["output_compression"],
    ),
    (
        "fal/gpt-image-2",
        "openai/gpt-image-2",
        &[("init", 16), ("mask", 1)],
        &[("quality", &["low", "medium", "high"], Some("high")), PNG_FIRST, CUTOUT],
        Some(32_000),
        &["output_compression"],
    ),
    // "Up to 10 images are supported; if more are sent, only the last 10 are used." Seedream 5.0
    // Pro's price turns at 1536², which an `auto_1.5K` image may pass, so it has no 1.5K tier.
    (
        "fal/seedream-5.5",
        "bytedance/seedream/v5.5/text-to-image",
        &[("init", 10)],
        &[("resolution", &["1K", "1.5K", "2K"], Some("2K")), PNG_OR_JPEG, CUTOUT],
        None,
        &["watermark"],
    ),
    (
        "fal/seedream-5-pro",
        "bytedance/seedream/v5/pro/text-to-image",
        &[("init", 10)],
        &[("resolution", &["1K", "2K"], Some("2K")), JPEG_OR_PNG],
        None,
        &["watermark", "enhance_prompt_mode"],
    ),
    (
        "fal/seedream-5-flash",
        "bytedance/seedream/v5/flash/text-to-image",
        &[("init", 10)],
        &[("resolution", &["1K", "1.5K", "2K"], Some("2K")), JPEG_OR_PNG],
        None,
        &["watermark"],
    ),
    // The schema's `auto_4K` contradicts the page's "2560x1440 to 3072x3072 total pixels".
    (
        "fal/seedream-5-lite",
        "bytedance/seedream/v5/lite/text-to-image",
        &[("init", 10)],
        &[("resolution", &["2K", "3K"], Some("2K")), JPEG_OR_PNG],
        None,
        &["watermark"],
    ),
    ("fal/seedream-4.5", "fal-ai/bytedance/seedream/v4.5/text-to-image", &[("init", 10)], &[("resolution", &["2K", "4K"], Some("2K"))], None, &[]),
    // "Up to four references plus the primary source, or three references plus the primary source
    // and mask."
    (
        "fal/ideogram-4.6",
        "ideogram/v4.6",
        &[("init", 1), ("mask", 1), ("reference", 4)],
        &[("quality", &["very_low", "low", "medium", "high"], Some("medium")), CUTOUT],
        Some(10_000),
        &["enable_prompt_expansion", "edit_precision"],
    ),
    (
        "fal/ideogram-4.5",
        "ideogram/v4.5",
        &[("init", 1), ("mask", 1), ("reference", 4)],
        &[("quality", &["very_low", "low", "medium", "high"], Some("medium")), CUTOUT],
        Some(10_000),
        &["enable_prompt_expansion", "edit_precision"],
    ),
    // "Provide between 1 and 10 HTTP(S) or data URLs."
    ("fal/muse-image-2", "meta/muse-image-2", &[("init", 10)], &[("output_format", &["webp", "png", "jpeg"], Some("webp"))], None, &[]),
    // "A maximum of 5 images are supported" (3 on Quality). 1.5k has no price, and `auto` quality is
    // "`low` for generation" and "`medium` for editing", which cost differently.
    (
        "fal/grok-imagine-image-2.0",
        "xai/grok-imagine-image/v2.0/text-to-image",
        &[("init", 5)],
        &[("resolution", &["1K", "2K"], Some("1K")), ("quality", &["low", "medium"], Some("medium")), JPEG_FIRST],
        Some(8_000),
        &[],
    ),
    (
        "fal/grok-imagine-image-quality",
        "xai/grok-imagine-image/quality/text-to-image",
        &[("init", 3)],
        &[("resolution", &["1K", "2K"], Some("1K")), JPEG_FIRST],
        Some(8_000),
        &[],
    ),
    // "1-3 images required"; "1-4 images required".
    ("fal/qwen-image-3", "alibaba/qwen-image-3/text-to-image", &[("init", 3)], &[PNG_FIRST], Some(5_000), &["enable_prompt_expansion"]),
    ("fal/wan-2.7-image", "fal-ai/wan/v2.7/text-to-image", &[("init", 4)], &[JPEG_FIRST], Some(2_000), &["enable_prompt_expansion"]),
    ("fal/wan-2.7-image-pro", "fal-ai/wan/v2.7/pro/text-to-image", &[("init", 4)], &[JPEG_FIRST], Some(2_000), &["enable_prompt_expansion"]),
    // "Reference images (1-10)."; 8K is off litegen's scale.
    ("fal/kling-image-v4", "kling/v4/text-to-image", &[("init", 10)], &[("resolution", &["2K", "4K"], Some("2K"))], Some(50_000), &[]),
    ("fal/kling-image-v3", "fal-ai/kling-image/v3/text-to-image", &[("init", 1)], &[("resolution", &["1K", "2K"], Some("1K")), PNG_FIRST], Some(2_500), &[]),
    (
        "fal/kling-image-o3",
        "fal-ai/kling-image/o3/text-to-image",
        &[("init", 10)],
        &[("resolution", &["1K", "2K", "4K"], Some("1K")), PNG_FIRST],
        Some(2_500),
        &[],
    ),
    // "The URLs of the images to edit or reference (up to 5)."
    ("fal/mai-image-2.7", "microsoft/mai-image-2.7/text-to-image", &[("init", 5)], &[PNG_FIRST, CUTOUT], Some(20_000), &[]),
    ("fal/mai-image-2.7-flash", "microsoft/mai-image-2.7/flash/text-to-image", &[("init", 5)], &[PNG_FIRST, CUTOUT], Some(20_000), &[]),
    // "The images to edit or compose, at most 16"; "Reference images to edit or combine (1-8)"; "At
    // most 10 entries."
    ("fal/minimax-h3-image", "minimax/h3-image/text-to-image", &[("init", 16)], &[PNG_FIRST], Some(32_000), &["enable_prompt_expansion"]),
    ("fal/minimax-h3-image-highspeed", "minimax/h3-image/highspeed/text-to-image", &[("init", 16)], &[PNG_FIRST], Some(32_000), &["enable_prompt_expansion"]),
    ("fal/krea-3", "krea/v3/text-to-image", &[("init", 8)], &[PNG_OR_JPEG], Some(5_000), &["reasoning_level"]),
    ("fal/krea-2-large", "krea/v2/large/text-to-image", &[("style", 10)], &[], Some(5_000), &["creativity", "intensity", "complexity", "movement"]),
    ("fal/krea-2-medium", "krea/v2/medium/text-to-image", &[("style", 10)], &[], Some(5_000), &["creativity", "intensity", "complexity", "movement"]),
    (
        "fal/krea-2-medium-turbo",
        "krea/v2/medium/turbo/text-to-image",
        &[("style", 10)],
        &[],
        Some(5_000),
        &["creativity", "intensity", "complexity", "movement"],
    ),
    // `reference_image_urls`: at most 9 from text, 8 beside the image to edit.
    (
        "fal/luma-uni-1",
        "luma/agent/uni-1/v1/text-to-image",
        &[("init", 1), ("reference", 9)],
        &[("style", &["auto", "manga"], Some("auto")), ("output_format", &["png", "jpeg"], None)],
        Some(6_000),
        &[],
    ),
    (
        "fal/luma-uni-1-max",
        "luma/agent/uni-1/v1/max",
        &[("init", 1), ("reference", 9)],
        &[("style", &["auto", "manga"], Some("auto")), ("output_format", &["png", "jpeg"], None)],
        Some(6_000),
        &[],
    ),
    // "A maximum of 3 images are supported."; "up to 3 reference images simultaneously".
    ("fal/hunyuan-image-3", "fal-ai/hunyuan-image/v3/instruct/text-to-image", &[("init", 3)], &[PNG_OR_JPEG], None, &["enable_prompt_expansion"]),
    ("fal/vidu-q2-image", "fal-ai/vidu/q2/text-to-image", &[("reference", 3)], &[], Some(1_500), &[]),
    ("fal/qwen-image-2512", "fal-ai/qwen-image-2512", &[], &[PNG_FIRST], None, &["acceleration"]),
    ("fal/qwen-image-edit-2511", "fal-ai/qwen-image-edit-2511", &[("init", 3)], &[PNG_FIRST], None, &["acceleration"]),
    ("fal/z-image-turbo", "fal-ai/z-image/turbo", &[("init", 1), ("mask", 1)], &[PNG_FIRST], None, &["acceleration", "enable_prompt_expansion"]),
    ("fal/hidream-o1-image", "fal-ai/hidream-o1-image", &[("init", 10)], &[PNG_FIRST], None, &["keep_original_aspect"]),
    ("fal/hidream-o1-image-dev", "fal-ai/hidream-o1-image/dev", &[("init", 10)], &[PNG_FIRST], None, &["keep_original_aspect"]),
    ("fal/ernie-image", "fal-ai/ernie-image", &[], &[JPEG_OR_PNG], None, &["acceleration", "enable_prompt_expansion"]),
    ("fal/ernie-image-turbo", "fal-ai/ernie-image/turbo", &[], &[JPEG_OR_PNG], None, &["acceleration", "enable_prompt_expansion"]),
    // "'ecommerce' … requires 1-3 product images"; a 2K page can pass the 64 MiB litegen downloads.
    (
        "fal/kling-image-v4-long",
        "kling/v4/long-image",
        &[("init", 3), ("style", 1), ("subject", 1)],
        &[("resolution", &["1K"], Some("1K"))],
        Some(166_000),
        &["length"],
    ),
    ("fal/ideogram-vector", "ideogram/vector/text-to-vector", &[("init", 5)], &[("quality", &["low", "medium", "high"], Some("medium"))], Some(9_500), &[]),
    ("fal/ideogram-vectorize", "ideogram/vector/image-to-vector", &[("init", 1)], &[], Some(0), &["mode"]),
    // "One to three image URLs used as style references."
    ("fal/krea-2-turbo", "fal-ai/krea-2/turbo", &[("style", 3)], &[PNG_OR_JPEG], Some(5_000), &["acceleration", "enable_prompt_expansion", "style_scale"]),
    ("fal/z-image-base", "fal-ai/z-image/base", &[], &[PNG_FIRST], None, &["acceleration"]),
    // Operations: each takes one image, and the prompt only where the new background needs one.
    // Topaz's models other than Wonder 4, 3.5 and 3 cost twice as much, so they aren't offered.
    ("fal/nano-banana-3-upscale", "google/nano-banana-3/upsample", &[("init", 1)], &[UPSCALE_TIERS, PNG_FIRST], Some(0), &["safety_tolerance"]),
    (
        "fal/topaz-upscale-precision",
        "topaz/upscale/image/precision",
        &[("init", 1)],
        &[UPSCALE_TIERS, JPEG_OR_PNG],
        Some(0),
        &[
            "model",
            "subject_detection",
            "face_enhancement",
            "face_enhancement_creativity",
            "face_enhancement_strength",
            "sharpen",
            "denoise",
            "fix_compression",
        ],
    ),
    (
        "fal/topaz-upscale-generative",
        "topaz/upscale/image/generative",
        &[("init", 1)],
        &[UPSCALE_TIERS, JPEG_OR_PNG],
        Some(0),
        &["model", "subject_detection", "face_enhancement", "face_enhancement_creativity", "face_enhancement_strength", "enhancement_strength"],
    ),
    (
        "fal/topaz-upscale-creative",
        "topaz/upscale/image/creative",
        &[("init", 1)],
        &[UPSCALE_TIERS, JPEG_OR_PNG],
        Some(0),
        &["model", "creativity", "color_preservation", "autoprompt"],
    ),
    ("fal/topaz-upscale-transparent", "topaz/upscale/image/transparent", &[("init", 1)], &[("output_format", &["png"], Some("png"))], Some(0), &[]),
    ("fal/ideogram-object-removal", "fal-ai/ideogram/object-removal", &[("init", 1), ("mask", 1)], &[], Some(0), &[]),
    ("fal/ideogram-remove-background", "fal-ai/ideogram/remove-background", &[("init", 1)], &[], Some(0), &[]),
    (
        "fal/ideogram-replace-background",
        "fal-ai/ideogram/v3/replace-background",
        &[("init", 1), ("style", 3)],
        &[("quality", &["turbo", "balanced", "quality"], Some("balanced")), ("style", &["AUTO", "GENERAL", "REALISTIC", "DESIGN"], None)],
        None,
        &["enable_prompt_expansion"],
    ),
    ("fal/pixelcut-remove-background", "pixelcut/background-removal", &[("init", 1)], &[], Some(0), &[]),
    ("fal/pixelcut-expand", "pixelcut/expand", &[("init", 1)], &[JPEG_OR_PNG], Some(0), &[]),
    ("fal/google-virtual-try-on", "google/virtual-try-on", &[("init", 1), ("reference", 1)], &[], Some(0), &[]),
];

/// Every row carries its endpoints' own limits: the images each takes, each
/// enumerated param's values and default, the prompt's length, and the vendor
/// fields let through, each with its API page.
#[test]
fn fal_resold_image_rows_are_carried_with_fals_contract() {
    let reg = registry();
    for (id, endpoint, roles, enums, prompt, extras) in FAL_RESOLD {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.docs_url.as_deref(), Some(format!("https://fal.ai/models/{endpoint}/api").as_str()), "{id}");
        let mut got: Vec<(&str, u32)> = m.ref_inputs.iter().flat_map(|r| r.roles.iter().map(|(k, r)| (k.as_str(), r.max_count))).collect();
        got.sort();
        assert_eq!(got, *roles, "{id}: its images");
        assert_eq!(m.capabilities.image_to_image || m.capabilities.background_removal, !roles.is_empty(), "{id}");
        assert_eq!(m.capabilities.inpainting, roles.iter().any(|(r, _)| *r == "mask"), "{id}: a mask");
        for (param, values, default) in *enums {
            assert_eq!(enum_values(&reg, id, param), *values, "{id} {param}");
            assert!(matches!(m.params.get(*param), Some(ParamSpec::String(s)) if s.default.as_deref() == *default), "{id} {param} defaults to {default:?}");
        }
        let declared = m.params.values().filter(|p| matches!(p, ParamSpec::String(s) if !s.enum_values.is_empty())).count();
        assert_eq!(declared, enums.len(), "{id}: every enumerated param is listed here");
        // An edit-only model needs its image; every other also draws from a prompt alone.
        let edits_only = m.ref_inputs.as_ref().is_some_and(|r| r.roles.get("init").is_some_and(|r| r.required));
        assert_eq!(m.capabilities.text_to_image, !edits_only, "{id}");
        assert_eq!(m.prompt.max_length, *prompt, "{id}: the longest prompt");
        assert_eq!(m.extra_allowlist, *extras, "{id}: vendor-only fields");
    }
    for id in ["fal/nano-banana-3", "fal/nano-banana-2.1", "fal/nano-banana-lite", "fal/nano-banana-2", "fal/nano-banana-pro"] {
        assert_eq!(aspect_ratios(&reg, id), NANO_BANANA_RATIOS, "{id}");
        assert_eq!(reg.get(id).unwrap().prompt.min_length, Some(3), "{id}: \"3–50,000 characters\"");
    }
    // Kling's eight ratios, and Grok's: "21:9" and "5:2" are 2.0's alone.
    for id in ["fal/kling-image-v4", "fal/kling-image-v3", "fal/kling-image-o3"] {
        assert_eq!(aspect_ratios(&reg, id), ["16:9", "9:16", "1:1", "4:3", "3:4", "3:2", "2:3", "21:9"], "{id}");
    }
    let quality = aspect_ratios(&reg, "fal/grok-imagine-image-quality");
    assert_eq!(quality, ["2:1", "20:9", "19.5:9", "16:9", "4:3", "3:2", "1:1", "2:3", "3:4", "9:16", "9:19.5", "9:20", "1:2"]);
    assert_eq!(aspect_ratios(&reg, "fal/grok-imagine-image-2.0"), [quality, vec!["21:9".into(), "5:2".into()]].concat());
    assert_eq!(aspect_ratios(&reg, "fal/krea-2-large"), ["1:1", "4:3", "3:2", "16:9", "2.35:1", "4:5", "3:4", "2:3", "9:16"]);
    assert_eq!(aspect_ratios(&reg, "fal/luma-uni-1"), ["3:1", "2:1", "16:9", "3:2", "1:1", "2:3", "9:16", "1:2", "1:3"]);
    assert_eq!(aspect_ratios(&reg, "fal/vidu-q2-image"), ["16:9", "9:16", "1:1"]);
    // Steps: "The dev model is distilled for 28 steps", Z-Image Turbo 1 to 8, ERNIE 1 to 100 and 1 to 20.
    for (id, most, default) in [
        ("fal/hidream-o1-image", 50, 50),
        ("fal/hidream-o1-image-dev", 28, 28),
        ("fal/z-image-turbo", 8, 8),
        ("fal/qwen-image-2512", 50, 28),
        ("fal/qwen-image-edit-2511", 50, 28),
        ("fal/ernie-image", 100, 50),
        ("fal/ernie-image-turbo", 20, 8),
    ] {
        assert!(
            matches!(reg.get(id).unwrap().params.get("steps"), Some(ParamSpec::Int(s)) if (s.min, s.max, s.default) == (Some(1), Some(most), Some(default))),
            "{id}"
        );
    }
    // Masks: "White pixels (>127) are editable", "White marks regions to edit", and Ideogram's
    // "Black edits, white preserves". Z-Image's is not said; the white part is what changed in
    // fal's own example.
    use litegen::capabilities::MaskConvention::{BlackEdits, WhiteEdits};
    for (id, edits) in [
        ("fal/nano-banana-3", WhiteEdits),
        ("fal/gpt-image-2.6-sunburst", WhiteEdits),
        ("fal/gpt-image-2", WhiteEdits),
        ("fal/ideogram-4.6", BlackEdits),
        ("fal/ideogram-4.5", BlackEdits),
        ("fal/z-image-turbo", WhiteEdits),
    ] {
        assert_eq!(reg.get(id).unwrap().ref_inputs.as_ref().unwrap().roles["mask"].convention, Some(edits), "{id}");
    }
}

/// The sizes each takes: "Total pixels must be between 921600 and 8294400,
/// with aspect ratio between 1/16 and 16" (Seedream 5.5; 4624220 on Pro and
/// Flash), Ideogram 4.6's "at least 256 per side, multiples of 32, at most
/// 4096 per side, with an aspect ratio within 1:6 and 6:1", Muse's "262,144 to
/// 4,608,000 pixels … from 1:4 to 4:1", and lists for GPT Image, whose prices
/// fal gives by size, and Ideogram 4.5 ("Explicit dimensions must match a
/// supported size").
#[test]
fn fal_resold_image_sizes_are_the_ones_fal_takes_and_prices() {
    use litegen::capabilities::schema::SizeSpec;
    let reg = registry();
    let free = |id: &str| match reg.get(id).unwrap_or_else(|| panic!("{id} missing")).params.get("size") {
        Some(ParamSpec::Size(SizeSpec::Freeform(f))) => (f.min_pixels, f.max_pixels, f.max_aspect, f.multiple_of),
        other => panic!("{id} size: {other:?}"),
    };
    assert_eq!(free("fal/seedream-5.5"), (Some(921_600), Some(8_294_400), Some(16.0), None));
    for id in ["fal/seedream-5-pro", "fal/seedream-5-flash"] {
        assert_eq!(free(id), (Some(921_600), Some(4_624_220), Some(16.0), None), "{id}");
    }
    assert_eq!(free("fal/seedream-5-lite"), (Some(3_686_400), Some(9_437_184), Some(16.0), None));
    assert_eq!(free("fal/ideogram-4.6"), (None, None, Some(6.0), Some(32)));
    assert_eq!(free("fal/muse-image-2"), (Some(262_144), Some(4_608_000), Some(4.0), Some(16)));
    // "Total number of pixels must be between 512x512 and 2048x2048"; DashScope's "[768*768,
    // 2048*2048], and … [1:8, 8:1]"; "Each side must be at least 768 pixels and the total pixel count
    // at most 4,194,304"; "655360 to 20000000 pixels … between 1:3 and 3:1"; "rounded up to multiples
    // of 16, at most 4,220,160 total pixels"; "rounded down to a multiple of 32".
    assert_eq!(free("fal/qwen-image-3"), (Some(262_144), Some(4_194_304), Some(4.0), None));
    for id in ["fal/wan-2.7-image", "fal/wan-2.7-image-pro"] {
        assert_eq!(free(id), (Some(589_824), Some(4_194_304), Some(8.0), None), "{id}");
    }
    for id in ["fal/mai-image-2.7", "fal/mai-image-2.7-flash"] {
        assert_eq!(free(id), (None, Some(4_194_304), None, Some(16)), "{id}");
        assert!(
            matches!(reg.get(id).unwrap().params.get("size"), Some(ParamSpec::Size(SizeSpec::Freeform(f))) if (f.min_width, f.min_height) == (768, 768)),
            "{id}"
        );
    }
    for id in ["fal/minimax-h3-image", "fal/minimax-h3-image-highspeed"] {
        assert_eq!(free(id), (Some(655_360), Some(20_000_000), Some(3.0), None), "{id}");
    }
    assert_eq!(free("fal/krea-3"), (None, Some(4_220_160), None, Some(16)));
    assert_eq!(free("fal/hidream-o1-image"), (None, None, None, Some(32)));
    let listed = |id: &str| match reg.get(id).unwrap().params.get("size") {
        Some(ParamSpec::Size(SizeSpec::Enum(e))) => e.values.clone(),
        other => panic!("{id} size: {other:?}"),
    };
    // On an edit a size is in "multiples of 32", which 720, 1296 and their kin are not.
    for (w, h) in listed("fal/ideogram-4.5") {
        assert!(w % 32 == 0 && h % 32 == 0 && u64::from(w) * u64::from(h) <= 4_194_304, "{w}x{h}: both endpoints take it");
    }
    assert!(listed("fal/ideogram-4.5").contains(&(2560, 1440)));
    for id in ["fal/gpt-image-2.6-sunburst", "fal/gpt-image-2.6-flare", "fal/gpt-image-2.5-sunburst", "fal/gpt-image-2.5-flare", "fal/gpt-image-2"] {
        for (w, h) in listed(id) {
            assert!(w % 16 == 0 && h % 16 == 0 && w.max(h) <= 3840 && w.max(h) <= 3 * w.min(h), "{id} {w}x{h}");
            assert!((655_360..=8_294_400).contains(&(u64::from(w) * u64::from(h))), "{id} {w}x{h}");
        }
    }
}

/// What `id`'s row charges for a request with these `fields`; `images` counts
/// the images it sends by role.
fn fal_resold_price(reg: &CapabilityRegistry, id: &str, fields: &serde_json::Value) -> f64 {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    let mut req = fields.clone();
    let images: Vec<serde_json::Value> = fields["images"]
        .as_object()
        .into_iter()
        .flatten()
        .flat_map(|(role, n)| (0..n.as_u64().unwrap()).map(move |_| serde_json::json!({ "type": "url", "value": "https://x/a.png", "role": role })))
        .collect();
    let body = req.as_object_mut().unwrap();
    body.remove("images");
    body.insert("model".into(), id.into());
    body.insert("prompt".into(), "x".into());
    body.insert("reference_images".into(), images.into());
    let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
    let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
    unit_price_usd(m, &PriceFacts::new(m, &base, &req))
}

/// fal's price for each kind of request its page prices. Nano Banana 3, 2.1
/// and Lite are billed by the token: the example answer in fal's schemas is
/// 1,120 output image tokens, 200 text tokens and 30 input tokens for
/// $0.0413468, "Google lists output images at about 1,120 tokens at 1K, 1,680
/// at 2K, and 3,780 at 4K", and "Each input image is about 1,120 tokens".
/// @see <https://fal.ai/models/google/nano-banana-2.1/edit> (2026-12-23)
#[test]
fn fal_resold_image_prices_are_fals() {
    use serde_json::json;
    let reg = registry();
    let token = |image: f64, images: f64| 0.0018175 + image * 35.294e-6 + images * 1120.0 * 1.764e-6;
    let lite = |images: f64| 1120.0 * 37.5e-6 + images * 1120.0 * 0.3125e-6;
    for (id, fields, usd) in [
        ("fal/nano-banana-3", json!({}), token(1120.0, 0.0)),
        ("fal/nano-banana-3", json!({ "resolution": "2K" }), token(1680.0, 0.0)),
        ("fal/nano-banana-3", json!({ "resolution": "4K", "images": { "init": 14 } }), token(3780.0, 14.0)),
        // A masked edit keeps its image's size, up to 2K.
        ("fal/nano-banana-3", json!({ "images": { "init": 1, "mask": 1 } }), token(1680.0, 2.0)),
        ("fal/nano-banana-2.1", json!({}), token(1120.0, 0.0)),
        ("fal/nano-banana-2.1", json!({ "resolution": "2K", "images": { "init": 2 } }), token(1680.0, 2.0)),
        ("fal/nano-banana-2.1", json!({ "resolution": "4K" }), token(3780.0, 0.0)),
        ("fal/nano-banana-lite", json!({}), lite(0.0)),
        ("fal/nano-banana-lite", json!({ "images": { "init": 14 } }), lite(14.0)),
        // "$0.06 at 0.5K (512px), $0.08 at 1K, $0.12 at 2K and $0.16 at 4K. Web or image search adds $0.015 per
        // image, and high thinking adds $0.002 per image."
        ("fal/nano-banana-2", json!({}), 0.08),
        ("fal/nano-banana-2", json!({ "resolution": "0.5K", "images": { "init": 3 } }), 0.06),
        ("fal/nano-banana-2", json!({ "resolution": "2K" }), 0.12),
        ("fal/nano-banana-2", json!({ "resolution": "4K", "extra": { "enable_web_search": true, "thinking_level": "high" } }), 0.16 + 0.015 + 0.002),
        ("fal/nano-banana-2", json!({ "extra": { "enable_image_search": true } }), 0.08 + 0.015),
        ("fal/nano-banana-2", json!({ "extra": { "enable_image_search": true, "enable_web_search": true } }), 0.08 + 0.015),
        // "$0.15 at 1K and 2K and $0.30 at 4K. If web search is used, an additional $0.015".
        ("fal/nano-banana-pro", json!({ "resolution": "2K" }), 0.15),
        ("fal/nano-banana-pro", json!({ "resolution": "4K", "extra": { "enable_web_search": true } }), 0.30 + 0.015),
        // "$0.03 at 1K or 1.5K, $0.0525 at 2K, or $0.1185 at 4K, plus $0.012 per input image", and
        // fal's own sums: "with 2 input images, one output costs $0.054 at 1.5K, $0.0765 at 2K or
        // $0.1425 at 4K".
        ("fal/seedream-5.5", json!({}), 0.0525),
        ("fal/seedream-5.5", json!({ "resolution": "1K" }), 0.03),
        ("fal/seedream-5.5", json!({ "resolution": "1.5K", "images": { "init": 2 } }), 0.054),
        ("fal/seedream-5.5", json!({ "images": { "init": 2 } }), 0.0765),
        ("fal/seedream-5.5", json!({ "size": "3840x2160", "images": { "init": 2 } }), 0.1425),
        ("fal/seedream-5.5", json!({ "size": "1536x1536" }), 0.03),
        ("fal/seedream-5.5", json!({ "size": "2048x2048" }), 0.0525),
        // "$0.0675 … up to and including 1536 × 1536 pixels, or $0.135 … The first input image is
        // not charged, and every additional input image will cost $0.0045."
        ("fal/seedream-5-pro", json!({}), 0.135),
        ("fal/seedream-5-pro", json!({ "resolution": "1K", "images": { "init": 1 } }), 0.0675),
        ("fal/seedream-5-pro", json!({ "size": "1536x1536", "images": { "init": 10 } }), 0.0675 + 9.0 * 0.0045),
        ("fal/seedream-5-pro", json!({ "size": "1552x1536" }), 0.135),
        ("fal/seedream-5-flash", json!({ "resolution": "1K", "images": { "init": 10 } }), 0.027),
        ("fal/seedream-5-lite", json!({ "resolution": "3K" }), 0.035),
        ("fal/seedream-4.5", json!({ "resolution": "4K", "images": { "init": 1 } }), 0.04),
        // "At 2K or below, very low costs $0.008, low $0.03, medium $0.06, and high $0.10. Above
        // 2K, low costs $0.06, medium $0.12, and high $0.20"; an edit's high is $0.22, and above 2K
        // its medium is $0.20 and its high $0.60. "Reference images, masks … are free."
        ("fal/ideogram-4.6", json!({}), 0.06),
        ("fal/ideogram-4.6", json!({ "quality": "very_low", "size": "2048x2048" }), 0.008),
        ("fal/ideogram-4.6", json!({ "quality": "high", "size": "2048x2048" }), 0.10),
        ("fal/ideogram-4.6", json!({ "quality": "low", "size": "4096x2304" }), 0.06),
        ("fal/ideogram-4.6", json!({ "size": "2080x2048" }), 0.12),
        ("fal/ideogram-4.6", json!({ "quality": "high", "size": "4096x4096" }), 0.20),
        ("fal/ideogram-4.6", json!({ "images": { "init": 1, "reference": 4 } }), 0.06),
        ("fal/ideogram-4.6", json!({ "quality": "low", "images": { "init": 1 } }), 0.03),
        ("fal/ideogram-4.6", json!({ "quality": "high", "images": { "init": 1, "mask": 1 } }), 0.22),
        ("fal/ideogram-4.6", json!({ "quality": "low", "size": "4096x2304", "images": { "init": 1 } }), 0.06),
        ("fal/ideogram-4.6", json!({ "size": "4096x2304", "images": { "init": 1 } }), 0.20),
        ("fal/ideogram-4.6", json!({ "quality": "high", "size": "4096x2304", "images": { "init": 1 } }), 0.60),
        // "$0.03 per image with Low, $0.06 with Medium, and $0.10 with High quality. The image size
        // does not change the price."; an edit's very low is $0.008 and its high $0.22.
        ("fal/ideogram-4.5", json!({ "size": "2048x2048" }), 0.06),
        ("fal/ideogram-4.5", json!({ "quality": "low" }), 0.03),
        ("fal/ideogram-4.5", json!({ "quality": "high" }), 0.10),
        ("fal/ideogram-4.5", json!({ "quality": "very_low", "images": { "init": 1 } }), 0.008),
        ("fal/ideogram-4.5", json!({ "quality": "high", "images": { "init": 1 } }), 0.22),
        ("fal/muse-image-2", json!({ "size": "2560x1792", "images": { "init": 10 } }), 0.01),
        // "$0.04 (low) or $0.06 (medium) per image for 1K, and $0.06 (low) or $0.08 (medium) per image
        // for 2K, plus $0.01 per input image."
        ("fal/grok-imagine-image-2.0", json!({}), 0.06),
        ("fal/grok-imagine-image-2.0", json!({ "quality": "low" }), 0.04),
        ("fal/grok-imagine-image-2.0", json!({ "resolution": "2K", "quality": "low" }), 0.06),
        ("fal/grok-imagine-image-2.0", json!({ "resolution": "2K", "images": { "init": 5 } }), 0.08 + 0.05),
        // "$0.05 per output image for 1K and $0.07 … for 2K in addition to $0.01 per input image."
        ("fal/grok-imagine-image-quality", json!({}), 0.05),
        ("fal/grok-imagine-image-quality", json!({ "resolution": "2K", "images": { "init": 3 } }), 0.07 + 0.03),
        // "$0.04 per generated image at 1K resolution, and $0.075 … at 2K resolution."
        ("fal/qwen-image-3", json!({ "images": { "init": 1 } }), 0.04),
        ("fal/qwen-image-3", json!({ "size": "1024x1024" }), 0.04),
        ("fal/qwen-image-3", json!({ "size": "1280x1024" }), 0.075),
        ("fal/wan-2.7-image", json!({ "size": "2048x2048" }), 0.03),
        ("fal/wan-2.7-image-pro", json!({ "images": { "init": 4 } }), 0.075),
        // "$0.063 per image at 2K, $0.094 at 4K …, plus $0.003 per reference image".
        ("fal/kling-image-v4", json!({}), 0.063),
        ("fal/kling-image-v4", json!({ "resolution": "4K", "images": { "init": 10 } }), 0.094 + 0.03),
        ("fal/kling-image-v3", json!({ "resolution": "2K", "images": { "init": 1 } }), 0.028),
        // "$0.028 per image for 1K/2K, price will be double for 4K".
        ("fal/kling-image-o3", json!({ "resolution": "2K" }), 0.028),
        ("fal/kling-image-o3", json!({ "resolution": "4K", "images": { "init": 10 } }), 0.056),
        // "A 1024 × 1024 output uses 1,024 image tokens" at $34 per million, "1,024 input image
        // tokens" at $8; Flash's are $10 and $2.50.
        ("fal/mai-image-2.7", json!({}), 0.034816 + 0.0005),
        ("fal/mai-image-2.7", json!({ "size": "2048x2048" }), 4.0 * 0.034816 + 0.0005),
        ("fal/mai-image-2.7", json!({ "images": { "init": 1 } }), 0.043008 + 0.0005),
        ("fal/mai-image-2.7-flash", json!({}), 0.01024 + 0.0002),
        ("fal/mai-image-2.7-flash", json!({ "size": "2048x2048", "images": { "init": 5 } }), 4.0 * 0.01024 + 0.0002 + 5.0 * 0.00256),
        // MiniMax's own example totals, at MiniMax's own rates.
        ("fal/minimax-h3-image", json!({}), 0.02333),
        ("fal/minimax-h3-image", json!({ "size": "1024x1024" }), 0.02179),
        ("fal/minimax-h3-image", json!({ "size": "4096x4096" }), 0.06879),
        ("fal/minimax-h3-image", json!({ "images": { "init": 1 } }), 0.02658),
        // MiniMax's examples stop at three images. Each past them is charged the dearest step between
        // two of its examples: from one image to three at 2K, $0.0076; on Highspeed, the first at 1K, $0.01.
        ("fal/minimax-h3-image", json!({ "images": { "init": 3 } }), 0.04177),
        ("fal/minimax-h3-image", json!({ "images": { "init": 4 } }), 0.04177 + 0.0076),
        ("fal/minimax-h3-image", json!({ "size": "4096x4096", "images": { "init": 16 } }), 0.07914 + 13.0 * 0.0076),
        ("fal/minimax-h3-image-highspeed", json!({ "images": { "init": 16 } }), 0.06069 + 13.0 * 0.01),
        ("fal/minimax-h3-image-highspeed", json!({}), 0.03622),
        ("fal/minimax-h3-image-highspeed", json!({ "size": "1024x1024", "images": { "init": 1 } }), 0.04525),
        ("fal/minimax-h3-image-highspeed", json!({ "size": "4096x4096" }), 0.13001),
        // "$0.03 at 1K and $0.06 above 1K per output image. Each reference image adds $0.02 at 1K and
        // $0.07 above 1K. High reasoning adds $0.02. Ultra reasoning adds $0.20, always bills the
        // output at $0.06, and charges $0.07 for each of the first four reference images and $0.02
        // for each one after that, at any size."
        ("fal/krea-3", json!({}), 0.06),
        ("fal/krea-3", json!({ "size": "1024x1024", "extra": { "reasoning_level": "high" } }), 0.05),
        ("fal/krea-3", json!({ "size": "1024x1024", "images": { "init": 2 } }), 0.03 + 0.04),
        ("fal/krea-3", json!({ "images": { "init": 8 }, "extra": { "reasoning_level": "high" } }), 0.06 + 0.56 + 0.02),
        ("fal/krea-3", json!({ "size": "1024x1024", "images": { "init": 6 }, "extra": { "reasoning_level": "ultra" } }), 0.06 + 0.20 + 0.28 + 0.04),
        // "$0.060 (text-to-image) or $0.065 (using image_style_references)", and its smaller two.
        ("fal/krea-2-large", json!({}), 0.060),
        ("fal/krea-2-large", json!({ "images": { "style": 10 } }), 0.065),
        ("fal/krea-2-medium", json!({ "images": { "style": 1 } }), 0.035),
        ("fal/krea-2-medium-turbo", json!({}), 0.015),
        ("fal/krea-2-medium-turbo", json!({ "images": { "style": 1 } }), 0.0175),
        // "Each edit costs $0.042, plus $0.003 per reference or source image."
        ("fal/luma-uni-1", json!({ "images": { "reference": 9 } }), 0.042),
        ("fal/luma-uni-1", json!({ "images": { "init": 1 } }), 0.045),
        ("fal/luma-uni-1-max", json!({ "images": { "init": 1, "reference": 8 } }), 0.102 + 0.027),
        ("fal/hunyuan-image-3", json!({}), 0.09),
        ("fal/hunyuan-image-3", json!({ "size": "2000x2000", "images": { "init": 3 } }), 0.36),
        ("fal/vidu-q2-image", json!({ "images": { "reference": 3 } }), 0.10),
        // "$0.02 per megapixel (rounded up to the nearest megapixel)".
        ("fal/qwen-image-2512", json!({}), 0.02),
        ("fal/qwen-image-2512", json!({ "size": "1024x1024" }), 0.02),
        ("fal/qwen-image-2512", json!({ "size": "1040x1024" }), 0.04),
        ("fal/qwen-image-2512", json!({ "size": "2048x2048" }), 0.08),
        ("fal/qwen-image-edit-2511", json!({ "size": "2000x1000", "images": { "init": 1 } }), 0.06),
        // "| megapixel | $0.005 |", $0.01 inside a mask, and expansion "(adds $0.0025 per request)".
        ("fal/z-image-turbo", json!({}), 0.005),
        ("fal/z-image-turbo", json!({ "size": "2000x2000", "extra": { "enable_prompt_expansion": true } }), 0.0225),
        ("fal/z-image-turbo", json!({ "images": { "init": 1, "mask": 1 } }), 0.01),
        ("fal/z-image-turbo", json!({ "images": { "init": 1 }, "region": { "x": 0, "y": 0, "w": 9, "h": 9 } }), 0.01),
        ("fal/hidream-o1-image", json!({ "size": "2000x1000" }), 0.02),
        ("fal/hidream-o1-image", json!({ "images": { "init": 1 } }), 0.041943),
        ("fal/hidream-o1-image-dev", json!({ "images": { "init": 1 } }), 0.0209715),
        ("fal/ernie-image", json!({ "size": "2000x2000" }), 0.12),
        ("fal/ernie-image-turbo", json!({}), 0.01),
        // "Webpage: $0.549 at 1K", "Ecommerce, short: $0.235", "medium: $0.470", "long: $0.784", and
        // "Each reference image adds $0.003".
        ("fal/kling-image-v4-long", json!({}), 0.549),
        ("fal/kling-image-v4-long", json!({ "images": { "style": 1, "subject": 1 } }), 0.549 + 0.006),
        ("fal/kling-image-v4-long", json!({ "images": { "init": 1 } }), 0.470 + 0.003),
        ("fal/kling-image-v4-long", json!({ "images": { "init": 3 }, "extra": { "length": "long" } }), 0.784 + 0.009),
        ("fal/kling-image-v4-long", json!({ "images": { "init": 2 }, "extra": { "length": "short" } }), 0.235 + 0.006),
        // "$0.13 for low, $0.16 for medium, and $0.20 for high quality. With reference images, high
        // quality costs $0.32 per SVG".
        ("fal/ideogram-vector", json!({}), 0.16),
        ("fal/ideogram-vector", json!({ "quality": "low", "images": { "init": 5 } }), 0.13),
        ("fal/ideogram-vector", json!({ "quality": "high" }), 0.20),
        ("fal/ideogram-vector", json!({ "quality": "high", "images": { "init": 1 } }), 0.32),
        ("fal/ideogram-vectorize", json!({ "extra": { "mode": "simple" } }), 0.10),
        ("fal/krea-2-turbo", json!({ "size": "2000x1000" }), 0.016),
        ("fal/krea-2-turbo", json!({ "size": "2000x1000", "images": { "style": 3 } }), 0.02),
        ("fal/z-image-base", json!({ "size": "2000x2000" }), 0.04),
        ("fal/nano-banana-3-upscale", json!({ "images": { "init": 1 } }), token(1680.0, 1.0) - 0.0018175),
        ("fal/nano-banana-3-upscale", json!({ "resolution": "4K", "images": { "init": 1 } }), token(3780.0, 1.0) - 0.0018175),
        ("fal/nano-banana-3-segment", json!({}), token(1680.0, 1.0)),
        // "$0.08 per started 24 megapixels of output for every precision model"; "per started 8
        // megapixels of output with Wonder 4, Wonder 3.5, or Wonder 3"; "per started 2 megapixels of
        // output with Bloom 2, Bloom, or Bloom Realism". 2K is 4 megapixels and 4K 16.
        ("fal/topaz-upscale-precision", json!({ "resolution": "4K" }), 0.08),
        ("fal/topaz-upscale-generative", json!({}), 0.08),
        ("fal/topaz-upscale-generative", json!({ "resolution": "4K" }), 0.16),
        ("fal/topaz-upscale-creative", json!({}), 0.16),
        ("fal/topaz-upscale-creative", json!({ "resolution": "4K" }), 0.64),
        ("fal/topaz-upscale-transparent", json!({}), 0.08),
        ("fal/ideogram-object-removal", json!({ "images": { "init": 1, "mask": 1 } }), 0.03),
        ("fal/ideogram-remove-background", json!({}), 0.01),
        // "$0.03 with TURBO, $0.06 with BALANCED, and $0.09 with QUALITY."
        ("fal/ideogram-replace-background", json!({}), 0.06),
        ("fal/ideogram-replace-background", json!({ "quality": "turbo" }), 0.03),
        ("fal/ideogram-replace-background", json!({ "quality": "quality" }), 0.09),
        ("fal/pixelcut-remove-background", json!({}), 0.016),
        ("fal/pixelcut-expand", json!({}), 0.02),
        ("fal/google-virtual-try-on", json!({}), 0.075),
    ] {
        let got = fal_resold_price(&reg, id, &fields);
        // A token price is rounded up to the next hundredth of a cent on the row.
        assert!(got >= usd - 1e-9 && got <= usd + 0.0012, "{id} {fields}: {got} is not fal's {usd}");
    }
}

/// GPT Image on fal, by size and quality: the table on each model page, for
/// "one image at common sizes" before the prompt, and "Each reference image
/// is billed as image input": "about $0.008" up to 1024×1024 and "about
/// $0.012" at 3840×2160, which is what a row whose quote can't see the image
/// charges for each. An edit that names no size is made, and priced, at a
/// megapixel, where a square is the dearest shape.
/// @see <https://fal.ai/models/openai/gpt-image-2.6/sunburst/edit> (2026-12-23)
/// @see <https://fal.ai/models/openai/gpt-image-2.5/sunburst/text-to-image> (2026-12-23)
/// @see <https://fal.ai/models/openai/gpt-image-2> (2026-12-23)
#[test]
fn gpt_image_on_fal_costs_what_fals_tables_say() {
    use serde_json::json;
    /// (size, the price at each of the row's qualities, lowest first)
    type Table = &'static [(&'static str, &'static [f64])];
    const V26: Table = &[
        ("1024x768", &[0.01689, 0.02979, 0.03612, 0.06420, 0.14445]),
        ("1024x1024", &[0.02469, 0.04347, 0.05268, 0.09366, 0.21072]),
        ("1536x1536", &[0.03516, 0.06216, 0.07533, 0.13392, 0.30132]),
        ("2048x2048", &[0.05001, 0.08832, 0.10704, 0.19029, 0.42816]),
        ("2880x2880", &[0.08304, 0.14682, 0.17790, 0.31626, 0.71157]),
        ("1024x1536", &[0.01992, 0.03396, 0.04116, 0.07377, 0.16464]),
        ("1920x1072", &[0.01851, 0.03138, 0.03945, 0.07014, 0.15780]),
        ("2560x1440", &[0.02583, 0.04731, 0.05529, 0.09828, 0.22110]),
        ("3840x2160", &[0.04674, 0.08565, 0.10008, 0.17790, 0.40026]),
    ];
    const V25: Table = &[
        ("1024x768", &[0.00402, 0.00903, 0.03612, 0.06420, 0.14445]),
        ("1024x1024", &[0.00588, 0.01317, 0.05268, 0.09366, 0.21072]),
        ("1024x1536", &[0.00474, 0.01029, 0.04116, 0.07377, 0.16464]),
        ("1920x1072", &[0.00441, 0.00951, 0.03945, 0.07014, 0.15780]),
        ("2560x1440", &[0.00615, 0.01434, 0.05529, 0.09828, 0.22110]),
        ("3840x2160", &[0.01113, 0.02595, 0.10008, 0.17790, 0.40026]),
    ];
    // Rounded to a tenth of a cent on the page, which prices 1920 x 1080 (generated as 1920 x 1072).
    const V2: Table = &[
        ("1024x768", &[0.005, 0.037, 0.145]),
        ("1024x1024", &[0.006, 0.053, 0.211]),
        ("1024x1536", &[0.005, 0.042, 0.165]),
        ("1920x1072", &[0.005, 0.040, 0.158]),
        ("2560x1440", &[0.007, 0.056, 0.222]),
        ("3840x2160", &[0.012, 0.101, 0.401]),
    ];
    let reg = registry();
    let mut wrong = Vec::new();
    for (id, table) in [
        ("fal/gpt-image-2.6-sunburst", V26),
        ("fal/gpt-image-2.6-flare", V26),
        ("fal/gpt-image-2.5-sunburst", V25),
        ("fal/gpt-image-2.5-flare", V25),
        ("fal/gpt-image-2", V2),
    ] {
        let qualities = enum_values(&reg, id, "quality");
        let sizes = match reg.get(id).unwrap_or_else(|| panic!("{id} missing")).params.get("size") {
            Some(ParamSpec::Size(litegen::capabilities::schema::SizeSpec::Enum(e))) => e.values.clone(),
            other => panic!("{id} size: {other:?}"),
        };
        let mut priced = 0;
        for (size, prices) in table {
            let (w, h) = size.split_once('x').unwrap();
            // A portrait has its landscape's pixels and shape: OpenAI's own table prices "1536 ×
            // 1024 or 1024 × 1536" as one.
            for size in std::collections::BTreeSet::from([size.to_string(), format!("{h}x{w}")]) {
                priced += 1;
                for (quality, usd) in qualities.iter().zip(*prices) {
                    let got = fal_resold_price(&reg, id, &json!({ "size": size, "quality": quality }));
                    if got < usd - 1e-9 || got > usd * 1.03 + 0.0003 {
                        wrong.push(format!("{id} {size} {quality}: {got:.5}, fal's table says {usd}"));
                    }
                }
            }
        }
        assert_eq!(sizes.len(), priced, "{id}: only the sizes fal prices");
        let square = fal_resold_price(&reg, id, &json!({ "size": "1024x1024" }));
        let one = fal_resold_price(&reg, id, &json!({ "images": { "init": 1 } }));
        let all = fal_resold_price(&reg, id, &json!({ "images": { "init": 16, "mask": 1 } }));
        assert!((one - (square + 0.012)).abs() < 1e-9 && (all - (square + 16.0 * 0.012)).abs() < 1e-9, "{id}: {one} and {all} on {square}");
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// One request to a fal row: its name, its prompt, and the one field it sets.
type FalCase = (String, String, Option<(String, serde_json::Value)>);

/// fal's input schema for each endpoint in the drift check's `kind`
/// snapshots (`carried-image`), which the weekly run reads again.
fn fal_schemas(kind: &str) -> std::collections::BTreeMap<String, serde_json::Value> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/model-drift/snapshots/fal");
    let mut schemas = std::collections::BTreeMap::new();
    for file in std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(kind))) {
        let text = std::fs::read_to_string(&file).unwrap();
        for section in text.split("## ").filter(|s| !s.trim().is_empty()) {
            let (heading, json) = section.split_once('\n').unwrap();
            let endpoint = heading.split(" — ").next().unwrap().to_string();
            let requests: serde_json::Value = serde_json::from_str(json).unwrap_or_else(|e| panic!("{endpoint} in {}: {e}", file.display()));
            let schema = requests.as_object().and_then(|o| o.values().next()).unwrap_or_else(|| panic!("{endpoint} has no request schema")).clone();
            schemas.insert(endpoint, schema);
        }
    }
    schemas
}

/// fal's image rows promise only what its endpoints take, and the adapter
/// spells it as they do. Every request a row lets through validation and the
/// preflight is sent to a mock fal, and its body checked against the input
/// schema of the endpoint it went to, as the drift snapshots hold it: field
/// names, types, enums, bounds, list lengths and required fields. For each
/// choice of images (one of each, and the most of each) that is the defaults,
/// no prompt, the longest prompt, and each value of each param and extra. When
/// fal narrows a schema, the weekly run's new snapshot fails this here.
#[tokio::test]
async fn every_request_a_fal_image_row_takes_fits_its_endpoints_schema() {
    use base64::Engine;
    use litegen::api::middleware::validator::{image_extras, image_roles, validate_image};
    use litegen::capabilities::{ModelTask, RefProviderFormat, SegmentationPromptType};
    use litegen::providers::image::fal::FalProvider;
    use litegen::providers::{ImageProvider, ProviderError, ProviderInstanceConfig, SegmentationInput};
    use litegen::proxy::materializer::{MaterializedRef, MaterializedRefForm, MaterializedRequest};
    use serde_json::{json, Value};
    use std::sync::{Arc, Mutex};
    use wiremock::{matchers::any, Mock, MockServer, ResponseTemplate};

    // Every call is answered 503, so nothing waits on a job: what was asked is what matters.
    let server = MockServer::builder().disable_request_recording().start().await;
    let last: Arc<Mutex<Option<(String, Value)>>> = Arc::default();
    let seen = last.clone();
    Mock::given(any())
        .respond_with(move |r: &wiremock::Request| {
            *seen.lock().unwrap() = Some((r.url.path().trim_start_matches('/').to_string(), serde_json::from_slice(&r.body).unwrap()));
            ResponseTemplate::new(503).set_body_json(json!({ "detail": "conformance" }))
        })
        .mount(&server)
        .await;
    let mut fal = FalProvider::new();
    fal.configure(ProviderInstanceConfig { api_key: "conformance-key".into(), api_base: Some(server.uri()), ..Default::default() });
    // An image too busy to compress, so a `data:` URI of it is as long as a real one's.
    let mut png = Vec::new();
    let noise =
        image::RgbImage::from_fn(64, 64, |x, y| image::Rgb([x * 73 + y * 151, x * y * 31 + 7, x * 199 + y * 83].map(|v| ((v % 1009).pow(2) % 251) as u8)));
    noise.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let b64 = base64::engine::general_purpose::STANDARD.encode(&png);

    let schemas = fal_schemas("carried-image");
    let reg = registry();
    let rows: Vec<_> = reg.for_provider("fal").filter(|m| m.media_type == MediaType::Image).collect();
    let (mut wrong, mut reached, mut sent) = (std::collections::BTreeMap::new(), std::collections::BTreeSet::new(), 0usize);
    let mut check = |name: String, outcome: String| {
        let Some((endpoint, body)) = last.lock().unwrap().take() else { return drop(wrong.insert(name, format!("not sent: {outcome}"))) };
        sent += 1;
        match schemas.get(&endpoint).map(|schema| misfit(schema, &body)) {
            None => drop(wrong.insert(endpoint.clone(), "no schema in the drift snapshots".to_string())),
            Some(Some(why)) => drop(wrong.insert(name, format!("{endpoint}: {why}"))),
            Some(None) => {}
        }
        reached.insert(endpoint);
    };
    for m in &rows {
        if m.task == ModelTask::Segment {
            let Some(ParamSpec::SegmentationPrompts(takes)) = m.params.get("prompts") else { panic!("{} takes no prompts", m.id) };
            let (point, area) = (json!({ "type": "point", "x": 9, "y": 9, "label": 0 }), json!({ "type": "box", "x": 0, "y": 0, "w": 32, "h": 32 }));
            for (kind, prompts) in
                [(SegmentationPromptType::Text, json!([{ "type": "text", "text": "a visor" }])), (SegmentationPromptType::Box, json!([area, point]))]
            {
                if takes.types.contains(&kind) {
                    let prompts = serde_json::from_value(prompts).unwrap();
                    let input = SegmentationInput {
                        image: png.clone().into(),
                        content_type: "image/png".into(),
                        width: 64,
                        height: 64,
                        prompts,
                        max_masks: takes.max_masks,
                    };
                    let out = fal.segment(m, &input).await;
                    check(format!("{} with a {kind:?} prompt", m.id), format!("{:?}", out.err()));
                }
            }
            continue;
        }
        let mut roles: Vec<(&str, u32)> = m.ref_inputs.as_ref().map(|r| r.roles.iter().map(|(k, s)| (k.as_str(), s.max_count)).collect()).unwrap_or_default();
        roles.sort();
        let mut choices: Vec<Vec<&str>> = Vec::new();
        for mask in 0u32..(1 << roles.len()) {
            let picked: Vec<(&str, u32)> = roles.iter().enumerate().filter(|(i, _)| mask & (1 << i) != 0).map(|(_, r)| *r).collect();
            choices.push(picked.iter().map(|(role, _)| *role).collect());
            if picked.iter().any(|(_, most)| *most > 1) {
                choices.push(picked.iter().flat_map(|(role, most)| std::iter::repeat_n(*role, *most as usize)).collect());
            }
        }
        let prompt = if m.prompt.max_length == Some(0) { "" } else { "a lighthouse" };
        let mut cases: Vec<FalCase> = vec![("defaults".into(), prompt.into(), None), ("no prompt".into(), String::new(), None)];
        if let Some(n) = m.prompt.max_length {
            cases.push((format!("{n} characters"), "a".repeat(n), None));
        }
        let extras = m.extra_params.iter().map(|(k, spec)| (format!("extra.{k}"), spec));
        for (name, spec) in m.params.iter().map(|(k, s)| (k.clone(), s)).chain(extras) {
            let layout = || json!([{ "kind": "object", "prompt": "a red fox", "box": { "x": 0.1, "y": 0.1, "w": 0.5, "h": 0.5 } }]);
            let values = if let ParamSpec::Layout(_) = spec {
                vec![layout()]
            } else {
                image_sweep_values(spec).unwrap_or_else(|| panic!("{}: say how a request sets {name}", m.id))
            };
            cases.extend(values.into_iter().map(|v| (format!("{name}={v}"), prompt.to_string(), Some((name.clone(), v)))));
        }
        for images in &choices {
            for (case, prompt, field) in &cases {
                let mut body = json!({
                    "model": m.id, "prompt": prompt, "strict": true,
                    "reference_images": images.iter().map(|role| json!({ "type": "base64", "value": b64, "role": role })).collect::<Vec<_>>(),
                });
                match field.as_ref().map(|(name, v)| (name.strip_prefix("extra."), name, v)) {
                    Some((Some(key), _, v)) => body["extra"][key] = v.clone(),
                    Some((None, name, v)) => body[name.as_str()] = v.clone(),
                    None => {}
                }
                // What validation or the preflight refuses is never sent.
                let Ok(valid) = validate_image(m, serde_json::from_value(body).unwrap()) else { continue };
                let r = valid.request;
                let (extras, roles) = (image_extras(m, &r), image_roles(m, &r));
                match fal.preflight(m, &r.base, &extras, &roles) {
                    Ok(()) => {}
                    Err(ProviderError::InvalidRequest(_)) => continue,
                    Err(e) => panic!("{}: {e:?}", m.id),
                }
                // Each image as the materializer hands it over, and the mask litegen draws from a region.
                let by_url = matches!(m.ref_inputs.as_ref().map(|r| &r.provider_format), Some(RefProviderFormat::Url));
                let form =
                    |i: usize| if by_url { MaterializedRefForm::Url(format!("https://cdn.example/{i}.png")) } else { MaterializedRefForm::Base64(b64.clone()) };
                let mut refs: Vec<MaterializedRef> = r
                    .base
                    .reference_images
                    .iter()
                    .enumerate()
                    .map(|(i, image)| MaterializedRef { role: image.role.clone().unwrap(), form: form(i), time_s: None })
                    .collect();
                if roles.contains(&"mask") && !refs.iter().any(|r| r.role == "mask") {
                    refs.push(MaterializedRef { role: "mask".into(), form: form(refs.len()), time_s: None });
                }
                let out = fal.generate(m, &r.base, &extras, &MaterializedRequest { refs }).await;
                check(
                    format!("{} with {}, {case}", m.id, if images.is_empty() { "no image".to_string() } else { images.join("+") }),
                    format!("{:?}", out.err()),
                );
            }
        }
    }
    let unread: Vec<&String> = schemas.keys().filter(|e| !reached.contains(*e)).collect();
    assert!(unread.is_empty(), "mapped in fal.mjs, but no request reaches them: {unread:?}");
    assert!(sent > 3000, "{sent} requests over {} rows", rows.len());
    assert!(
        wrong.is_empty(),
        "{} of {sent} requests don't fit:\n{}",
        wrong.len(),
        wrong.iter().take(60).map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join("\n")
    );
}

// ─── fal: the video models it resells from other vendors, read 2026-12-23 ───
//
// 61 rows, each a fal route beside the vendor's own (the hub-route policy, 2026-11-04). The numbers below are fal's:
// the input schema of each row's endpoints, `https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=<path>`, and the
// price text of their pages, `https://fal.ai/models/<path>/llms.txt`, all read on 2026-12-23.

/// What a resold fal video row offers, as fal documents it.
struct FalVideo {
    id: &'static str,
    /// The endpoint its `docs_url` names.
    docs: &'static str,
    /// The shortest, longest and default clip, in seconds; `None` for a model that takes no length.
    seconds: Option<(f64, f64, f64)>,
    /// The only lengths, where fal lists a few.
    only: &'static [f64],
    /// The resolutions and the default one; empty for a model that takes none.
    resolutions: &'static [&'static str],
    resolution: &'static str,
    /// The ratios every endpoint that takes one takes; empty for a model that takes none.
    ratios: &'static [&'static str],
    /// The most first frames, last frames and reference images a request sends.
    images: (u32, u32, u32),
    /// It works on a clip, beside which it takes images. (One that takes none is an operation too.)
    on_a_clip: bool,
    /// The audio switch's default; `Some(None)` for one fal gives none for, `None` for no switch.
    audio: Option<Option<bool>>,
    seed: bool,
    negative_prompt: bool,
    /// The prompt: whether every mode needs one, whether text-to-video does, and its longest.
    prompt: (bool, bool, Option<usize>),
    extras: &'static [&'static str],
}

const R_WIDE: &[&str] = &["21:9", "16:9", "4:3", "1:1", "3:4", "9:16"];
const R_KLING: &[&str] = &["16:9", "9:16", "1:1", "4:3", "3:4", "21:9"];
const R_THREE: &[&str] = &["16:9", "9:16", "1:1"];
const R_TWO: &[&str] = &["16:9", "9:16"];
const R_FIVE: &[&str] = &["16:9", "4:3", "1:1", "3:4", "9:16"];
const R_VIDU: &[&str] = &["16:9", "9:16", "4:3", "3:4", "1:1"];
const R_PIXVERSE: &[&str] = &["16:9", "4:3", "1:1", "3:4", "9:16", "2:3", "3:2", "21:9"];
const R_GROK: &[&str] = &["16:9", "4:3", "3:2", "1:1", "2:3", "3:4", "9:16", "21:9", "5:2"];
const T_VEO: &[&str] = &["720p", "1080p", "4k"];
const T_OMNI: &[&str] = &["360p", "720p", "1080p", "4k"];
const T_SD: &[&str] = &["480p", "720p", "1080p"];
const T_LOW: &[&str] = &["360p", "540p", "720p", "1080p"];
const NEEDED: (bool, bool, Option<usize>) = (true, false, None);
const FOR_TEXT: (bool, bool, Option<usize>) = (false, true, None);

/// A row with nothing set: each entry below names what its vendor has.
const FAL_VIDEO: FalVideo = FalVideo {
    id: "",
    docs: "",
    seconds: None,
    only: &[],
    resolutions: &[],
    resolution: "",
    ratios: &[],
    images: (1, 0, 0),
    on_a_clip: false,
    audio: None,
    seed: false,
    negative_prompt: false,
    prompt: NEEDED,
    extras: &[],
};
const SEEDANCE_ROW: FalVideo = FalVideo { resolution: "720p", ratios: R_WIDE, audio: Some(Some(true)), extras: &["bitrate_mode", "codec"], ..FAL_VIDEO };
const KLING_ROW: FalVideo = FalVideo { seconds: Some((3.0, 15.0, 5.0)), ratios: R_THREE, images: (1, 1, 0), prompt: (true, false, Some(2500)), ..FAL_VIDEO };
const VEO_ROW: FalVideo = FalVideo {
    seconds: Some((4.0, 8.0, 8.0)),
    only: &[4.0, 6.0, 8.0],
    resolutions: T_VEO,
    resolution: "720p",
    ratios: R_TWO,
    images: (1, 1, 3),
    audio: Some(Some(true)),
    seed: true,
    negative_prompt: true,
    prompt: (true, false, Some(20000)),
    extras: &["safety_tolerance", "auto_fix"],
    ..FAL_VIDEO
};
const VEO_EXTEND: FalVideo = FalVideo { seconds: Some((7.0, 7.0, 7.0)), only: &[], resolutions: &["720p"], images: (0, 0, 0), ..VEO_ROW };
const OMNI_ROW: FalVideo =
    FalVideo { resolutions: T_OMNI, resolution: "720p", ratios: R_TWO, images: (1, 1, 0), prompt: (true, false, Some(20000)), ..FAL_VIDEO };
/// An edit as long as its clip, which takes nothing else unless it says so.
const CLIP_ROW: FalVideo = FalVideo { images: (0, 0, 0), on_a_clip: true, ..FAL_VIDEO };
const KLING_EDIT: FalVideo = FalVideo { images: (0, 0, 4), prompt: (true, false, Some(2500)), extras: &["keep_audio"], ..CLIP_ROW };
const OMNI_EDIT: FalVideo = FalVideo { resolutions: T_OMNI, resolution: "720p", prompt: (true, false, Some(20000)), ..CLIP_ROW };
const HAPPYWAN_EDIT: FalVideo = FalVideo { seconds: None, ratios: &[], images: (0, 0, 50), on_a_clip: true, ..HAPPYWAN_ROW };
const HAPPYWAN_EXTEND: FalVideo = FalVideo { ratios: &[], images: (0, 0, 0), ..HAPPYWAN_ROW };
const MUSE_ON_A_CLIP: FalVideo =
    FalVideo { seconds: Some((4.0, 30.0, 5.0)), ratios: R_KLING, images: (0, 0, 20), prompt: (true, false, Some(32000)), ..CLIP_ROW };
const HAPPYWAN_ROW: FalVideo = FalVideo {
    seconds: Some((2.0, 45.0, 5.0)),
    resolutions: T_SD,
    resolution: "1080p",
    ratios: R_WIDE,
    images: (1, 1, 50),
    audio: Some(Some(true)),
    prompt: (true, false, Some(25000)),
    ..FAL_VIDEO
};
const WAN3_ROW: FalVideo = FalVideo {
    seconds: Some((2.0, 30.0, 5.0)),
    resolutions: T_SD,
    resolution: "1080p",
    ratios: R_FIVE,
    images: (1, 1, 10),
    audio: Some(Some(true)),
    seed: true,
    prompt: (false, true, Some(20000)),
    extras: &["enable_prompt_expansion", "enable_thinking"],
    ..FAL_VIDEO
};
const H3_ROW: FalVideo =
    FalVideo { ratios: R_WIDE, images: (1, 1, 9), seed: true, prompt: (true, false, Some(50000)), extras: &["prompt_expansion_mode"], ..FAL_VIDEO };
const H3_MAX_ROW: FalVideo =
    FalVideo { seconds: Some((0.92, 15.0, 5.0)), resolutions: &["480P", "768P", "1080P"], resolution: "768P", audio: Some(Some(true)), ..H3_ROW };
const HAILUO_ROW: FalVideo = FalVideo { prompt: (true, false, Some(2000)), extras: &["prompt_optimizer"], ..FAL_VIDEO };
const PIXVERSE_ROW: FalVideo = FalVideo {
    seconds: Some((1.0, 15.0, 5.0)),
    resolutions: T_LOW,
    resolution: "720p",
    ratios: R_PIXVERSE,
    audio: Some(Some(false)),
    seed: true,
    negative_prompt: true,
    prompt: (true, false, Some(2048)),
    extras: &["style", "thinking_type", "generate_multi_clip_switch"],
    ..FAL_VIDEO
};
const VIDU_ROW: FalVideo = FalVideo {
    seconds: Some((1.0, 16.0, 5.0)),
    resolutions: T_LOW,
    resolution: "720p",
    ratios: R_VIDU,
    audio: Some(Some(true)),
    seed: true,
    prompt: (false, true, Some(2000)),
    ..FAL_VIDEO
};
const GROK_ROW: FalVideo = FalVideo {
    seconds: Some((1.0, 15.0, 6.0)),
    resolutions: T_SD,
    resolution: "720p",
    ratios: R_GROK,
    audio: Some(Some(true)),
    prompt: (true, false, Some(4096)),
    ..FAL_VIDEO
};

const FAL_RESOLD_VIDEO: &[FalVideo] = &[
    FalVideo {
        id: "fal/seedance-2.6",
        docs: "bytedance/seedance-2.6/text-to-video",
        seconds: Some((4.0, 30.0, 5.0)),
        resolutions: T_VEO,
        images: (1, 1, 30),
        prompt: FOR_TEXT,
        ..SEEDANCE_ROW
    },
    FalVideo {
        id: "fal/seedance-2.6-flash",
        docs: "bytedance/seedance-2.6/flash/text-to-video",
        seconds: Some((4.0, 30.0, 5.0)),
        resolutions: &["720p", "1080p"],
        images: (1, 1, 10),
        prompt: FOR_TEXT,
        ..SEEDANCE_ROW
    },
    FalVideo {
        id: "fal/seedance-2.5",
        docs: "bytedance/seedance-2.5/text-to-video",
        seconds: Some((4.0, 30.0, 5.0)),
        resolutions: &["480p", "720p", "1080p", "4k"],
        images: (1, 1, 30),
        prompt: FOR_TEXT,
        ..SEEDANCE_ROW
    },
    FalVideo {
        id: "fal/seedance-2.5-flash",
        docs: "bytedance/seedance-2.5/flash/text-to-video",
        seconds: Some((4.0, 30.0, 5.0)),
        resolutions: &["480p", "720p"],
        images: (1, 1, 10),
        prompt: FOR_TEXT,
        ..SEEDANCE_ROW
    },
    FalVideo {
        id: "fal/seedance-2.0",
        docs: "bytedance/seedance-2.0/text-to-video",
        seconds: Some((4.0, 15.0, 5.0)),
        resolutions: &["480p", "720p", "1080p", "4k"],
        images: (1, 1, 9),
        ..SEEDANCE_ROW
    },
    FalVideo {
        id: "fal/seedance-2.0-fast",
        docs: "bytedance/seedance-2.0/fast/text-to-video",
        seconds: Some((4.0, 15.0, 5.0)),
        resolutions: &["480p", "720p"],
        images: (1, 1, 9),
        ..SEEDANCE_ROW
    },
    FalVideo {
        id: "fal/seedance-2.0-mini",
        docs: "bytedance/seedance-2.0/mini/text-to-video",
        seconds: Some((4.0, 15.0, 5.0)),
        resolutions: &["480p", "720p"],
        images: (1, 1, 9),
        extras: &["codec"],
        ..SEEDANCE_ROW
    },
    FalVideo {
        id: "fal/kling-video-v4.5-preview",
        docs: "kling/v4.5-preview/text-to-video",
        seconds: Some((3.0, 45.0, 10.0)),
        resolutions: &["480p", "1080p"],
        resolution: "1080p",
        ratios: R_KLING,
        images: (1, 1, 9),
        prompt: (false, true, Some(22000)),
        ..FAL_VIDEO
    },
    FalVideo {
        id: "fal/kling-video-v4",
        docs: "kling/v4/text-to-video",
        seconds: Some((3.0, 30.0, 5.0)),
        resolutions: T_VEO,
        resolution: "1080p",
        ratios: R_KLING,
        images: (1, 1, 10),
        prompt: (false, true, Some(26000)),
        extras: &["hdr"],
        ..FAL_VIDEO
    },
    FalVideo {
        id: "fal/kling-video-v4-flash",
        docs: "kling/v4/flash/text-to-video",
        seconds: Some((3.0, 20.0, 5.0)),
        resolutions: &["720p"],
        resolution: "720p",
        ratios: R_KLING,
        images: (1, 0, 10),
        prompt: (false, true, Some(26000)),
        ..FAL_VIDEO
    },
    FalVideo {
        id: "fal/kling-video-v3-standard",
        docs: "fal-ai/kling-video/v3/standard/text-to-video",
        audio: Some(Some(true)),
        negative_prompt: true,
        extras: &["cfg_scale", "shot_type"],
        ..KLING_ROW
    },
    FalVideo {
        id: "fal/kling-video-v3-pro",
        docs: "fal-ai/kling-video/v3/pro/text-to-video",
        audio: Some(Some(true)),
        negative_prompt: true,
        extras: &["cfg_scale", "shot_type"],
        ..KLING_ROW
    },
    FalVideo {
        id: "fal/kling-video-v3-4k",
        docs: "fal-ai/kling-video/v3/4k/text-to-video",
        audio: Some(Some(true)),
        negative_prompt: true,
        extras: &["cfg_scale", "shot_type"],
        ..KLING_ROW
    },
    FalVideo {
        id: "fal/kling-video-v3-turbo-standard",
        docs: "fal-ai/kling-video/v3/turbo/standard/text-to-video",
        images: (1, 0, 0),
        prompt: (false, true, Some(3072)),
        ..KLING_ROW
    },
    FalVideo {
        id: "fal/kling-video-v3-turbo-pro",
        docs: "fal-ai/kling-video/v3/turbo/pro/text-to-video",
        images: (1, 0, 0),
        prompt: (false, true, Some(3072)),
        ..KLING_ROW
    },
    FalVideo {
        id: "fal/kling-video-o3-standard",
        docs: "fal-ai/kling-video/o3/standard/text-to-video",
        images: (1, 1, 4),
        audio: Some(Some(false)),
        extras: &["shot_type"],
        ..KLING_ROW
    },
    FalVideo {
        id: "fal/kling-video-o3-pro",
        docs: "fal-ai/kling-video/o3/pro/text-to-video",
        images: (1, 1, 4),
        audio: Some(Some(false)),
        extras: &["shot_type"],
        ..KLING_ROW
    },
    FalVideo {
        id: "fal/kling-video-o3-4k",
        docs: "fal-ai/kling-video/o3/4k/text-to-video",
        images: (1, 1, 7),
        audio: Some(Some(false)),
        extras: &["shot_type"],
        ..KLING_ROW
    },
    FalVideo { id: "fal/veo-3.1", docs: "fal-ai/veo3.1", ..VEO_ROW },
    FalVideo { id: "fal/veo-3.1-fast", docs: "fal-ai/veo3.1/fast", ..VEO_ROW },
    FalVideo { id: "fal/veo-3.1-lite", docs: "fal-ai/veo3.1/lite", resolutions: &["720p", "1080p"], images: (1, 1, 0), ..VEO_ROW },
    FalVideo { id: "fal/veo-3.1-extend-video", docs: "fal-ai/veo3.1/extend-video", ..VEO_EXTEND },
    FalVideo { id: "fal/veo-3.1-fast-extend-video", docs: "fal-ai/veo3.1/fast/extend-video", ..VEO_EXTEND },
    FalVideo { id: "fal/gemini-omni-flash-1.2", docs: "google/gemini-omni-flash/v1.2/text-to-video", seconds: Some((3.0, 15.0, 8.0)), ..OMNI_ROW },
    FalVideo {
        id: "fal/gemini-omni-flash-1.2-extend-video",
        docs: "google/gemini-omni-flash/v1.2/extend",
        seconds: Some((3.0, 10.0, 8.0)),
        ratios: &[],
        images: (0, 0, 0),
        ..OMNI_ROW
    },
    FalVideo {
        id: "fal/gemini-omni-flash-1.1",
        docs: "google/gemini-omni-flash/v1.1/text-to-video",
        seconds: Some((3.0, 10.0, 8.0)),
        images: (1, 1, 10),
        ..OMNI_ROW
    },
    FalVideo { id: "fal/happy-wan", docs: "alibaba/happy-wan/text-to-video", ..HAPPYWAN_ROW },
    FalVideo {
        id: "fal/happy-wan-prime",
        docs: "alibaba/happy-wan/prime/text-to-video",
        resolutions: &["480p", "720p", "1080p", "4k"],
        extras: &["hdr"],
        ..HAPPYWAN_ROW
    },
    FalVideo { id: "fal/wan-3.0", docs: "alibaba/wan-3.0/text-to-video", ..WAN3_ROW },
    FalVideo { id: "fal/wan-3.0-prime", docs: "alibaba/wan-3.0-prime/text-to-video", ..WAN3_ROW },
    FalVideo {
        id: "fal/happy-horse-1.1",
        docs: "alibaba/happy-horse/v1.1/text-to-video",
        seconds: Some((3.0, 15.0, 5.0)),
        resolutions: &["720p", "1080p"],
        resolution: "1080p",
        ratios: &["16:9", "9:16", "1:1", "4:3", "3:4", "21:9", "9:21", "5:4", "4:5"],
        images: (1, 0, 9),
        seed: true,
        prompt: (false, true, Some(2500)),
        ..FAL_VIDEO
    },
    FalVideo {
        id: "fal/wan-2.7-video",
        docs: "fal-ai/wan/v2.7/text-to-video",
        seconds: Some((2.0, 15.0, 5.0)),
        resolutions: &["720p", "1080p"],
        resolution: "1080p",
        ratios: R_FIVE,
        images: (1, 1, 5),
        seed: true,
        negative_prompt: true,
        prompt: (false, true, Some(5000)),
        extras: &["enable_prompt_expansion"],
        ..FAL_VIDEO
    },
    FalVideo {
        id: "fal/minimax-h3",
        docs: "minimax/h3/text-to-video",
        seconds: Some((5.0, 15.0, 5.0)),
        resolutions: &["480P", "768P", "2K", "4K"],
        resolution: "2K",
        ..H3_ROW
    },
    FalVideo { id: "fal/minimax-h3-max", docs: "minimax/h3-max/text-to-video", ..H3_MAX_ROW },
    FalVideo { id: "fal/minimax-h3-max-turbo", docs: "minimax/h3-max-turbo/text-to-video", ..H3_MAX_ROW },
    FalVideo {
        id: "fal/minimax-h3-max-turbo-extend-video",
        docs: "minimax/h3-max-turbo/extend-video",
        seconds: Some((0.71, 15.0, 5.0)),
        resolutions: &["480P", "768P", "1080P", "2K"],
        images: (0, 0, 0),
        audio: None,
        extras: &["enable_prompt_expansion"],
        ..H3_MAX_ROW
    },
    FalVideo {
        id: "fal/hailuo-2.3-standard",
        docs: "fal-ai/minimax/hailuo-2.3/standard/text-to-video",
        seconds: Some((6.0, 10.0, 6.0)),
        only: &[6.0, 10.0],
        ..HAILUO_ROW
    },
    FalVideo { id: "fal/hailuo-2.3-pro", docs: "fal-ai/minimax/hailuo-2.3/pro/text-to-video", ..HAILUO_ROW },
    FalVideo {
        id: "fal/hailuo-2.3-fast-standard",
        docs: "fal-ai/minimax/hailuo-2.3-fast/standard/image-to-video",
        seconds: Some((6.0, 10.0, 6.0)),
        only: &[6.0, 10.0],
        ..HAILUO_ROW
    },
    FalVideo { id: "fal/hailuo-2.3-fast-pro", docs: "fal-ai/minimax/hailuo-2.3-fast/pro/image-to-video", ..HAILUO_ROW },
    FalVideo {
        id: "fal/pixverse-v7",
        docs: "pixverse/v7/text-to-video",
        seconds: Some((3.0, 60.0, 5.0)),
        resolutions: &["480p", "720p", "1080p", "2k"],
        images: (1, 0, 30),
        negative_prompt: false,
        prompt: (false, true, Some(20000)),
        extras: &[],
        ..PIXVERSE_ROW
    },
    FalVideo { id: "fal/pixverse-v6", docs: "fal-ai/pixverse/v6/text-to-video", images: (1, 1, 0), ..PIXVERSE_ROW },
    FalVideo { id: "fal/pixverse-v6-max", docs: "pixverse/v6/max/text-to-video", ..PIXVERSE_ROW },
    FalVideo { id: "fal/pixverse-v6-extend-video", docs: "fal-ai/pixverse/v6/extend", ratios: &[], images: (0, 0, 0), extras: &["style"], ..PIXVERSE_ROW },
    FalVideo { id: "fal/pixverse-c1", docs: "fal-ai/pixverse/c1/text-to-video", images: (1, 1, 7), negative_prompt: false, extras: &[], ..PIXVERSE_ROW },
    FalVideo {
        id: "fal/vidu-q4",
        docs: "fal-ai/vidu/q4/image-to-video",
        seconds: Some((3.0, 16.0, 5.0)),
        resolutions: &["540p", "720p", "1080p", "2K", "4K"],
        images: (1, 0, 12),
        audio: Some(None),
        prompt: (false, false, Some(5000)),
        ..VIDU_ROW
    },
    FalVideo { id: "fal/vidu-q3", docs: "fal-ai/vidu/q3/text-to-video", images: (1, 1, 0), ..VIDU_ROW },
    FalVideo { id: "fal/vidu-q3-turbo", docs: "fal-ai/vidu/q3/text-to-video/turbo", images: (1, 1, 0), ..VIDU_ROW },
    FalVideo { id: "fal/vidu-q3-mix", docs: "fal-ai/vidu/q3/reference-to-video/mix", images: (0, 0, 4), prompt: (true, false, Some(2000)), ..VIDU_ROW },
    FalVideo {
        id: "fal/vidu-q2-extend-video",
        docs: "fal-ai/vidu/q2/video-extension/pro",
        seconds: Some((2.0, 7.0, 4.0)),
        resolutions: &["720p", "1080p"],
        ratios: &[],
        images: (0, 0, 0),
        audio: None,
        prompt: (false, false, Some(3000)),
        ..VIDU_ROW
    },
    FalVideo { id: "fal/grok-imagine-video-1.5", docs: "xai/grok-imagine-video/v1.5/text-to-video", images: (1, 1, 7), ..GROK_ROW },
    FalVideo { id: "fal/grok-imagine-video-1.5-lite", docs: "xai/grok-imagine-video/v1.5/lite/text-to-video", ..GROK_ROW },
    FalVideo {
        id: "fal/grok-imagine-video",
        docs: "xai/grok-imagine-video/text-to-video",
        resolutions: &["480p", "720p"],
        ratios: &["16:9", "4:3", "3:2", "1:1", "2:3", "3:4", "9:16"],
        images: (1, 0, 7),
        audio: None,
        ..GROK_ROW
    },
    FalVideo {
        id: "fal/muse-video-2",
        docs: "meta/muse-video-2/text-to-video",
        seconds: Some((4.0, 30.0, 5.0)),
        resolutions: &["720p"],
        resolution: "720p",
        ratios: R_KLING,
        images: (1, 0, 20),
        prompt: (true, false, Some(31964)),
        ..FAL_VIDEO
    },
    FalVideo {
        id: "fal/luma-ray-3.2",
        docs: "luma/agent/ray/v3.2/text-to-video",
        seconds: Some((5.0, 5.0, 5.0)),
        resolutions: &["540p", "720p", "1080p"],
        resolution: "540p",
        ratios: &["3:4", "4:3", "1:1", "9:16", "16:9", "21:9"],
        images: (1, 1, 0),
        prompt: (true, false, Some(6000)),
        ..FAL_VIDEO
    },
    FalVideo {
        id: "fal/luma-ray-3.2-edit-video",
        docs: "luma/agent/ray/v3.2/video-to-video",
        seconds: Some((5.0, 10.0, 5.0)),
        only: &[5.0, 10.0],
        resolutions: &["540p", "720p", "1080p"],
        resolution: "540p",
        images: (0, 0, 0),
        prompt: (true, false, Some(6000)),
        extras: &["edit_strength"],
        ..FAL_VIDEO
    },
    FalVideo {
        id: "fal/wan-2.7-edit-video",
        docs: "fal-ai/wan/v2.7/edit-video",
        seconds: Some((2.0, 10.0, 5.0)),
        resolutions: &["720p", "1080p"],
        resolution: "1080p",
        ratios: &["16:9", "9:16", "1:1", "4:3", "3:4"],
        images: (0, 0, 0),
        seed: true,
        prompt: (true, false, Some(5000)),
        extras: &["audio_setting"],
        ..FAL_VIDEO
    },
    FalVideo {
        id: "fal/magi-2",
        docs: "sand-ai/magi-2/text-to-video",
        seconds: Some((4.0, 30.0, 5.0)),
        ratios: R_WIDE,
        images: (1, 1, 10),
        audio: Some(Some(true)),
        seed: true,
        prompt: (false, true, Some(15000)),
        extras: &["enable_prompt_expansion"],
        ..FAL_VIDEO
    },
    FalVideo {
        id: "fal/kandinsky-6-pro",
        docs: "fal-ai/kandinsky6-pro/text-to-video",
        resolutions: &["480p", "1080p"],
        resolution: "480p",
        ratios: &["16:9", "9:16", "1:1", "4:3", "3:4"],
        audio: Some(Some(true)),
        seed: true,
        negative_prompt: true,
        extras: &["guidance_scale", "enable_prompt_expansion"],
        ..FAL_VIDEO
    },
    FalVideo {
        id: "fal/heygen-video",
        docs: "heygen/heygen-video/text-to-video",
        seconds: Some((5.0, 15.0, 5.0)),
        resolutions: &["480p", "768p", "1080p", "2k"],
        resolution: "768p",
        ratios: R_WIDE,
        images: (1, 0, 9),
        seed: true,
        prompt: (true, false, Some(32000)),
        extras: &["prompt_enhancement"],
        ..FAL_VIDEO
    },
    FalVideo {
        id: "fal/mischief-2",
        docs: "tbc/mischief/mischief-2/image-to-video",
        seconds: Some((5.0, 15.0, 5.0)),
        only: &[5.0, 10.0, 15.0],
        ratios: R_TWO,
        images: (1, 1, 0),
        audio: Some(Some(true)),
        seed: true,
        prompt: (true, false, Some(2000)),
        extras: &["image_transform", "prompt_processing"],
        ..FAL_VIDEO
    },
    // The lengths and sizes are litegen's, inside "num_frames … minimum=9 maximum=481" and "at 24 fps roughly 20s at 480p-class".
    FalVideo {
        id: "fal/ltx-2.3-quality",
        docs: "fal-ai/ltx-2.3-quality/text-to-video",
        seconds: Some((1.0, 20.0, 5.0)),
        resolutions: T_SD,
        resolution: "720p",
        ratios: &["16:9", "9:16", "1:1", "4:3", "3:4"],
        audio: Some(Some(true)),
        seed: true,
        negative_prompt: true,
        extras: &["guidance_scale", "num_inference_steps", "enable_prompt_expansion"],
        ..FAL_VIDEO
    },
    // ─── Clips fal bills by their length ───
    FalVideo {
        id: "fal/kling-v4-edit-video",
        docs: "kling/v4/video-to-video/edit",
        resolutions: T_VEO,
        resolution: "1080p",
        ratios: R_KLING,
        images: (0, 0, 10),
        prompt: (true, false, Some(26000)),
        extras: &["hdr", "keep_audio"],
        ..KLING_EDIT
    },
    FalVideo {
        id: "fal/kling-v4-flash-edit-video",
        docs: "kling/v4/flash/video-to-video",
        images: (0, 0, 10),
        prompt: (true, false, Some(26000)),
        ..KLING_EDIT
    },
    FalVideo { id: "fal/kling-o3-standard-edit-video", docs: "fal-ai/kling-video/o3/standard/video-to-video/edit", ..KLING_EDIT },
    FalVideo { id: "fal/kling-o3-pro-edit-video", docs: "fal-ai/kling-video/o3/pro/video-to-video/edit", ..KLING_EDIT },
    FalVideo { id: "fal/kling-o3-4k-edit-video", docs: "fal-ai/kling-video/o3/4k/video-to-video/edit", ..KLING_EDIT },
    FalVideo { id: "fal/gemini-omni-flash-1.1-edit-video", docs: "google/gemini-omni-flash/v1.1/edit", ..OMNI_EDIT },
    FalVideo { id: "fal/gemini-omni-flash-1.2-edit-video", docs: "google/gemini-omni-flash/v1.2/edit", ..OMNI_EDIT },
    FalVideo { id: "fal/happy-wan-edit-video", docs: "alibaba/happy-wan/edit-video", ..HAPPYWAN_EDIT },
    FalVideo { id: "fal/happy-wan-extend-video", docs: "alibaba/happy-wan/extend-video", ..HAPPYWAN_EXTEND },
    FalVideo {
        id: "fal/happy-wan-prime-edit-video",
        docs: "alibaba/happy-wan/prime/edit-video",
        resolutions: &["480p", "720p", "1080p", "4k"],
        extras: &["hdr"],
        ..HAPPYWAN_EDIT
    },
    FalVideo {
        id: "fal/happy-wan-prime-extend-video",
        docs: "alibaba/happy-wan/prime/extend-video",
        resolutions: &["480p", "720p", "1080p", "4k"],
        extras: &["hdr"],
        ..HAPPYWAN_EXTEND
    },
    FalVideo {
        id: "fal/happy-horse-edit-video",
        docs: "alibaba/happy-horse/video-edit",
        resolutions: &["720p", "1080p"],
        resolution: "1080p",
        images: (0, 0, 5),
        seed: true,
        prompt: (true, false, Some(2500)),
        extras: &["audio_setting"],
        ..CLIP_ROW
    },
    // `auto`, fal's default, has no price of its own.
    FalVideo {
        id: "fal/grok-imagine-edit-video",
        docs: "xai/grok-imagine-video/edit-video",
        resolutions: &["480p", "720p"],
        resolution: "480p",
        prompt: (true, false, Some(4096)),
        ..CLIP_ROW
    },
    FalVideo {
        id: "fal/grok-imagine-extend-video",
        docs: "xai/grok-imagine-video/extend-video",
        seconds: Some((2.0, 10.0, 6.0)),
        prompt: (true, false, Some(4096)),
        ..CLIP_ROW
    },
    FalVideo { id: "fal/muse-video-2-extend-video", docs: "meta/muse-video-2/continue-video", ..MUSE_ON_A_CLIP },
    FalVideo { id: "fal/muse-video-2-edit-video", docs: "meta/muse-video-2/video-to-video", ..MUSE_ON_A_CLIP },
    FalVideo {
        id: "fal/luma-ray-3.2-reframe-video",
        docs: "luma/agent/ray/v3.2/reframe",
        resolutions: &["540p", "720p", "1080p"],
        resolution: "540p",
        ratios: &["3:4", "4:3", "1:1", "9:16", "16:9", "21:9"],
        prompt: (true, false, Some(6000)),
        ..CLIP_ROW
    },
    FalVideo { id: "fal/bria-erase-video", docs: "bria/video/erase/prompt", extras: &["preserve_audio"], ..CLIP_ROW },
    FalVideo { id: "fal/ltx-2.3-retake-video", docs: "fal-ai/ltx-2.3/retake-video", prompt: (true, false, Some(5000)), ..CLIP_ROW },
];

/// Each resold video row offers what its fal endpoints take, no more: the
/// lengths, resolutions, ratios, images, switches, prompt limit and extras of
/// `FAL_RESOLD_VIDEO`, on a page that documents the endpoint.
#[test]
fn fal_resold_video_rows_offer_what_fals_endpoints_take() {
    use litegen::capabilities::ModelTask;
    let reg = registry();
    let mut wrong = Vec::new();
    for row in FAL_RESOLD_VIDEO {
        let id = row.id;
        let Some(m) = reg.get(id) else {
            wrong.push(format!("{id} missing"));
            continue;
        };
        let mut eq = |what: &str, got: String, want: String| {
            if got != want {
                wrong.push(format!("{id} {what}: {got} (fal: {want})"));
            }
        };
        eq("docs_url", format!("{:?}", m.docs_url.as_deref()), format!("{:?}", Some(format!("https://fal.ai/models/{}/api", row.docs))));
        let seconds = match m.params.get("duration_seconds") {
            Some(ParamSpec::Int(d)) => Some((d.min, d.max, d.default, d.values.iter().map(|v| *v as f64).collect::<Vec<_>>()))
                .map(|(a, b, c, v)| ((a.unwrap() as f64, b.unwrap() as f64, c.unwrap() as f64), v)),
            Some(ParamSpec::Float(d)) => Some(((d.min.unwrap(), d.max.unwrap(), d.default.unwrap()), d.values.clone())),
            _ => None,
        };
        eq("seconds", format!("{seconds:?}"), format!("{:?}", row.seconds.map(|s| (s, row.only.to_vec()))));
        eq(
            "resolution",
            format!("{:?}", (enum_values(&reg, id, "resolution"), m.string_default("resolution").unwrap_or(""))),
            format!("{:?}", (row.resolutions, row.resolution)),
        );
        let mut ratios = aspect_ratios(&reg, id);
        ratios.sort();
        let mut want: Vec<&str> = row.ratios.to_vec();
        want.sort();
        eq("aspect_ratio", format!("{ratios:?}"), format!("{want:?}"));
        let most = |role: &str| m.ref_inputs.as_ref().and_then(|r| r.roles.get(role)).map_or(0, |r| r.max_count);
        eq("images", format!("{:?}", (most("first_frame"), most("last_frame"), most("reference"))), format!("{:?}", row.images));
        let audio = match m.params.get("audio") {
            Some(ParamSpec::Bool(b)) => Some(b.default),
            _ => None,
        };
        eq("audio", format!("{audio:?}"), format!("{:?}", row.audio));
        eq("seed", m.params.contains_key("seed").to_string(), row.seed.to_string());
        eq("negative_prompt", m.params.contains_key("negative_prompt").to_string(), row.negative_prompt.to_string());
        eq("prompt", format!("{:?}", (m.prompt.required, m.prompt.required_for_text_to_video, m.prompt.max_length)), format!("{:?}", row.prompt));
        eq("extras", format!("{:?}", m.extra_allowlist), format!("{:?}", row.extras));
        // What its images say it makes: only an operation says neither.
        let operation = m.task != ModelTask::Generate;
        eq("operation", operation.to_string(), (row.on_a_clip || row.images == (0, 0, 0)).to_string());
        eq("image_to_video", m.capabilities.image_to_video.to_string(), (!operation).to_string());
        let text = !operation && !["fal/hailuo-2.3-fast-standard", "fal/hailuo-2.3-fast-pro", "fal/vidu-q4", "fal/vidu-q3-mix"].contains(&id);
        eq("text_to_video", m.capabilities.text_to_video.to_string(), text.to_string());
    }
    assert!(wrong.is_empty(), "{} findings over {} rows:\n{}", wrong.len(), FAL_RESOLD_VIDEO.len(), wrong.join("\n"));
    // Every row of fal's outside the families it always carried is one of these.
    let own = |id: &str| ["fal/video", "fal/ltx-2.3"].contains(&id) || id.starts_with("fal/ltx-2.5-") || id.starts_with("fal/flux-3");
    let videos = reg.for_provider("fal").filter(|m| m.media_type == MediaType::Video).map(|m| m.id.as_str());
    let unlisted: Vec<&str> = videos.filter(|id| !own(id) && !FAL_RESOLD_VIDEO.iter().any(|r| r.id == *id)).collect();
    assert!(unlisted.is_empty(), "not in FAL_RESOLD_VIDEO: {unlisted:?}");
}

/// Every row that takes a clip says how large it may be (`max_bytes`), and a
/// larger one is refused before it is read: by the vendor's own limit, or by
/// litegen's for a clip that goes inline, as a `data:` URI, when the vendor
/// names a larger one or none.
/// @see <https://docs.bfl.ml/cookbook/video_edit_recast_continue.md> (2026-12-23) — "mp4 as a public URL or base64, ≤ 50 MB"
/// @see <https://www.alibabacloud.com/help/en/model-studio/happywan-video-generation-api-reference> (2026-12-23) —
///   "No more than 200 MB per file."
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/edit-video> (2026-12-23), and
///   each other endpoint's, whose words stand beside its row's limit
#[test]
fn every_row_that_takes_a_clip_says_how_large_it_may_be() {
    const INLINE: u64 = 50_000_000;
    let own = [
        // "MP4, under 50 MB and under 15 seconds."
        ("fal/flux-3-extend-video", INLINE - 1),
        ("fal/flux-3-edit-video", INLINE - 1),
        // "URL or data URI of the source MP4, at most 50 MiB."
        ("fal/flux-3-extend-video-draft", 50 * 1024 * 1024),
        // "Video input is capped at 32 MB on most endpoints."
        ("fal/ltx-2.3-retake-video", 32_000_000),
        // litegen stores these with Alibaba first, so they don't go inline.
        ("alibaba/happywan-edit-video", 200_000_000),
        ("alibaba/happywan-extend-video", 200_000_000),
        ("alibaba/happywan-prime-edit-video", 200_000_000),
        ("alibaba/happywan-prime-extend-video", 200_000_000),
        // Small, so that a test can send a larger one (video_operations_api).
        ("mock/priced-edit-video", 1_000_000),
    ];
    let reg = registry();
    let mut rows = 0;
    for m in reg.all() {
        let Some(ParamSpec::SourceVideo(clip)) = m.params.get("source_video") else { continue };
        let most = own.iter().find(|(id, _)| *id == m.id).map_or(INLINE, |(_, most)| *most);
        // A mock's is its tests' to choose.
        let says = if m.provider == "mock" { clip.max_bytes.is_some() } else { clip.max_bytes == Some(most) };
        assert!(says, "{}: {:?}", m.id, clip.max_bytes);
        rows += 1;
    }
    assert_eq!(rows, 42);
}

/// The source clips the resold operations take, and whether each answers the
/// whole clip or the added part alone: Veo's own example is 8 s in and 15 s
/// out and Vidu's 5 s in and 9 s out; Omni "appends the continuation"; H3 Max
/// Turbo's `extended` "returns the source and new footage as one video";
/// PixVerse's page tells the "extension duration" from "the final result
/// duration". Luma's is an edit.
#[test]
fn fal_resold_video_operations_say_what_they_take_and_answer() {
    use litegen::capabilities::{ExtendOutput, ModelTask};
    let reg = registry();
    for (id, task, longest, output) in [
        ("fal/veo-3.1-extend-video", ModelTask::Extend, Some(8.0), Some(ExtendOutput::Full)),
        ("fal/veo-3.1-fast-extend-video", ModelTask::Extend, Some(8.0), Some(ExtendOutput::Full)),
        ("fal/gemini-omni-flash-1.2-extend-video", ModelTask::Extend, None, Some(ExtendOutput::Full)),
        ("fal/minimax-h3-max-turbo-extend-video", ModelTask::Extend, Some(60.0), Some(ExtendOutput::Full)),
        ("fal/pixverse-v6-extend-video", ModelTask::Extend, Some(25.0), Some(ExtendOutput::Full)),
        ("fal/vidu-q2-extend-video", ModelTask::Extend, None, Some(ExtendOutput::Full)),
        ("fal/luma-ray-3.2-edit-video", ModelTask::VideoEdit, Some(10.0), None),
        ("fal/wan-2.7-edit-video", ModelTask::VideoEdit, Some(10.0), None),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        match m.params.get("source_video") {
            Some(ParamSpec::SourceVideo(s)) => {
                assert_eq!(
                    (m.task, s.formats.as_slice(), s.max_duration_s, s.own_generations_only, s.extend_output),
                    (task, &["mp4".to_string()][..], longest, false, output),
                    "{id}"
                )
            }
            other => panic!("{id} source_video: {other:?}"),
        }
        assert_eq!(enum_values(&reg, id, "direction"), if output.is_some() { vec!["forward"] } else { vec![] }, "{id}");
    }
    // "1.625 s to 60 s long", "Duration: 2-10s".
    for (id, shortest) in [("fal/minimax-h3-max-turbo-extend-video", 1.625), ("fal/wan-2.7-edit-video", 2.0)] {
        assert!(matches!(reg.get(id).unwrap().params.get("source_video"), Some(ParamSpec::SourceVideo(s)) if s.min_duration_s == Some(shortest)), "{id}");
    }
}

/// What a resold fal video row bills is what fal charges, for every variant
/// fal prices apart: each resolution, with and without audio, by images. The
/// rates are fal's a second (or a clip), from each endpoint's page.
#[test]
fn fal_resold_video_rows_bill_what_fal_charges() {
    use serde_json::{json, Value};
    let reg = registry();
    let mut wrong: Vec<String> = Vec::new();
    let mut check = |id: &str, req: Value, usd: f64| {
        let got = fal_price(&reg, id, req.clone());
        if (got - usd).abs() > 1e-6 {
            let refs = req["reference_images"].as_array().map_or(0, Vec::len);
            let mut req = req;
            req.as_object_mut().unwrap().remove("reference_images");
            wrong.push(format!("{id} {req} with {refs} images: {got} (fal: {usd})"));
        }
    };
    let images = |roles: &[(&str, usize)]| -> Value {
        roles.iter().flat_map(|(role, n)| std::iter::repeat_n(json!({ "type": "url", "value": "https://cdn.example/a.png", "role": role }), *n)).collect()
    };
    let with = |req: Value, more: Value| {
        let mut req = req;
        req.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        req
    };
    // A rate a second, by resolution; "" is the default request's. Images whose count costs nothing change none of them.
    type Rates = &'static [(&'static str, f64)];
    let per_second: &[(&str, Value, Rates)] = &[
        ("fal/kling-video-v4.5-preview", json!({}), &[("", 0.246), ("480p", 0.066), ("1080p", 0.246)]),
        ("fal/kling-video-v4.5-preview", json!({ "reference_images": images(&[("reference", 9)]) }), &[("", 0.246), ("480p", 0.066)]),
        ("fal/kling-video-v4", json!({}), &[("", 0.235), ("720p", 0.157), ("1080p", 0.235), ("4k", 0.549)]),
        ("fal/kling-video-v4", json!({ "extra": { "hdr": true } }), &[("", 0.235 + 0.047), ("1080p", 0.235 + 0.047), ("4k", 0.549 + 0.078)]),
        ("fal/kling-video-v4", json!({ "reference_images": images(&[("first_frame", 1), ("reference", 9)]) }), &[("", 0.235), ("4k", 0.549)]),
        ("fal/kling-video-v4-flash", json!({}), &[("", 0.094), ("720p", 0.094)]),
        ("fal/kling-video-v3-standard", json!({}), &[("", 0.126)]),
        ("fal/kling-video-v3-standard", json!({ "audio": false }), &[("", 0.084)]),
        ("fal/kling-video-v3-pro", json!({}), &[("", 0.168)]),
        ("fal/kling-video-v3-pro", json!({ "audio": false }), &[("", 0.112)]),
        ("fal/kling-video-v3-4k", json!({}), &[("", 0.42)]),
        ("fal/kling-video-v3-4k", json!({ "audio": false }), &[("", 0.42)]),
        ("fal/kling-video-v3-turbo-standard", json!({}), &[("", 0.112)]),
        ("fal/kling-video-v3-turbo-pro", json!({}), &[("", 0.14)]),
        ("fal/kling-video-o3-standard", json!({}), &[("", 0.084)]),
        ("fal/kling-video-o3-standard", json!({ "audio": true, "reference_images": images(&[("reference", 4)]) }), &[("", 0.112)]),
        ("fal/kling-video-o3-pro", json!({ "audio": false }), &[("", 0.112)]),
        ("fal/kling-video-o3-pro", json!({ "audio": true }), &[("", 0.14)]),
        ("fal/kling-video-o3-4k", json!({ "audio": true }), &[("", 0.42)]),
        ("fal/veo-3.1", json!({}), &[("", 0.40), ("1080p", 0.40), ("4k", 0.60)]),
        ("fal/veo-3.1", json!({ "audio": false, "reference_images": images(&[("reference", 3)]) }), &[("", 0.20), ("1080p", 0.20), ("4k", 0.40)]),
        ("fal/veo-3.1-fast", json!({}), &[("", 0.15), ("1080p", 0.15), ("4k", 0.35)]),
        ("fal/veo-3.1-fast", json!({ "audio": false }), &[("", 0.10), ("1080p", 0.10), ("4k", 0.30)]),
        ("fal/veo-3.1-lite", json!({}), &[("", 0.05), ("1080p", 0.08)]),
        ("fal/veo-3.1-lite", json!({ "audio": false }), &[("", 0.03), ("1080p", 0.05)]),
        ("fal/veo-3.1-extend-video", json!({}), &[("", 0.40)]),
        ("fal/veo-3.1-extend-video", json!({ "audio": false }), &[("", 0.20)]),
        ("fal/veo-3.1-fast-extend-video", json!({}), &[("", 0.15)]),
        ("fal/veo-3.1-fast-extend-video", json!({ "audio": false }), &[("", 0.10)]),
        (
            "fal/gemini-omni-flash-1.2",
            json!({ "reference_images": images(&[("first_frame", 1), ("last_frame", 1)]) }),
            &[("", 0.0819), ("360p", 0.0273), ("1080p", 0.1229), ("4k", 0.2457)],
        ),
        (
            "fal/gemini-omni-flash-1.1",
            json!({ "reference_images": images(&[("reference", 10)]) }),
            &[("", 0.10), ("360p", 0.03), ("1080p", 0.15), ("4k", 0.30)],
        ),
        ("fal/happy-wan", json!({}), &[("", 0.20), ("480p", 0.05), ("720p", 0.10), ("1080p", 0.20)]),
        ("fal/happy-wan", json!({ "audio": false, "reference_images": images(&[("reference", 50)]) }), &[("", 0.20), ("480p", 0.05)]),
        ("fal/happy-wan-prime", json!({}), &[("", 0.28), ("480p", 0.068), ("720p", 0.14), ("1080p", 0.28), ("4k", 0.51)]),
        ("fal/happy-wan-prime", json!({ "extra": { "hdr": true } }), &[("4k", 0.59)]),
        ("fal/wan-3.0", json!({ "reference_images": images(&[("reference", 10)]) }), &[("", 0.20), ("480p", 0.05), ("720p", 0.10)]),
        ("fal/wan-3.0-prime", json!({}), &[("", 0.28), ("480p", 0.068), ("720p", 0.14)]),
        ("fal/happy-horse-1.1", json!({ "reference_images": images(&[("reference", 9)]) }), &[("", 0.18), ("720p", 0.14)]),
        ("fal/wan-2.7-video", json!({ "reference_images": images(&[("first_frame", 1)]) }), &[("", 0.15), ("720p", 0.10)]),
        ("fal/wan-2.7-video", json!({ "reference_images": images(&[("reference", 5)]) }), &[("", 0.10), ("720p", 0.10), ("1080p", 0.10)]),
        (
            "fal/minimax-h3",
            json!({ "reference_images": images(&[("reference", 5)]) }),
            &[("", 0.13), ("480P", 0.05), ("768P", 0.06), ("2K", 0.13), ("4K", 0.16)],
        ),
        ("fal/minimax-h3-max", json!({ "audio": false, "reference_images": images(&[("reference", 1)]) }), &[("", 0.08), ("480P", 0.05), ("1080P", 0.16)]),
        ("fal/minimax-h3-max-turbo", json!({ "reference_images": images(&[("last_frame", 1)]) }), &[("", 0.04), ("480P", 0.025), ("1080P", 0.08)]),
        ("fal/minimax-h3-max-turbo", json!({ "reference_images": images(&[("reference", 1)]) }), &[("", 0.08), ("480P", 0.05), ("1080P", 0.16)]),
        ("fal/minimax-h3-max-turbo-extend-video", json!({}), &[("", 0.04), ("480P", 0.025), ("1080P", 0.08), ("2K", 0.16)]),
        (
            "fal/pixverse-v7",
            json!({ "audio": true, "reference_images": images(&[("reference", 30)]) }),
            &[("", 0.07104), ("480p", 0.03552), ("1080p", 0.14208), ("2k", 0.26640)],
        ),
        ("fal/pixverse-v6", json!({}), &[("", 0.045), ("360p", 0.025), ("540p", 0.035), ("1080p", 0.090)]),
        ("fal/pixverse-v6", json!({ "audio": true }), &[("", 0.060), ("360p", 0.035), ("540p", 0.045), ("1080p", 0.115)]),
        ("fal/pixverse-v6-extend-video", json!({}), &[("", 0.045), ("360p", 0.025), ("540p", 0.035), ("1080p", 0.090)]),
        ("fal/pixverse-v6-extend-video", json!({ "audio": true }), &[("", 0.060), ("360p", 0.035), ("540p", 0.045), ("1080p", 0.115)]),
        ("fal/pixverse-v6-max", json!({}), &[("", 0.099), ("360p", 0.054), ("540p", 0.081), ("1080p", 0.198)]),
        ("fal/pixverse-v6-max", json!({ "audio": true }), &[("", 0.135), ("360p", 0.081), ("540p", 0.099), ("1080p", 0.252)]),
        ("fal/pixverse-c1", json!({}), &[("", 0.050), ("360p", 0.030), ("540p", 0.040), ("1080p", 0.095)]),
        ("fal/pixverse-c1", json!({ "audio": true }), &[("", 0.065), ("360p", 0.040), ("540p", 0.050), ("1080p", 0.120)]),
        (
            "fal/vidu-q4",
            json!({ "audio": true, "reference_images": images(&[("reference", 12)]) }),
            &[("", 0.095), ("540p", 0.045), ("1080p", 0.12), ("2K", 0.19), ("4K", 0.39)],
        ),
        // "$0.07 per video second for 360p and 540 p, cost will be 2.2x for 720p and 1080p"; Turbo $0.035.
        ("fal/vidu-q3", json!({}), &[("", 0.07 * 2.2), ("360p", 0.07), ("540p", 0.07), ("1080p", 0.07 * 2.2)]),
        ("fal/vidu-q3-turbo", json!({}), &[("", 0.035 * 2.2), ("360p", 0.035), ("540p", 0.035), ("1080p", 0.035 * 2.2)]),
        ("fal/vidu-q3-mix", json!({ "reference_images": images(&[("reference", 4)]) }), &[("", 0.07 * 2.2), ("360p", 0.07), ("1080p", 0.07 * 2.2)]),
        ("fal/grok-imagine-video-1.5", json!({}), &[("", 0.14), ("480p", 0.08), ("1080p", 0.25)]),
        ("fal/grok-imagine-video-1.5-lite", json!({}), &[("", 0.03), ("480p", 0.02), ("1080p", 0.14)]),
        ("fal/grok-imagine-video", json!({}), &[("", 0.07), ("480p", 0.05)]),
        ("fal/muse-video-2", json!({ "reference_images": images(&[("reference", 20)]) }), &[("", 0.08)]),
        // "For 5s video … $0.72 for 540p, $1.08 for 720p and $2.16 for 1080p. For 10s, $1.44 …"
        ("fal/luma-ray-3.2-edit-video", json!({}), &[("", 0.72 / 5.0), ("720p", 1.08 / 5.0), ("1080p", 2.16 / 5.0)]),
        // "$0.1 for 720p and $0.15 for 1080p per second of output video": the length asked for, whatever the source's.
        ("fal/wan-2.7-edit-video", json!({}), &[("", 0.15), ("720p", 0.10)]),
        ("fal/magi-2", json!({ "reference_images": images(&[("reference", 10)]) }), &[("", 0.10)]),
        ("fal/heygen-video", json!({ "reference_images": images(&[("first_frame", 1)]) }), &[("", 0.035), ("480p", 0.02), ("1080p", 0.075), ("2k", 0.075)]),
        ("fal/heygen-video", json!({ "reference_images": images(&[("reference", 2)]) }), &[("", 0.05), ("480p", 0.025), ("1080p", 0.08), ("2k", 0.095)]),
        ("fal/mischief-2", json!({ "audio": false }), &[("", 0.02)]),
    ];
    for (id, req, rates) in per_second {
        for (resolution, rate) in *rates {
            let default = FAL_RESOLD_VIDEO.iter().find(|r| r.id == *id).and_then(|r| r.seconds).unwrap_or_else(|| panic!("{id} has no length")).2;
            let req = if resolution.is_empty() { req.clone() } else { with(req.clone(), json!({ "resolution": resolution })) };
            check(id, req.clone(), rate * default);
            check(id, with(req, json!({ "duration_seconds": 11.0 })), rate * 11.0);
        }
    }
    // What images add, by their count.
    for (id, free, each, most, rate) in [
        ("fal/minimax-h3", 5, 0.08, 9, 0.65),
        ("fal/heygen-video", 2, 0.02, 9, 0.25),
        ("fal/grok-imagine-video-1.5", 0, 0.01, 7, 0.84),
        ("fal/grok-imagine-video", 0, 0.002, 7, 0.42),
    ] {
        for n in 1..=most {
            check(id, json!({ "reference_images": images(&[("reference", n)]) }), rate + each * n.saturating_sub(free) as f64);
        }
    }
    check("fal/grok-imagine-video-1.5", json!({ "reference_images": images(&[("first_frame", 1), ("last_frame", 1)]) }), 0.84 + 0.02);
    // A loop: "480p is $0.05/second, 768p is $0.08/second, and 1080p is $0.16/second".
    for (resolution, rate) in [("480P", 0.05), ("768P", 0.08), ("1080P", 0.16)] {
        check("fal/minimax-h3-max", json!({ "loop": true, "duration_seconds": 8.5, "resolution": resolution }), 8.5 * rate);
    }
    check("fal/grok-imagine-video-1.5-lite", json!({ "reference_images": images(&[("first_frame", 1)]) }), 0.18 + 0.01);
    check("fal/grok-imagine-video", json!({ "reference_images": images(&[("first_frame", 1)]), "resolution": "480p" }), 0.302);
    // H3 Max's reference tokens: 4,096 included, then $0.02 per 1,000, at 2,560 an image (its widest accepted shape).
    // "All 16:9 or 9:16": nine images are $0.24640 at 1,824 each, so the row never bills under fal's own table.
    for (id, clip) in [("fal/minimax-h3-max", 0.40), ("fal/minimax-h3-max-turbo", 0.40)] {
        for n in 1..=9usize {
            check(id, json!({ "reference_images": images(&[("reference", n)]) }), clip + (n as f64 * 2560.0 - 4096.0).max(0.0) * 0.02 / 1000.0);
        }
    }
    // Priced by the clip.
    for (id, req, usd) in [
        ("fal/hailuo-2.3-standard", json!({}), 0.28),
        ("fal/hailuo-2.3-standard", json!({ "duration_seconds": 10 }), 0.56),
        ("fal/hailuo-2.3-pro", json!({}), 0.49),
        ("fal/hailuo-2.3-fast-standard", json!({}), 0.19),
        ("fal/hailuo-2.3-fast-standard", json!({ "duration_seconds": 10 }), 0.32),
        ("fal/hailuo-2.3-fast-pro", json!({}), 0.33),
        ("fal/kandinsky-6-pro", json!({}), 1.35),
        ("fal/kandinsky-6-pro", json!({ "resolution": "1080p" }), 1.53),
        ("fal/kandinsky-6-pro", json!({ "reference_images": images(&[("first_frame", 1)]) }), 1.40),
        ("fal/kandinsky-6-pro", json!({ "reference_images": images(&[("first_frame", 1)]), "resolution": "1080p" }), 1.58),
        // "For a 5-second video your request will cost $0.15 for 540p, $0.30 for 720p and $1.20 for 1080p", from text and from a
        // frame alike.
        ("fal/luma-ray-3.2", json!({}), 0.15),
        ("fal/luma-ray-3.2", json!({ "resolution": "720p", "loop": true }), 0.30),
        ("fal/luma-ray-3.2", json!({ "resolution": "1080p" }), 1.20),
        ("fal/luma-ray-3.2", json!({ "reference_images": images(&[("first_frame", 1)]) }), 0.15),
        ("fal/luma-ray-3.2", json!({ "reference_images": images(&[("first_frame", 1), ("last_frame", 1)]), "resolution": "720p" }), 0.30),
        ("fal/luma-ray-3.2", json!({ "reference_images": images(&[("first_frame", 1)]), "resolution": "1080p" }), 1.20),
        // "Each 720 p … $0.075"; "1080 p … $0.28 along with $0.075 per video second".
        ("fal/vidu-q2-extend-video", json!({}), 0.30),
        ("fal/vidu-q2-extend-video", json!({ "duration_seconds": 7, "resolution": "1080p" }), 0.28 + 7.0 * 0.075),
        // The new footage, plus 10 s of source at 263 tokens a second and $1.50 a million, rounded up.
        ("fal/gemini-omni-flash-1.2-extend-video", json!({}), 8.0 * 0.0819 + 0.004),
        ("fal/gemini-omni-flash-1.2-extend-video", json!({ "duration_seconds": 3, "resolution": "4k" }), 3.0 * 0.2457 + 0.004),
    ] {
        check(id, req, usd);
    }
    assert!(wrong.is_empty(), "{} wrong prices:\n{}", wrong.len(), wrong.join("\n"));
}

/// Seedance on fal bills tokens, "(height of output video * width of output
/// video * output video duration * 24) / 1024" of them: no row bills under
/// that at any size the model makes, nor more than 5% over it at 720p 16:9.
/// Where fal also gives a price a second, the row is no lower than it.
/// @see <https://docs.byteplus.com/en/docs/modelark/create-video-generation-task-api> (2026-12-23) — the sizes
/// @see <https://fal.ai/models/bytedance/seedance-2.6/text-to-video/llms.txt> (2026-12-23)
/// @see <https://fal.ai/models/bytedance/seedance-2.5/text-to-video/llms.txt> (2026-12-23)
#[test]
fn fal_seedance_never_bills_under_fals_token_price() {
    use serde_json::json;
    const P480_NEW: &[(u32, u32)] = &[(854, 480), (752, 560), (640, 640), (992, 432)];
    const P480_OLD: &[(u32, u32)] = &[(864, 496), (752, 560), (640, 640), (992, 432)];
    const P720: &[(u32, u32)] = &[(1280, 720), (1112, 834), (960, 960), (1470, 630)];
    const P1080: &[(u32, u32)] = &[(1920, 1080), (1664, 1248), (1440, 1440), (2206, 946)];
    const P4K: &[(u32, u32)] = &[(3840, 2160), (3326, 2494), (2880, 2880), (4398, 1886)];
    let reg = registry();
    // (row, resolution, its sizes, fal's price per 1,000 tokens, fal's own price a second or 0)
    for (id, resolution, sizes, per_1000, a_second) in [
        ("fal/seedance-2.6", "720p", P720, 0.0234, 0.0),
        ("fal/seedance-2.6", "1080p", P1080, 0.0256, 0.0),
        ("fal/seedance-2.6", "4k", P4K, 0.0104, 0.0),
        ("fal/seedance-2.6-flash", "720p", P720, 0.0094, 0.0),
        ("fal/seedance-2.6-flash", "1080p", P1080, 0.0084, 0.0),
        ("fal/seedance-2.5", "480p", P480_NEW, 0.0214, 0.2205),
        ("fal/seedance-2.5", "720p", P720, 0.0214, 0.4730),
        ("fal/seedance-2.5", "1080p", P1080, 0.0234, 1.164),
        ("fal/seedance-2.5", "4k", P4K, 0.0094, 1.840),
        ("fal/seedance-2.5-flash", "480p", P480_NEW, 0.014, 0.1345),
        ("fal/seedance-2.5-flash", "720p", P720, 0.014, 0.3024),
        ("fal/seedance-2.0", "480p", P480_OLD, 0.014, 0.0),
        ("fal/seedance-2.0", "720p", P720, 0.014, 0.3034),
        ("fal/seedance-2.0", "1080p", P1080, 0.014, 0.682),
        ("fal/seedance-2.0", "4k", P4K, 0.008, 0.0),
        ("fal/seedance-2.0-fast", "480p", P480_OLD, 0.0112, 0.0),
        ("fal/seedance-2.0-fast", "720p", P720, 0.0112, 0.2419),
        ("fal/seedance-2.0-mini", "480p", P480_OLD, 0.007, 0.0721),
        ("fal/seedance-2.0-mini", "720p", P720, 0.007, 0.1547),
    ] {
        let billed = fal_price(&reg, id, json!({ "resolution": resolution, "duration_seconds": 10 })) / 10.0;
        let tokens = |(w, h): (u32, u32)| f64::from(w) * f64::from(h) * 24.0 / 1024.0 / 1000.0 * per_1000;
        for size in sizes {
            assert!(billed >= tokens(*size) - 1e-9, "{id} at {resolution}, {size:?}: {billed} a second, fal's tokens cost {}", tokens(*size));
        }
        assert!(billed >= a_second - 1e-9, "{id} at {resolution}: {billed}, fal says ${a_second} a second");
        let over = billed / tokens(sizes[0]).max(a_second);
        assert!(over < 1.05, "{id} at {resolution}: {billed} is {over} times what 16:9 costs");
        // Reference images don't change the rate ("image references alone do not trigger this reduction").
        let one = json!([{ "type": "url", "value": "https://cdn.example/a.png", "role": "reference" }]);
        assert!(
            (fal_price(&reg, id, json!({ "resolution": resolution, "duration_seconds": 10, "reference_images": one })) / 10.0 - billed).abs() < 1e-9,
            "{id}"
        );
    }
}

/// LTX-2.3 Quality bills "$0.0024075 per megapixel of generated video data
/// (width × height × frames), rounded up": at every size the adapter asks for
/// and every length the row makes there, the row bills that, and at most 6%
/// and a cent more.
/// @see <https://fal.ai/models/fal-ai/ltx-2.3-quality/text-to-video/llms.txt> (2026-12-23)
#[test]
fn fal_ltx_2_3_quality_never_bills_under_fals_megapixel_price() {
    let reg = registry();
    for (resolution, longest, sizes) in [
        ("480p", 20, [(864u64, 480u64), (640, 640), (736, 544)]),
        ("720p", 11, [(1280, 704), (960, 960), (1088, 832)]),
        ("1080p", 5, [(1888, 1056), (1408, 1408), (1632, 1216)]),
    ] {
        for seconds in 1..=longest {
            let billed = fal_price(&reg, "fal/ltx-2.3-quality", serde_json::json!({ "resolution": resolution, "duration_seconds": seconds }));
            for (w, h) in sizes {
                let fal = (w * h * (24 * seconds + 1)).div_ceil(1_000_000) as f64 * 0.0024075;
                assert!(billed >= fal && billed < fal * 1.06 + 0.01, "{resolution} {seconds} s at {w}x{h}: {billed}, fal charges {fal}");
            }
        }
    }
}

/// fal's input schema for each endpoint its video rows reach: the drift
/// check's snapshots, which the weekly run reads again.
fn fal_video_schemas() -> std::collections::BTreeMap<String, serde_json::Value> {
    let mut dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    dir.pop();
    dir.push("scripts/model-drift/snapshots/fal");
    let mut schemas = std::collections::BTreeMap::new();
    for file in
        std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("carried-video")))
    {
        let text = std::fs::read_to_string(&file).unwrap();
        for section in text.split("## ").filter(|s| !s.trim().is_empty()) {
            let (heading, json) = section.split_once('\n').unwrap();
            let endpoint = heading.split(" — ").next().unwrap().to_string();
            let requests: serde_json::Value = serde_json::from_str(json).unwrap_or_else(|e| panic!("{endpoint} in {}: {e}", file.display()));
            let schema = requests.as_object().and_then(|o| o.values().next()).unwrap_or_else(|| panic!("{endpoint} has no request schema")).clone();
            schemas.insert(endpoint, schema);
        }
    }
    schemas
}

/// Why `value` doesn't fit `schema`, over the keywords fal's input schemas use.
/// A field the schema doesn't define is a misfit.
fn misfit(schema: &serde_json::Value, value: &serde_json::Value) -> Option<String> {
    if let Some(any) = schema["anyOf"].as_array().or(schema["oneOf"].as_array()) {
        let whys: Vec<String> = any.iter().map_while(|s| misfit(s, value)).collect();
        return (whys.len() == any.len()).then(|| whys.join(", and "));
    }
    if schema["enum"].as_array().is_some_and(|only| !only.contains(value)) || schema.get("const").is_some_and(|only| only != value) {
        return Some(format!("{value} is not in {}{}", schema["enum"], schema["const"]));
    }
    let bound = |name: &str| schema[name].as_f64();
    let outside = |n: f64, least: &str, most: &str| bound(least).is_some_and(|b| n < b) || bound(most).is_some_and(|b| n > b);
    let right = match schema["type"].as_str() {
        Some("string") => value.as_str().is_some_and(|s| {
            !outside(s.chars().count() as f64, "minLength", "maxLength") && schema["pattern"].as_str().is_none_or(|p| regex::Regex::new(p).unwrap().is_match(s))
        }),
        Some(kind @ ("integer" | "number")) => value.as_f64().is_some_and(|n| {
            !outside(n, "minimum", "maximum")
                && (kind == "number" || !value.is_f64())
                && bound("exclusiveMinimum").is_none_or(|b| n > b)
                && bound("exclusiveMaximum").is_none_or(|b| n < b)
        }),
        Some("boolean") => value.is_boolean(),
        Some("null") => value.is_null(),
        Some("array") => {
            let Some(items) = value.as_array() else { return Some(format!("{value} is no list")) };
            if let Some(why) = items.iter().find_map(|item| misfit(&schema["items"], item)) {
                return Some(why);
            }
            !outside(items.len() as f64, "minItems", "maxItems")
        }
        Some("object") => {
            let Some(fields) = value.as_object() else { return Some(format!("{value} is no object")) };
            for (name, v) in fields {
                let Some(field) = schema["properties"].get(name) else { return Some(format!("it has no `{name}`")) };
                if let Some(why) = misfit(field, v) {
                    return Some(format!("{name}: {why}"));
                }
            }
            if let Some(name) = schema["required"].as_array().into_iter().flatten().find(|name| !fields.contains_key(name.as_str().unwrap())) {
                return Some(format!("it needs {name}"));
            }
            true
        }
        _ => true,
    };
    (!right).then(|| format!("{} doesn't fit {schema}", value.to_string().chars().take(80).collect::<String>()))
}

/// The rows promise only what fal's endpoints take, and the adapter spells it
/// as they do. Every request a fal video row lets through validation and the
/// preflight is sent to a mock fal, and its body checked against the input
/// schema of the endpoint it went to, as the drift snapshots hold it: field
/// names, types, enums, bounds, list lengths and required fields. For each
/// choice of images (one of each, and the most of each) that is the defaults,
/// no prompt, the longest prompt, and each value of each param and extra. When
/// fal narrows a schema, the weekly run's new snapshot fails this here.
#[tokio::test]
async fn every_request_a_fal_video_row_takes_fits_its_endpoints_schema() {
    use litegen::capabilities::ModelTask;
    use litegen::providers::video::fal::FalVideoProvider;
    use litegen::providers::{ProviderError, ProviderInstanceConfig, VideoProvider, VideoSource};
    use litegen::proxy::materializer::{MaterializedRef, MaterializedRefForm, MaterializedRequest};
    use serde_json::{json, Value};
    use std::sync::{Arc, Mutex};
    use wiremock::{matchers::any, Mock, MockServer, ResponseTemplate};

    let server = MockServer::builder().disable_request_recording().start().await;
    let last: Arc<Mutex<Option<(String, Value)>>> = Arc::default();
    let seen = last.clone();
    Mock::given(any())
        .respond_with(move |r: &wiremock::Request| {
            *seen.lock().unwrap() = Some((r.url.path().trim_start_matches('/').to_string(), serde_json::from_slice(&r.body).unwrap()));
            ResponseTemplate::new(200).set_body_json(json!({ "request_id": "r" }))
        })
        .mount(&server)
        .await;
    let mut fal = FalVideoProvider::new();
    fal.configure(ProviderInstanceConfig { api_key: "conformance-key".into(), api_base: Some(server.uri()), ..Default::default() });
    let schemas = fal_video_schemas();
    let reg = registry();
    let rows: Vec<_> = reg.for_provider("fal").filter(|m| m.media_type == MediaType::Video).collect();
    let (mut wrong, mut reached, mut sent) = (std::collections::BTreeMap::new(), std::collections::BTreeSet::new(), 0usize);
    for m in &rows {
        let mut roles: Vec<(&str, u32)> = m.ref_inputs.as_ref().map(|r| r.roles.iter().map(|(k, s)| (k.as_str(), s.max_count)).collect()).unwrap_or_default();
        roles.sort();
        let mut choices: Vec<Vec<&str>> = Vec::new();
        for mask in 0u32..(1 << roles.len()) {
            let picked: Vec<(&str, u32)> = roles.iter().enumerate().filter(|(i, _)| mask & (1 << i) != 0).map(|(_, r)| *r).collect();
            choices.push(picked.iter().map(|(role, _)| *role).collect());
            if picked.iter().any(|(_, most)| *most > 1) {
                choices.push(picked.iter().flat_map(|(role, most)| std::iter::repeat_n(*role, *most as usize)).collect());
            }
        }
        let mut cases: Vec<FalCase> = vec![("defaults".into(), "x".into(), None), ("no prompt".into(), String::new(), None)];
        if let Some(n) = m.prompt.max_length {
            cases.push((format!("{n} characters"), "a".repeat(n), None));
        }
        let extras = m.extra_params.iter().map(|(k, spec)| (format!("extra.{k}"), spec));
        for (name, spec) in m.params.iter().map(|(k, s)| (k.clone(), s)).chain(extras) {
            for v in sweep_values(spec).unwrap_or_default() {
                cases.push((format!("{name}={v}"), "x".into(), Some((name.clone(), v))));
            }
        }
        // H3 Max loops at these lengths alone, and its other clips' default isn't one.
        if m.id == "fal/minimax-h3-max" {
            cases.extend(["2.125", "4.25", "6.375", "8.5", "10.625", "12.75"].map(|s| (format!("a loop of {s}"), "x".to_string(), None)));
        }
        for images in &choices {
            for (case, prompt, field) in &cases {
                let mut body = json!({ "model": m.id, "prompt": prompt, "strict": true, "reference_images": images.iter().enumerate().map(|(i, role)| {
                    let mut r = json!({ "type": "url", "value": format!("https://cdn.example/{i}.png"), "role": role });
                    if *role == "keyframe" {
                        r["time_s"] = json!(i as f64 * 0.25);
                    }
                    r
                }).collect::<Vec<_>>() });
                if m.task != ModelTask::Generate {
                    body["source_video"] = json!({ "type": "url", "value": "https://cdn.example/clip.mp4", "format": "mp4" });
                }
                match field.as_ref().map(|(name, v)| (name.strip_prefix("extra."), name, v)) {
                    Some((Some(key), _, v)) => body["extra"][key] = v.clone(),
                    Some((None, name, v)) => body[name.as_str()] = v.clone(),
                    None => {}
                }
                if let Some(seconds) = case.strip_prefix("a loop of ") {
                    body["loop"] = json!(true);
                    body["duration_seconds"] = json!(seconds.parse::<f64>().unwrap());
                }
                give_a_retake_its_window(m, &mut body);
                // What validation or the preflight refuses is never sent.
                let Ok(valid) = litegen::api::middleware::validator::validate_video(m, serde_json::from_value(body).unwrap()) else { continue };
                let r = valid.request;
                // As long as the longest edit a row makes: one asked for more than its source has is refused.
                let source = || VideoSource {
                    bytes: b"MP4".to_vec().into(),
                    content_type: "video/mp4".into(),
                    duration_s: 10.0,
                    width: Some(1280),
                    height: Some(720),
                    fps: Some(24.0),
                };
                let extras = litegen::api::middleware::validator::video_extras(m, &r, (m.task != ModelTask::Generate).then(source));
                let picked: Vec<&str> = r.base.reference_images.iter().filter_map(|i| i.role.as_deref()).collect();
                match fal.preflight(m, &r.base, &extras, &picked) {
                    Ok(()) => {}
                    Err(ProviderError::InvalidRequest(_)) => continue,
                    Err(e) => panic!("{}: {e:?}", m.id),
                }
                let refs = r.base.reference_images.iter().map(|i| MaterializedRef {
                    role: i.role.clone().unwrap(),
                    form: MaterializedRefForm::Url(i.value.clone()),
                    time_s: i.time_s,
                });
                let materialized = MaterializedRequest { refs: refs.collect() };
                let name = format!("{} with {} images, {case}", m.id, picked.len());
                if let Err(e) = fal.generate(m, &r.base, &extras, &materialized).await {
                    wrong.insert(name, format!("not sent: {e:?}"));
                    continue;
                }
                sent += 1;
                let (endpoint, body) = last.lock().unwrap().take().unwrap();
                match schemas.get(&endpoint) {
                    None => drop(wrong.insert(endpoint.clone(), "no schema in the drift snapshots".to_string())),
                    Some(schema) => {
                        if let Some(why) = misfit(schema, &body) {
                            wrong.insert(name, format!("{endpoint}: {why}"));
                        }
                    }
                }
                reached.insert(endpoint);
            }
        }
    }
    let unread: Vec<&String> = schemas.keys().filter(|e| !reached.contains(*e)).collect();
    assert!(unread.is_empty(), "mapped in fal.mjs, but no request reaches them: {unread:?}");
    assert!(sent > 3000, "{sent} requests over {} rows", rows.len());
    assert!(
        wrong.is_empty(),
        "{} of {sent} requests don't fit:\n{}",
        wrong.len(),
        wrong.iter().take(60).map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join("\n")
    );
}

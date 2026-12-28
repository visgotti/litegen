//! Prices that match the vendor's bill (3D doc §3G, L14).
//!
//! A row's price is `base_cost_usd`, the vendor's price for its default
//! request, run through its `variable_pricing` rules for the request at hand.
//! [`unit_price_usd`] prices the quote (`/cost`), the quota reservation and
//! the charge alike, from the same [`PriceFacts`], so the three always agree.

use serde_json::{Map, Value};

use super::{ModelSchema, ParamSpec, PriceRule};
use crate::types::BaseGenerationRequest;

/// Derived facts a rule may name besides the model's params.
pub const DERIVED_FACTS: &[&str] = &["views", "added_views", "keyframes", "animations", "duration_seconds", "megapixels", "references", LONG_PROMPT_FACT];

/// How many tokens of text a request sends its model past the first 1,000,
/// which are part of a row's base price: what a vendor that bills text by the
/// token charges for a long prompt.
pub const LONG_PROMPT_FACT: &str = "prompt_tokens_over_1000";

/// The tokens of `bytes` of a prompt past its first 1,000. An estimate, since
/// nobody but the vendor counts them: a token to every four bytes of UTF-8.
fn tokens_over_1000(bytes: usize) -> usize {
    bytes.div_ceil(4).saturating_sub(1_000)
}

/// The facts of the clip a video operation works on, as its bytes measure it:
/// its seconds, those rounded up, and its frame's megapixels. Only a model
/// that takes a `source_video` has them.
pub const SOURCE_FACTS: &[&str] = &["source_seconds", "source_seconds_started", "source_megapixels"];

/// What a price reads about one request: every param it sent, else the
/// model's default for it; `extra.<field>` for each vendor field; and the
/// derived facts — the `views`, `keyframes` and `animations` counts, the
/// clip's `duration_seconds`, the image's `megapixels`, a long prompt's tokens
/// ([`LONG_PROMPT_FACT`]), and an operation's [`SOURCE_FACTS`].
#[derive(Debug, Clone, Default)]
pub struct PriceFacts(Map<String, Value>);

impl PriceFacts {
    /// Facts from a validated request, or from the extras built from one:
    /// `params` is either, serialised (their priced fields share names).
    pub fn new(schema: &ModelSchema, base: &BaseGenerationRequest, params: &Value) -> Self {
        let mut facts: Map<String, Value> =
            params.as_object().map(|o| o.iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default();
        for (name, spec) in &schema.params {
            if !facts.contains_key(name) {
                if let Some(default) = param_default(spec) {
                    facts.insert(name.clone(), default);
                }
            }
        }
        if let Some(Value::Object(extra)) = facts.remove("extra").or_else(|| base.extra.clone()) {
            for (k, v) in extra {
                facts.insert(format!("extra.{k}"), v);
            }
        }
        let roles = || base.reference_images.iter().filter_map(|r| r.role.as_deref());
        // What the request sends: every reference (`references`), and each
        // role's (`references.<role>`), a role left out being the row's default.
        if !base.reference_images.is_empty() {
            facts.insert("references".into(), Value::from(base.reference_images.len()));
            let default_role = schema.ref_inputs.as_ref().and_then(|ri| ri.default_role.as_deref()).unwrap_or("init");
            let mut by_role: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
            for r in &base.reference_images {
                *by_role.entry(r.role.as_deref().unwrap_or(default_role)).or_default() += 1;
            }
            for (role, n) in by_role {
                facts.insert(format!("references.{role}"), Value::from(n));
            }
        }
        let views = roles().filter(|r| r.starts_with("view-")).count();
        let keyframes: Vec<f64> = base.reference_images.iter().filter(|r| r.role.as_deref() == Some("keyframe")).filter_map(|r| r.time_s).collect();
        if views > 0 {
            facts.insert("views".into(), Value::from(views));
        }
        // The views besides the front: a lone front view is the plain image
        // input, which vendors don't bill as multi-view.
        let added_views = roles().filter(|r| r.starts_with("view-") && *r != "view-front").count();
        if added_views > 0 {
            facts.insert("added_views".into(), Value::from(added_views));
        }
        if !keyframes.is_empty() {
            facts.insert("keyframes".into(), Value::from(keyframes.len()));
        }
        if let Some(Value::Array(clips)) = facts.get("animations") {
            let n = clips.len();
            facts.insert("animations".into(), Value::from(n));
        }
        // The clip's length: the request's, else the model's default; a
        // model with no duration param makes its clip from its keyframes.
        let duration = if schema.params.contains_key("duration_seconds") || keyframes.is_empty() {
            crate::capabilities::resolve_duration_seconds(schema, facts.get("duration_seconds").and_then(Value::as_f64))
        } else {
            keyframes.iter().copied().fold(0.0, f64::max)
        };
        facts.insert("duration_seconds".into(), Value::from(duration));
        let megapixels = facts
            .get("size")
            .and_then(Value::as_str)
            .and_then(|s| s.split_once(['x', 'X']))
            .and_then(|(w, h)| Some(w.trim().parse::<f64>().ok()? * h.trim().parse::<f64>().ok()? / 1_000_000.0))
            .unwrap_or(1.0);
        facts.insert("megapixels".into(), Value::from(megapixels));
        // All the text the model reads: the prompt, the negative one where the
        // model takes it, and a system prompt among its vendor's own fields
        // (fal's Nano Banana), which may be as long.
        let negative = base.negative_prompt.as_deref().filter(|_| schema.params.contains_key("negative_prompt"));
        let system = facts.get("extra.system_prompt").and_then(Value::as_str);
        let text: usize = [Some(base.prompt.as_str()), negative, system].into_iter().flatten().map(str::len).sum();
        facts.insert(LONG_PROMPT_FACT.into(), Value::from(tokens_over_1000(text)));
        // The source clip an operation was given (`VideoExtras::source`).
        if let Some(source) = facts.remove("source") {
            if let Some(seconds) = source["duration_s"].as_f64() {
                facts.insert("source_seconds".into(), Value::from(seconds));
                facts.insert("source_seconds_started".into(), Value::from(seconds.ceil()));
            }
            if let (Some(width), Some(height)) = (source["width"].as_f64(), source["height"].as_f64()) {
                facts.insert("source_megapixels".into(), Value::from(width * height / 1_000_000.0));
            }
        }
        Self(facts)
    }

    fn get(&self, name: &str) -> Option<&Value> {
        self.0.get(name)
    }

    fn number(&self, name: &str) -> f64 {
        self.get(name).and_then(Value::as_f64).unwrap_or(0.0)
    }
}

/// A param's declared default, as a request would send it.
pub(crate) fn param_default(spec: &ParamSpec) -> Option<Value> {
    match spec {
        ParamSpec::Bool(s) => s.default.map(Value::from),
        ParamSpec::Int(s) => s.default.map(Value::from),
        ParamSpec::Float(s) => s.default.map(Value::from),
        ParamSpec::String(s) => s.default.clone().map(Value::from),
        ParamSpec::AspectRatio(s) => s.default.clone().map(Value::from),
        ParamSpec::StringArray(s) if !s.default.is_empty() => Some(Value::from(s.default.clone())),
        _ => None,
    }
}

/// The bounds a rule may name instead of one value: a range of a numeric
/// fact, such as `megapixels: { gt: 1.048576, lte: 4.194304 }`.
pub const RANGE_BOUNDS: &[&str] = &["gt", "gte", "lt", "lte"];

/// Whether a fact has the value a rule asks for: equal (numbers by value),
/// present at all for `"*"`, or a number inside every bound of a range.
fn matches(fact: Option<&Value>, want: &Value) -> bool {
    match (fact, want) {
        (Some(_), Value::String(s)) if s == "*" => true,
        (Some(fact), Value::Object(range)) => fact.as_f64().is_some_and(|x| in_range(x, range)),
        (Some(Value::Number(a)), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Some(a), b) => a == b,
        (None, _) => false,
    }
}

/// `x` against every bound a range names (`gt` and `lt` exclude theirs).
fn in_range(x: f64, range: &Map<String, Value>) -> bool {
    range.iter().all(|(bound, n)| match (bound.as_str(), n.as_f64()) {
        ("gt", Some(n)) => x > n,
        ("gte", Some(n)) => x >= n,
        ("lt", Some(n)) => x < n,
        ("lte", Some(n)) => x <= n,
        _ => false,
    })
}

impl PriceRule {
    fn applies(&self, facts: &PriceFacts) -> bool {
        self.when.iter().all(|(name, want)| matches(facts.get(name), want))
    }

    fn apply(&self, price: f64, facts: &PriceFacts) -> f64 {
        if let Some(usd) = self.usd {
            usd
        } else if let Some(rate) = self.per_second_usd {
            rate * facts.number("duration_seconds")
        } else if let Some(rate) = self.per_megapixel_usd {
            rate * facts.number("megapixels")
        } else if let (Some(rate), Some(list)) = (self.per_item_usd, self.per_item.as_deref()) {
            rate * facts.number(list)
        } else if let (Some(rate), Some(list)) = (self.add_per_item_usd, self.per_item.as_deref()) {
            price + rate * facts.number(list)
        } else if let Some(k) = self.multiply {
            price * k
        } else if let Some(anchor) = self.multiply_per_megapixel_above {
            price * (facts.number("megapixels") / anchor).max(1.0)
        } else if let Some(usd) = self.add_usd {
            price + usd
        } else {
            price
        }
    }

    /// How many effects the rule names: exactly one is valid.
    pub fn effects(&self) -> usize {
        [
            self.usd,
            self.per_second_usd,
            self.per_megapixel_usd,
            self.per_item_usd,
            self.add_per_item_usd,
            self.multiply,
            self.multiply_per_megapixel_above,
            self.add_usd,
        ]
        .iter()
        .filter(|e| e.is_some())
        .count()
    }
}

/// What a request costs before it runs: its unit price × the outputs it asks
/// for — an image model's `n`, else one (a multiview call, a video, a mesh).
/// `params` is the validated request or the extras built from it, serialised.
pub fn request_price_usd(schema: &ModelSchema, base: &BaseGenerationRequest, params: &Value) -> f64 {
    let units = if schema.media_type == super::MediaType::Image && schema.task != super::ModelTask::Multiview { f64::from(base.n.max(1)) } else { 1.0 };
    unit_price_usd(schema, &PriceFacts::new(schema, base, params)) * units
}

/// A request with no params of its own — a segmentation (PixelGenie L7) —
/// priced by its row alone: the quote, the reservation and the charge.
pub fn row_price_usd(schema: &ModelSchema) -> f64 {
    unit_price_usd(schema, &PriceFacts::new(schema, &ASKS_FOR_NOTHING, &Value::Null))
}

/// Whether the price follows the clip a video operation is given, so a quote
/// reads and measures the clip as the generation does: a rule reads one of its
/// facts, or the seconds of a model with no length of its own to ask for,
/// which makes a clip as long as its source.
pub fn priced_by_source(schema: &ModelSchema) -> bool {
    let keeps_its_length = !schema.params.contains_key("duration_seconds");
    schema.params.contains_key("source_video")
        && schema.pricing.variable_pricing.iter().any(|rule| {
            let seconds = rule.per_second_usd.map(|_| "duration_seconds");
            rule.when
                .keys()
                .map(String::as_str)
                .chain(rule.per_item.as_deref())
                .chain(seconds)
                .any(|fact| SOURCE_FACTS.contains(&fact) || (keeps_its_length && fact == "duration_seconds"))
        })
}

/// How a video model's price follows the length of its clip, at its other
/// defaults: `base_cost_usd` alone doesn't say that it is for 30 seconds of one
/// model and 5 of the next.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ByLength {
    /// What a second costs, where every length the model makes costs that times
    /// its seconds. Where a clip is as long as its source, a second of that.
    pub usd_per_second: Option<f64>,
    /// How many seconds `base_cost_usd` is for, where another length costs
    /// something else.
    pub default_seconds: Option<f64>,
}

/// [`ByLength`] of `schema`: nothing for a price that is the same whatever the
/// length, and for anything but video.
pub fn by_length(schema: &ModelSchema) -> ByLength {
    const SAME: f64 = 1e-6;
    let takes = |param: &str| schema.params.get(param);
    let (own, source) = (takes("duration_seconds"), takes("source_video"));
    if schema.media_type != super::MediaType::Video || schema.pricing.variable_pricing.is_empty() || (own.is_none() && source.is_none()) {
        return ByLength::default();
    }
    let usual = crate::capabilities::resolve_duration_seconds(schema, None);
    // Between two lengths that no rule tells apart the price is a straight line,
    // so its ends and the usual length say all of it.
    let told_apart =
        schema.pricing.variable_pricing.iter().any(|rule| rule.when.keys().any(|fact| fact == "duration_seconds" || SOURCE_FACTS.contains(&fact.as_str())));
    let within = |min: f64, max: f64| -> Vec<f64> {
        if told_apart {
            (min.ceil() as i64..=max.floor() as i64).map(|s| s as f64).chain([min, max]).collect()
        } else {
            vec![min, usual, max]
        }
    };
    let lengths = match own {
        Some(ParamSpec::Int(s)) if !s.values.is_empty() => s.values.iter().map(|v| *v as f64).collect(),
        Some(ParamSpec::Float(s)) if !s.values.is_empty() => s.values.clone(),
        Some(ParamSpec::Int(s)) => within(s.min.unwrap_or(1) as f64, s.max.map_or(2.0 * usual, |max| max as f64)),
        Some(ParamSpec::Float(s)) => within(s.min.unwrap_or(1.0), s.max.unwrap_or(2.0 * usual)),
        _ => within(1.0, 30.0),
    };
    let mut facts = PriceFacts::new(schema, &ASKS_FOR_NOTHING, &Value::Null);
    let mut price_of = |seconds: f64| {
        facts.0.insert("duration_seconds".into(), Value::from(seconds));
        if own.is_none() {
            for fact in ["source_seconds", "source_seconds_started"] {
                facts.0.insert(fact.into(), Value::from(seconds));
            }
        }
        unit_price_usd(schema, &facts)
    };
    let at_the_usual = price_of(usual);
    let prices: Vec<(f64, f64)> = lengths.into_iter().map(|seconds| (seconds, price_of(seconds))).collect();
    let several = prices.iter().any(|(seconds, _)| (seconds - usual).abs() > SAME);
    if several && prices.iter().all(|(_, price)| (price - at_the_usual).abs() < SAME) {
        return ByLength::default();
    }
    // An extension's price has a second of the source in it too, which the base
    // price counts and no length of its own does.
    let whole = own.is_none() || (at_the_usual - schema.pricing.base_cost_usd).abs() < SAME;
    let rate = at_the_usual / usual;
    let evenly = whole && rate > 0.0 && prices.iter().all(|(seconds, price)| (price - rate * seconds).abs() < SAME);
    ByLength {
        // A price is written to a billionth: 0.246, not 0.24599999999999997.
        usd_per_second: evenly.then(|| (rate * 1e9).round() / 1e9),
        default_seconds: own.is_some().then_some(usual),
    }
}

/// A request that leaves everything to the model.
static ASKS_FOR_NOTHING: std::sync::LazyLock<BaseGenerationRequest> =
    std::sync::LazyLock::new(|| serde_json::from_value(serde_json::json!({ "model": "" })).expect("only the model is required"));

/// The vendor's price for one output of this request.
pub fn unit_price_usd(schema: &ModelSchema, facts: &PriceFacts) -> f64 {
    schema
        .pricing
        .variable_pricing
        .iter()
        .filter(|rule| rule.applies(facts))
        .fold(schema.pricing.base_cost_usd, |price, rule| rule.apply(price, facts))
        .max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(params: &str, rules: &str) -> ModelSchema {
        row_of("video", params, rules)
    }

    fn row_of(media: &str, params: &str, rules: &str) -> ModelSchema {
        let caps = if media == "image" { "text_to_image" } else { "text_to_video" };
        let yaml = format!(
            r#"
models:
  - id: x/m
    provider: x
    media_type: {media}
    display_name: M
    pricing:
      base_cost_usd: 0.5
      variable_pricing:
{rules}
    capabilities: {{ {caps}: true }}
    prompt: {{ required: true }}
    params:
{params}
    extra_allowlist: [addons]
    extra_params:
      addons: {{ kind: string }}
"#
        );
        crate::capabilities::CapabilityRegistry::from_yaml_strs(&[("t.yaml", &yaml)]).unwrap().get("x/m").unwrap().clone()
    }

    fn base(extra: Value, refs: Value) -> BaseGenerationRequest {
        serde_json::from_value(json!({ "model": "x/m", "prompt": "p", "extra": extra, "reference_images": refs })).unwrap()
    }

    fn price(m: &ModelSchema, params: Value) -> f64 {
        unit_price_usd(m, &PriceFacts::new(m, &base(Value::Null, json!([])), &params))
    }

    const VIDEO_PARAMS: &str =
        "      duration_seconds: { kind: float, min: 1, max: 10, default: 5 }\n      resolution: { kind: string, enum_values: [720p, 1080p], default: 720p }";

    #[test]
    fn a_per_second_rate_follows_the_clip_and_its_resolution() {
        let m = row(VIDEO_PARAMS, "        - { per_second_usd: 0.1 }\n        - { when: { resolution: 1080p }, per_second_usd: 0.2 }");
        assert!((price(&m, json!({})) - 0.5).abs() < 1e-9, "the default 5 s at 720p");
        assert!((price(&m, json!({ "duration_seconds": 8.0 })) - 0.8).abs() < 1e-9);
        assert!((price(&m, json!({ "duration_seconds": 8.0, "resolution": "1080p" })) - 1.6).abs() < 1e-9);
    }

    /// A vendor that prices by what the request sends (Kling: image-to-image
    /// costs double; Vidu: reference-to-video has its own table) names the
    /// references: `references` counts them all, `references.<role>` one role.
    #[test]
    fn a_rule_can_name_the_references_a_request_sends() {
        let yaml = r#"
models:
  - id: x/m
    provider: x
    media_type: video
    display_name: M
    pricing:
      base_cost_usd: 0.2
      variable_pricing:
        - { when: { references: '*' }, usd: 0.3 }
        - { when: { references.reference: '*' }, usd: 0.4 }
    capabilities: { text_to_video: true, image_to_video: true }
    prompt: { required: true }
    params: {}
    ref_inputs:
      max_total: 3
      default_role: first_frame
      provider_format: { form: url }
      roles:
        first_frame: { required: false, min_count: 0, max_count: 1 }
        reference: { required: false, min_count: 0, max_count: 2 }
"#;
        let m = crate::capabilities::CapabilityRegistry::from_yaml_strs(&[("t.yaml", yaml)]).unwrap().get("x/m").unwrap().clone();
        let with = |refs: Value| unit_price_usd(&m, &PriceFacts::new(&m, &base(Value::Null, refs), &json!({})));
        assert!((with(json!([])) - 0.2).abs() < 1e-9, "none sent");
        let frame = json!([{ "type": "url", "value": "https://x/a.png" }]);
        assert!((with(frame) - 0.3).abs() < 1e-9, "a start frame (the default role)");
        let reference = json!([{ "type": "url", "value": "https://x/a.png", "role": "reference" }]);
        assert!((with(reference) - 0.4).abs() < 1e-9, "a reference");
    }

    #[test]
    fn values_multipliers_and_add_ons_apply_in_order() {
        let m = row(
            "      texture: { kind: bool, default: false }\n      pbr: { kind: bool, default: false }\n      target_polycount: { kind: int, min: 1, max: 9 }",
            "        - { when: { texture: true }, multiply: 3 }\n        - { when: { pbr: true }, add_usd: 0.15 }\n        - { when: { target_polycount: '*' }, add_usd: 0.15 }\n        - { when: { extra.addons: HighPack }, multiply: 2 }",
        );
        assert!((price(&m, json!({})) - 0.5).abs() < 1e-9);
        assert!((price(&m, json!({ "texture": true })) - 1.5).abs() < 1e-9);
        assert!((price(&m, json!({ "texture": true, "pbr": true, "target_polycount": 5 })) - 1.8).abs() < 1e-9);
        let extra = unit_price_usd(&m, &PriceFacts::new(&m, &base(json!({ "addons": "HighPack" }), json!([])), &json!({})));
        assert!((extra - 1.0).abs() < 1e-9, "{extra}");
    }

    #[test]
    fn a_per_megapixel_rate_reads_the_size_and_an_item_rate_counts_its_list() {
        let m = row_of("image", "      size: { kind: size, mode: enum, values: [[1024, 1024], [2048, 1024]] }", "        - { per_megapixel_usd: 0.04 }");
        assert!((price(&m, json!({})) - 0.04).abs() < 1e-9, "1 MP when no size is sent");
        assert!((price(&m, json!({ "size": "2048x1024" })) - 0.04 * 2.097152).abs() < 1e-9);
        let m = row("      {}", "        - { per_item_usd: 0.1, per_item: animations }");
        assert!((price(&m, json!({ "animations": [{ "name": "a" }, { "name": "b" }, { "name": "c" }] })) - 0.3).abs() < 1e-9);
        let m = row("      {}", "        - { when: { views: '*' }, add_usd: 0.15 }");
        let views = unit_price_usd(&m, &PriceFacts::new(&m, &base(Value::Null, json!([{ "type": "url", "value": "u", "role": "view-front" }])), &json!({})));
        assert!((views - 0.65).abs() < 1e-9, "{views}");
    }

    /// A vendor that bills by pixel tier ("billed at the smallest
    /// `resolution` with at least as many pixels") or by a size band ("Up to
    /// 2.61 million pixels"): a rule may name a range of a numeric fact —
    /// `gt`, `gte`, `lt`, `lte`, alone or together — instead of one value.
    #[test]
    fn a_rule_can_name_a_range_of_a_numeric_fact() {
        let m = row_of(
            "image",
            "      size: { kind: size, mode: freeform, min_width: 16, max_width: 8192, min_height: 16, max_height: 8192 }",
            "        - { when: { size: '*', megapixels: { gt: 1.048576, lte: 4.194304 } }, usd: 0.7 }\n        - { when: { size: '*', megapixels: { gt: 4.194304 } }, usd: 0.9 }\n        - { when: { size: '*', megapixels: { lt: 0.5 } }, usd: 0.2 }\n        - { when: { size: '*', megapixels: { gte: 16.0 } }, usd: 1.5 }",
        );
        let at = |size: &str| price(&m, json!({ "size": size }));
        assert!((price(&m, json!({})) - 0.5).abs() < 1e-9, "no size: the base");
        assert!((at("1024x1024") - 0.5).abs() < 1e-9, "gt excludes its bound");
        assert!((at("1056x1024") - 0.7).abs() < 1e-9);
        assert!((at("2048x2048") - 0.7).abs() < 1e-9, "lte includes its bound");
        assert!((at("2080x2048") - 0.9).abs() < 1e-9);
        assert!((at("512x512") - 0.2).abs() < 1e-9, "lt");
        assert!((at("4000x4000") - 1.5).abs() < 1e-9, "gte includes its bound");
    }

    /// OpenAI bills a larger image by its output tokens, which grow with its
    /// pixels: the price scales past the anchor size, never below it.
    #[test]
    fn a_megapixel_multiplier_scales_an_image_larger_than_its_anchor() {
        let m = row_of(
            "image",
            "      size: { kind: size, mode: freeform, min_width: 16, max_width: 4096, min_height: 16, max_height: 4096 }",
            "        - { multiply_per_megapixel_above: 1.048576 }",
        );
        let at = |size: &str| price(&m, json!({ "size": size }));
        assert!((at("2048x2048") - 4.0 * at("1024x1024")).abs() < 1e-9, "{} vs {}", at("2048x2048"), at("1024x1024"));
        assert!((at("512x512") - at("1024x1024")).abs() < 1e-9, "never below the anchor");
        assert!((price(&m, json!({})) - at("1024x1024")).abs() < 1e-9, "no size is the anchor");
    }

    /// A video operation: `row`, but working on a source clip.
    fn operation(params: &str, rules: &str) -> ModelSchema {
        let yaml = format!(
            r#"
models:
  - id: x/m
    provider: x
    media_type: video
    task: video_edit
    display_name: M
    pricing:
      base_cost_usd: 0.5
      variable_pricing:
{rules}
    capabilities: {{}}
    prompt: {{ required: true }}
    params:
      source_video: {{ kind: source_video, formats: [mp4] }}
{params}
"#
        );
        crate::capabilities::CapabilityRegistry::from_yaml_strs(&[("t.yaml", &yaml)]).unwrap().get("x/m").unwrap().clone()
    }

    const EXTENDS: &str =
        "      duration_seconds: { kind: int, min: 2, max: 10, default: 6 }\n      resolution: { kind: string, enum_values: [480p, 720p], default: 480p }";

    /// A vendor that bills the clip it is given beside the one it makes. fal's
    /// own example for Grok Imagine: "a 6-second 480p video from a 6-second
    /// input costs $0.36".
    #[test]
    fn a_rule_adds_a_rate_over_the_source_clips_seconds() {
        let m = operation(EXTENDS, "        - { per_second_usd: 0.05 }\n        - { when: { resolution: 720p }, per_second_usd: 0.07 }\n        - { add_per_item_usd: 0.01, per_item: source_seconds }");
        let of = |source: f64, seconds: f64, resolution: &str| {
            price(&m, json!({ "duration_seconds": seconds, "resolution": resolution, "source": { "duration_s": source } }))
        };
        assert!((of(6.0, 6.0, "480p") - 0.36).abs() < 1e-9);
        assert!((of(12.5, 10.0, "720p") - 0.825).abs() < 1e-9, "10 × $0.07 + 12.5 × $0.01, the source's fraction included");
    }

    /// Luma bills "per started source second".
    #[test]
    fn a_started_second_of_the_source_counts_whole() {
        let m = operation("", "        - { per_item_usd: 0.06, per_item: source_seconds_started }");
        let of = |source: f64| price(&m, json!({ "source": { "duration_s": source } }));
        assert!((of(5.0) - 0.30).abs() < 1e-9, "{}", of(5.0));
        assert!((of(5.001) - 0.36).abs() < 1e-9, "{}", of(5.001));
    }

    /// xAI's edit keeps its source's size, and bills by it.
    #[test]
    fn a_rule_can_name_the_sources_size() {
        let m = operation("", "        - { usd: 0.05 }\n        - { when: { source_megapixels: { gt: 0.42 } }, usd: 0.07 }");
        let of = |w: u32, h: u32| price(&m, json!({ "source": { "duration_s": 1.0, "width": w, "height": h } }));
        assert_eq!((of(854, 480), of(480, 854), of(640, 640)), (0.05, 0.05, 0.05), "480p, whatever its shape");
        assert_eq!((of(1280, 720), of(1920, 1080)), (0.07, 0.07));
    }

    #[test]
    fn an_added_rate_counts_any_fact_and_adds_nothing_for_none() {
        let m = row_of("image", "      quality: { kind: string, enum_values: [hd] }", "        - { add_per_item_usd: 0.01, per_item: references }");
        let of = |n: usize| {
            let refs: Vec<Value> = (0..n).map(|_| json!({ "type": "url", "value": "a" })).collect();
            unit_price_usd(&m, &PriceFacts::new(&m, &base(Value::Null, Value::from(refs)), &json!({})))
        };
        assert!((of(0) - 0.5).abs() < 1e-9 && (of(3) - 0.53).abs() < 1e-9, "{} {}", of(0), of(3));
    }

    /// A vendor that bills by the token bills the text it is sent too. A
    /// prompt's first 1,000 tokens are part of a row's base price; what is past
    /// them is counted, a token to every four bytes.
    #[test]
    fn a_prompts_tokens_past_the_first_thousand_can_be_charged() {
        let rule = "        - { add_per_item_usd: 0.000005, per_item: prompt_tokens_over_1000 }";
        let m = row_of("image", "      negative_prompt: { kind: string }", rule);
        let of = |row: &ModelSchema, request: Value| {
            let mut whole = json!({ "model": "x/m" });
            whole.as_object_mut().unwrap().extend(request.as_object().unwrap().clone());
            unit_price_usd(row, &PriceFacts::new(row, &serde_json::from_value(whole).unwrap(), &json!({}))) - 0.5
        };
        let text = |bytes: usize| "a".repeat(bytes);
        for (request, tokens) in [
            (json!({ "prompt": "a lighthouse" }), 0.0),
            (json!({ "prompt": text(4_000) }), 0.0),
            // A token begun is a token.
            (json!({ "prompt": text(4_001) }), 1.0),
            (json!({ "prompt": text(32_000) }), 7_000.0),
            // By its bytes, not its characters: "é" is two, "灯" three.
            (json!({ "prompt": "é".repeat(4_000) }), 1_000.0),
            (json!({ "prompt": "灯".repeat(4_000) }), 2_000.0),
            // The negative prompt is read as well.
            (json!({ "prompt": text(4_000), "negative_prompt": text(4_000) }), 1_000.0),
            (json!({ "prompt": text(3_000), "negative_prompt": text(1_000) }), 0.0),
            // So is a system prompt among the vendor's own fields.
            (json!({ "prompt": text(4_000), "extra": { "system_prompt": text(40_000) } }), 10_000.0),
        ] {
            let more = of(&m, request.clone());
            assert!((more - tokens * 0.000005).abs() < 1e-12, "{more} for {} bytes of request", request.to_string().len());
        }
        // A model that takes no negative prompt is sent none.
        let none = row_of("image", "      seed: { kind: seed, min: 0, max: 9 }", rule);
        assert_eq!(of(&none, json!({ "prompt": text(4_000), "negative_prompt": text(40_000) })), 0.0);
    }

    /// A quote reads the source clip only where the price needs it.
    #[test]
    fn a_row_says_whether_its_price_follows_the_source() {
        let fixed = "      duration_seconds: { kind: int, min: 2, max: 10, default: 6 }";
        for (params, rules, follows) in [
            (fixed, "        - { per_second_usd: 0.1 }\n        - { add_per_item_usd: 0.01, per_item: source_seconds }", true),
            (fixed, "        - { when: { source_megapixels: { gt: 1 } }, usd: 1 }", true),
            // The request names the length, as on Veo's extend.
            (fixed, "        - { per_second_usd: 0.1 }", false),
            (fixed, "        - { when: { duration_seconds: { gt: 5 } }, usd: 1 }", false),
            // The clip's own length is the price's.
            ("", "        - { per_second_usd: 0.1 }", true),
            ("", "        - { when: { duration_seconds: { gt: 5 } }, usd: 1 }", true),
            ("", "        - { usd: 0.1 }", false),
        ] {
            assert_eq!(priced_by_source(&operation(params, rules)), follows, "{params} {rules}");
        }
        assert!(!priced_by_source(&row(VIDEO_PARAMS, "        - { per_second_usd: 0.1 }")), "no source to follow");
    }

    /// A listing's price is for a clip of some length, which it says, and with it
    /// what a second costs where that is what the price is made of.
    #[test]
    fn a_price_says_which_length_it_is_for() {
        let whole = "      duration_seconds: { kind: int, min: 2, max: 10, default: 5 }";
        let listed = "      duration_seconds: { kind: int, min: 5, max: 10, values: [5, 10], default: 5 }";
        let one = "      duration_seconds: { kind: int, min: 5, max: 5, default: 5 }";
        let by = |usd_per_second, default_seconds| ByLength { usd_per_second, default_seconds };
        for (params, rules, wants) in [
            (whole, "        - { per_second_usd: 0.1 }", by(Some(0.1), Some(5.0))),
            // By steps that come to the same.
            (listed, "        - { usd: 0.5 }\n        - { when: { duration_seconds: 10 }, usd: 1 }", by(Some(0.1), Some(5.0))),
            (listed, "        - { usd: 0.5 }\n        - { when: { duration_seconds: 10 }, usd: 0.9 }", by(None, Some(5.0))),
            (whole, "        - { when: { duration_seconds: { gt: 5 } }, add_usd: 0.1 }", by(None, Some(5.0))),
            (whole, "        - { per_second_usd: 0.08 }\n        - { add_usd: 0.1 }", by(None, Some(5.0))),
            // Whatever its length.
            (whole, "        - { when: { resolution: 1080p }, usd: 1 }", by(None, None)),
            // One length, so that is what it costs.
            (one, "        - { usd: 0.5 }", by(Some(0.1), Some(5.0))),
        ] {
            let params = format!("{params}\n      resolution: {{ kind: string, enum_values: [720p, 1080p], default: 720p }}");
            assert_eq!(by_length(&row(&params, rules)), wants, "{rules}");
        }
        // An edit is as long as its source.
        for (params, rules, wants) in [
            ("", "        - { per_second_usd: 0.05 }\n        - { add_per_item_usd: 0.01, per_item: source_seconds }", by(Some(0.06), None)),
            ("", "        - { per_item_usd: 0.06, per_item: source_seconds_started }", by(Some(0.06), None)),
            ("", "        - { usd: 0.4 }", by(None, None)),
            // It makes a length of its own, and bills the source as well.
            (EXTENDS, "        - { per_second_usd: 0.05 }\n        - { add_per_item_usd: 0.01, per_item: source_seconds }", by(None, Some(6.0))),
        ] {
            assert_eq!(by_length(&operation(params, rules)), wants, "{rules}");
        }
        assert_eq!(by_length(&row_of("image", "      {}", "        - { usd: 0.4 }")), by(None, None));
    }

    /// Over the whole catalog: a rate times the usual length is the listed price, and most clips are priced by the second.
    #[test]
    fn the_catalogs_rates_come_to_its_prices() {
        let catalog = crate::capabilities::CapabilityRegistry::shipped();
        let (mut by_the_second, mut clips) = (0, 0);
        for m in catalog.all().filter(|m| m.media_type == crate::capabilities::MediaType::Video) {
            let by = by_length(m);
            clips += 1;
            by_the_second += usize::from(by.usd_per_second.is_some());
            if let (Some(rate), Some(seconds)) = (by.usd_per_second, by.default_seconds) {
                assert!((rate * seconds - m.pricing.base_cost_usd).abs() < 1e-6, "{}: {rate} × {seconds} is not {}", m.id, m.pricing.base_cost_usd);
            }
        }
        assert!(by_the_second * 3 > clips * 2, "{by_the_second} of {clips}");
    }

    #[test]
    fn a_clip_made_of_keyframes_lasts_until_its_last_one() {
        let m = row("      {}", "        - { per_second_usd: 0.1 }");
        let refs =
            json!([{ "type": "url", "value": "a", "role": "keyframe", "time_s": 0.0 }, { "type": "url", "value": "b", "role": "keyframe", "time_s": 7.0 }]);
        let p = unit_price_usd(&m, &PriceFacts::new(&m, &base(Value::Null, refs), &json!({})));
        assert!((p - 0.7).abs() < 1e-9, "{p}");
    }
}

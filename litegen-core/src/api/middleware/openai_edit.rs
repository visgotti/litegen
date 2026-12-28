//! OpenAI's way to ask for an edit, `POST /v1/images/edits`, read as the request that litegen's own image route takes. From
//! there on its checks, its limits, the hooks, the log and the answer are those of any image.
//!
//! OpenAI's clients send pictures in a form: `image`, or `image[]` for each of several, `mask`, and every other field as text.
//! Pictures by URL they send as JSON: `images: [{"image_url": "https://…"}]`. The first is the one to edit. A mask is
//! transparent where that is to change, and litegen's own is white there: so whoever reads one is told which it is
//! ([`MaterializeContext::marks`](crate::proxy::materializer::MaterializeContext::marks)).

use bytes::Bytes;
use serde_json::{json, Map, Value};

use super::body::{Multipart, Part, UnreadableBody};
use crate::capabilities::ModelSchema;
use crate::types::ReferenceImage;

/// The route's address.
pub(crate) const ROUTE: &str = "/v1/images/edits";

/// Fields of OpenAI's that are no text, and that litegen's own request doesn't have. A form doesn't say so of any.
const NOT_TEXT: [&str; 6] = ["frame_count", "frame_duration_ms", "output_compression", "partial_images", "store", "stream"];

/// The most text that a form may have beside its files. The longest prompt a model takes is a tenth of it.
const MOST_TEXT: usize = 2 * 1024 * 1024;

/// The most JSON that is read from its fields, all of them together: `extra`, the largest, may hold half as much. It takes
/// many times its text once it is read, and nothing has counted that yet.
const MOST_JSON: usize = 128 * 1024;

/// How deep a field's name may lead into an object. No field of litegen's goes half as deep, and what reads a request goes
/// down level by level.
const DEEPEST: usize = 8;

/// `form` with its request in a part of its own, as litegen's form has it. One that has such a part is litegen's already.
pub(crate) fn of_form(form: Multipart) -> Result<Multipart, UnreadableBody> {
    if form.parts.iter().any(|part| part.name == "request") {
        return Ok(form);
    }
    let text: usize = form.parts.iter().filter(|part| !is_file(part)).map(|part| part.data.len()).sum();
    if text > MOST_TEXT {
        return Err(UnreadableBody::NotMultipart(format!("the form has more than {} MiB of text beside its files", MOST_TEXT >> 20)));
    }
    let (mut request, mut pictures, mut masks, mut files) = (Map::new(), Vec::new(), Vec::new(), Vec::new());
    let mut readable = MOST_JSON;
    for part in form.parts {
        let field = part.name.split('[').next().unwrap_or_default().to_string();
        if !matches!(field.as_str(), "image" | "mask") {
            let text = String::from_utf8_lossy(&part.data);
            // A label is a text, whatever it looks like.
            let label = field == "metadata" && part.name != field;
            put(&mut request, &part.name, if label { Value::from(text) } else { value_of(&field, &text, &mut readable) });
            continue;
        }
        let picture = if is_file(&part) {
            // Several parts have one name, and a reference names one part.
            let name = format!("{field}-{}", files.len() + 1);
            files.push(Part { name: name.clone(), ..part });
            reference("blob", name.into())
        } else {
            reference("url", String::from_utf8_lossy(&part.data).into())
        };
        if field == "mask" {
            masks.push(picture)
        } else {
            pictures.push(picture)
        }
    }
    refer(&mut request, pictures, masks);
    let request =
        Part { name: "request".into(), filename: None, content_type: Some("application/json".into()), data: Bytes::from(Value::Object(request).to_string()) };
    Ok(Multipart { boundary: form.boundary, parts: std::iter::once(request).chain(files).collect() })
}

/// `request`, sent as JSON, with its pictures where litegen's own has them. What is no picture stays as it was sent.
pub(crate) fn of_json(request: &mut Value) {
    let Some(request) = request.as_object_mut() else { return };
    let mut take = |field: &str| -> Vec<Value> {
        let named = |sent: &Value| sent.is_string() || ["image_url", "file_id"].iter().any(|by| sent[by].is_string());
        match request.get(field) {
            Some(Value::Array(list)) if list.iter().all(named) => {}
            Some(one) if named(one) => {}
            _ => return Vec::new(),
        }
        let sent = match request.remove(field) {
            Some(Value::Array(list)) => list,
            one => one.into_iter().collect(),
        };
        sent.into_iter().map(picture).collect()
    };
    let (mut pictures, masks) = (take("images"), take("mask"));
    pictures.extend(take("image"));
    refer(request, pictures, masks);
}

/// A picture by its URL (`{"image_url": …}`, or the URL alone), or by the id of an upload (`{"file_id": …}`).
fn picture(mut sent: Value) -> Value {
    if sent.is_string() {
        return reference("url", sent);
    }
    let (kind, by) = if sent["image_url"].is_string() { ("url", "image_url") } else { ("upload", "file_id") };
    reference(kind, sent[by].take())
}

/// A reference to a picture. `value` may be all of it, in base64, so it is moved and never copied.
fn reference(kind: &str, value: Value) -> Value {
    Value::Object(Map::from_iter([("type".to_string(), Value::from(kind)), ("value".to_string(), value)]))
}

/// Has `request` refer to the pictures, and then to the masks.
fn refer(request: &mut Map<String, Value>, pictures: Vec<Value>, masks: Vec<Value>) {
    let masks = masks.into_iter().map(|mut mask| {
        mask["role"] = json!("mask");
        mask
    });
    let all: Vec<Value> = pictures.into_iter().chain(masks).collect();
    match request.get_mut("reference_images") {
        Some(Value::Array(own)) => own.extend(all),
        _ if all.is_empty() => {}
        _ => drop(request.insert("reference_images".into(), Value::Array(all))),
    }
}

/// Puts `value` where the name of a form's field says: `seed`, `palette[]` for one more of a list, `metadata[project]` for a
/// field of an object.
fn put(request: &mut Map<String, Value>, name: &str, value: Value) {
    let inside = name.split_once('[').and_then(|(field, rest)| Some((field, rest.strip_suffix(']')?)));
    let Some((field, path)) = inside.map(|(field, rest)| (field, rest.split("][").collect::<Vec<_>>())).filter(|(_, path)| path.len() <= DEEPEST) else {
        request.insert(name.to_string(), value);
        return;
    };
    let mut at = request.entry(field.to_string()).or_insert(Value::Null);
    for key in path {
        if key.is_empty() {
            let mut list = match at.take() {
                Value::Array(list) => list,
                _ => Vec::new(),
            };
            let next = list.len();
            list.push(Value::Null);
            *at = Value::Array(list);
            at = &mut at[next];
        } else {
            if !at.is_object() {
                *at = json!({});
            }
            at = &mut at[key];
        }
    }
    *at = value;
}

/// Whether `part` holds a file. A form's other fields come without a name for one, and as text if they say what they are.
fn is_file(part: &Part) -> bool {
    let text = |kind: &str| kind.starts_with("text/") || kind.starts_with("application/json");
    part.filename.is_some() || part.content_type.as_deref().is_some_and(|kind| !text(kind))
}

/// What `text`, sent for `field`, stands for: a number, `true`, an object, where that is what the field takes. Text that is
/// none of these stays text, so that the refusal can name the field, and so does what is longer than what is left of
/// `readable`.
fn value_of(field: &str, text: &str, readable: &mut usize) -> Value {
    let takes_text = crate::api::openapi::takes_text("ImageGenerationRequest", field).unwrap_or(!NOT_TEXT.contains(&field));
    let read = readable.checked_sub(text.len()).filter(|_| !takes_text).and_then(|left| {
        *readable = left;
        serde_json::from_str(text).ok()
    });
    read.unwrap_or_else(|| Value::String(text.to_string()))
}

/// Gives each picture that came without a role the one it has in an edit by `schema`'s model: the first is edited, and the
/// others are what the model looks at. One that doesn't tell the two apart gets all of them as what it takes.
pub(crate) fn name_the_roles(schema: &ModelSchema, refs: &mut [ReferenceImage]) {
    let has = |role: &&str| schema.ref_inputs.as_ref().is_some_and(|taken| taken.roles.contains_key(*role));
    let (first, others) = (["init", "reference"].into_iter().find(has), ["reference", "init"].into_iter().find(has));
    for (i, picture) in refs.iter_mut().filter(|r| r.role.is_none()).enumerate() {
        picture.role = if i == 0 { first } else { others }.map(str::to_string);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(name: &str, filename: Option<&str>, data: &str) -> Part {
        Part { name: name.into(), filename: filename.map(str::to_string), content_type: None, data: Bytes::from(data.to_string()) }
    }

    fn read(parts: Vec<Part>) -> (Value, Vec<String>) {
        let form = of_form(Multipart { boundary: "b".into(), parts }).unwrap();
        (form.request().unwrap(), form.parts.iter().map(|part| part.name.clone()).collect())
    }

    /// A form says of no field what it is, so litegen does: by its own document for its own fields, and by name for
    /// OpenAI's others. What can't be read as what it should be stays as it came, for the refusal to name.
    #[test]
    fn a_forms_fields_are_read_as_what_they_are() {
        let (request, parts) = read(vec![
            part("model", None, "openai/gpt-image-2.6-flare"),
            part("prompt", None, "7"),
            part("n", None, "1"),
            part("seed", None, "soon"),
            part("strict", None, "false"),
            part("output_compression", None, "80"),
            part("stream", None, "false"),
            part("user", None, "42"),
            part("metadata", None, r#"{"job":"7"}"#),
            part("metadata[version]", None, "8"),
            part("palette[]", None, "#ff0000"),
            part("palette[]", None, "#00ff00"),
            part("region[x]", None, "5"),
            part("region[w]", None, "20"),
            part("extra", None, "none"),
            part("extra[tags][][name]", None, "x"),
            part("image[]", Some("a.png"), "one"),
            part("mask", Some("m.png"), "two"),
            part("image[]", Some("b.png"), "three"),
        ]);
        assert_eq!(
            request,
            json!({
                "model": "openai/gpt-image-2.6-flare", "prompt": "7", "n": 1, "seed": "soon", "strict": false, "output_compression": 80, "stream": false,
                "user": "42", "metadata": { "job": "7", "version": "8" }, "palette": ["#ff0000", "#00ff00"],
                "region": { "x": 5, "w": 20 }, "extra": { "tags": [{ "name": "x" }] },
                "reference_images": [
                    { "type": "blob", "value": "image-1" }, { "type": "blob", "value": "image-3" }, { "type": "blob", "value": "mask-2", "role": "mask" },
                ],
            })
        );
        assert_eq!(parts, ["request", "image-1", "mask-2", "image-3"]);
    }

    /// What is read from the fields is bounded before it is read: no matter how many there are.
    #[test]
    fn the_json_of_a_forms_fields_is_bounded() {
        let long = format!("[\"{}\"]", "a".repeat(60 * 1024));
        let (request, _) = read(["extra", "layout", "region"].map(|name| part(name, None, &long)).into());
        assert!(request["extra"].is_array() && request["layout"].is_array() && request["region"].is_string());
    }

    /// Such a name is no way into litegen's, so that it stays the field's name, which the refusal then has.
    #[test]
    fn a_name_that_leads_too_deep_or_nowhere_is_a_fields_name() {
        for name in [&format!("a{}", "[b]".repeat(100_000)), "a[b", "a]b[", "a[b]c"] {
            let (request, _) = read(vec![part(name, None, "x")]);
            assert_eq!(request, json!({ name: "x" }));
        }
    }

    #[test]
    fn a_form_with_a_request_in_it_is_litegens_own() {
        let own = vec![part("request", None, r#"{"model":"m"}"#), part("photo", Some("a.png"), "one")];
        assert_eq!(read(own), (json!({ "model": "m" }), vec!["request".to_string(), "photo".to_string()]));
        let endless = Multipart { boundary: "b".into(), parts: vec![part("prompt", None, &"a".repeat(MOST_TEXT + 1))] };
        assert_eq!(of_form(endless).unwrap_err().code(), "malformed_multipart");
    }

    #[test]
    fn json_names_its_pictures_by_url_or_by_upload() {
        let read = |mut request: Value| {
            of_json(&mut request);
            request
        };
        assert_eq!(
            read(json!({ "prompt": "p", "images": [{ "image_url": "https://x/a.png" }, { "file_id": "u-1" }], "mask": { "image_url": "https://x/m.png" } })),
            json!({ "prompt": "p", "reference_images": [
                { "type": "url", "value": "https://x/a.png" }, { "type": "upload", "value": "u-1" }, { "type": "url", "value": "https://x/m.png", "role": "mask" },
            ] })
        );
        assert_eq!(read(json!({ "image": "https://x/a.png" })), json!({ "reference_images": [{ "type": "url", "value": "https://x/a.png" }] }));
        // What is no picture is left for the refusal to name, and litegen's own request as it is.
        for as_it_is in
            [json!({ "images": [7] }), json!({ "images": 7, "mask": {} }), json!({ "reference_images": [{ "type": "url", "value": "u" }] }), json!([1])]
        {
            assert_eq!(read(as_it_is.clone()), as_it_is);
        }
    }
}

//! Which files litegen kept for a generation, and where each one is.
//!
//! A row's `metadata.assets` names them by the URL each was given. A URL stops
//! naming its file once litegen's address changes (`server.public_base_url`, a
//! bucket's endpoint, its `custom_public_url`), so beside it the row records
//! the file's [`Place`]: the store that has it and its key there. Rows from
//! before places were recorded have the URL alone.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{image_format, FileNames, ImageStorage, ImageStoreError};
use crate::types::{Generation, GenerationAsset};
use crate::util::content::{image_size, sha256_hex};

/// Where an asset's [`Place`] is in `metadata.assets[]`. It names the bucket a
/// file is in, which is not its caller's business: [`hand_out`] leaves it out.
const PLACE: &str = "place";

/// Where a file is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    /// The store that has it, as it names itself ([`ImageStorage::id`]).
    pub store: String,
    /// Its key there.
    pub key: String,
}

/// A file litegen kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptFile {
    /// The URL it was given when it was stored.
    pub url: String,
    pub place: Option<Place>,
}

impl KeptFile {
    /// The file at `key` in `store`, which gave it `url`.
    pub fn at(store: &dyn ImageStorage, key: &str, url: &str) -> Self {
        Self { url: url.to_string(), place: store.id().map(|store| Place { store, key: key.to_string() }) }
    }

    /// The file `store` gave `url`.
    pub fn stored(store: &dyn ImageStorage, url: &str) -> Self {
        match store.key_of(url) {
            Some(key) => Self::at(store, &key, url),
            None => Self { url: url.to_string(), place: None },
        }
    }

    /// The file that the row of `gen` names by `url`.
    pub fn of(gen: &Generation, url: &str) -> Self {
        let named = kept_files(gen.result_url.as_deref(), gen.metadata.as_ref()).into_iter().find(|file| file.url == url);
        named.unwrap_or_else(|| Self { url: url.to_string(), place: None })
    }

    /// Whether this is the file at `key`, in whichever store it is.
    pub fn has_key(&self, key: &str) -> bool {
        match &self.place {
            Some(place) => place.key == key,
            None => path_of(&self.url).strip_suffix(key).is_some_and(|before| before.ends_with('/')),
        }
    }
}

/// Keep `image`, the `index`th of the generation whose files are called
/// `names`, in `store`. What the generation's row says of it.
pub async fn keep_image(
    store: &dyn ImageStorage,
    names: &FileNames,
    index: usize,
    image: &bytes::Bytes,
    content_type: &str,
) -> Result<GenerationAsset, ImageStoreError> {
    let format = image_format(content_type);
    let url = store.put(&names.key(&format!("image_{index}"), format), image, content_type).await?;
    let (width, height) = image_size(image).unzip();
    Ok(GenerationAsset {
        index: index as u32,
        kind: "image".into(),
        format: format.into(),
        url,
        expires_at: None,
        size_bytes: Some(image.len() as u64),
        sha256: Some(crate::util::blocking::cpu_heavy(image.len(), || sha256_hex(image))),
        width,
        height,
        duration_s: None,
        fps: None,
        has_audio: None,
        kept: true,
    })
}

/// Record on each asset of `metadata` that `store` holds where it is there.
pub fn record_places(metadata: &mut Value, store: &dyn ImageStorage) {
    let assets = metadata.get_mut("assets").and_then(Value::as_array_mut).into_iter().flatten();
    for asset in assets.filter_map(Value::as_object_mut).filter(|a| a.get("kept") != Some(&Value::Bool(false))) {
        let place = asset.get("url").and_then(Value::as_str).and_then(|url| KeptFile::stored(store, url).place);
        if let Some(place) = place {
            asset.insert(PLACE.into(), serde_json::json!(place));
        }
    }
}

/// What of a row's `metadata` is told: what was asked for, for whom and with
/// what, and the files that were made. The rest of it is litegen's own paper:
/// how the job goes on (`image_job`, `stage_context`, `delivery`), whose key it
/// runs on (`vendor_key`, `vendor_account`), who is at work on it (`leases`),
/// what it is charged to (`billing`). A note that isn't named here is told to
/// nobody, so a new one need not be thought of.
const TOLD: [&str; 6] = ["request", "end_user", "source", "segments", "keep_outputs", "assets"];

/// A row's `metadata` as an answer and a webhook carry it: what is [`TOLD`],
/// without its files' places. Serde's `serialize_with` of the one type that rows
/// go out as.
pub(crate) fn hand_out<S: serde::Serializer>(metadata: &Option<Value>, serializer: S) -> Result<S::Ok, S::Error> {
    let Some(Value::Object(noted)) = metadata else { return metadata.serialize(serializer) };
    let told = noted.iter().filter(|(name, _)| TOLD.contains(&name.as_str()));
    serializer.collect_map(told.map(|(name, value)| (name, if name == "assets" { Cow::Owned(without_places(value.clone())) } else { Cow::Borrowed(value) })))
}

fn without_places(mut assets: Value) -> Value {
    for asset in assets.as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut) {
        asset.remove(PLACE);
    }
    assets
}

/// The body of a webhook, `sent` once and kept since, as an answer shows it.
/// Earlier versions sent a row with litegen's notes in it: those are told to
/// nobody here either. Any other body is shown as it went out, to the letter.
/// Serde's `serialize_with` of the one type that deliveries go out as.
pub(crate) fn hand_out_sent<S: serde::Serializer>(sent: &str, serializer: S) -> Result<S::Ok, S::Error> {
    let without_notes = || {
        let mut row: Value = serde_json::from_str(sent).ok()?;
        let metadata = row.get_mut("metadata")?.as_object_mut()?;
        let noted = metadata.len();
        metadata.retain(|name, _| TOLD.contains(&name.as_str()));
        (metadata.len() < noted).then(|| row.to_string())
    };
    serializer.serialize_str(without_notes().as_deref().unwrap_or(sent))
}

/// The files litegen kept for a generation, from its row's `result_url` and
/// `metadata`: each recorded asset that isn't `kept: false`; for a row that
/// records none (from before litegen kept results, or whose metadata isn't
/// JSON), its one `result_url`, unless it kept nothing
/// (`keep_outputs: false`). Each once. What a delete, a retention or its org's
/// or app's delete must delete, however the job ended.
pub fn kept_files(result_url: Option<&str>, metadata: Option<&Value>) -> Vec<KeptFile> {
    let assets = metadata.and_then(|m| m.get("assets")).and_then(Value::as_array).filter(|a| !a.is_empty());
    let mut files: Vec<KeptFile> = Vec::new();
    let Some(assets) = assets else {
        let kept_nothing = metadata.and_then(|m| m.get("keep_outputs")) == Some(&Value::Bool(false));
        let url = result_url.filter(|url| !kept_nothing && !url.is_empty());
        return url.map(|url| KeptFile { url: url.to_string(), place: None }).into_iter().collect();
    };
    for asset in assets.iter().filter(|a| a.get("kept") != Some(&Value::Bool(false))) {
        let Some(url) = asset.get("url").and_then(Value::as_str).filter(|url| !url.is_empty()) else { continue };
        if !files.iter().any(|f| f.url == url) {
            let place = asset.get(PLACE).and_then(|p| Place::deserialize(p).ok());
            files.push(KeptFile { url: url.to_string(), place });
        }
    }
    files
}

/// Which of `stores` has `file`, kept for generation `id`, and its key there;
/// `None` when none has. When a store can't say, that is an error: a file
/// nobody could look for isn't gone.
///
/// The place its row records settles it. Without one, a store that knows its
/// URL has it. A file neither finds may still be in one of them, under the
/// same key: in a bucket that got another endpoint or CDN, or copied to
/// another store. So it is looked for there.
pub async fn locate<'a>(stores: &[&'a dyn ImageStorage], id: &str, file: &KeptFile) -> Result<Option<(&'a dyn ImageStorage, String)>, ImageStoreError> {
    let keys = match &file.place {
        Some(place) => {
            if let Some(store) = stores.iter().find(|s| s.id().as_ref() == Some(&place.store)) {
                return Ok(Some((*store, place.key.clone())));
            }
            vec![place.key.clone()]
        }
        None => {
            if let Some(found) = stores.iter().find_map(|s| Some((*s, s.key_of(&file.url)?))) {
                return Ok(Some(found));
            }
            keys_in(&file.url, id)
        }
    };
    for key in keys {
        for store in stores {
            if store.has(&key).await? {
                return Ok(Some((*store, key)));
            }
        }
    }
    Ok(None)
}

/// The keys `url` may have been given for: each end of its path that is one of
/// litegen's by its own name, starting `litegen/` or naming the generation
/// `id`. Nothing else in a store may be taken for litegen's file.
fn keys_in(url: &str, id: &str) -> Vec<String> {
    let path = path_of(url);
    let ends = path.match_indices('/').map(|(at, _)| &path[at + 1..]);
    ends.filter(|end| end.starts_with("litegen/") || end.split('/').rev().skip(1).any(|dir| dir == id)).map(str::to_string).collect()
}

/// `url` without its query and fragment, from the slash that ends its host.
fn path_of(url: &str) -> &str {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let host = path.split_once("://").map_or(path, |(_, rest)| rest);
    host.find('/').map_or("", |at| &host[at..])
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;
    use serde_json::json;
    use std::collections::BTreeMap;

    /// A store called `name` at `address` with files in it. `down`: it answers nothing.
    struct Shelf {
        name: Option<&'static str>,
        address: &'static str,
        files: std::sync::Mutex<BTreeMap<String, bytes::Bytes>>,
        down: bool,
    }

    impl Shelf {
        fn new(name: Option<&'static str>, address: &'static str, files: &[&str]) -> Self {
            let files = files.iter().map(|key| (key.to_string(), bytes::Bytes::from_static(b"x"))).collect();
            Self { name, address, files: std::sync::Mutex::new(files), down: false }
        }
    }

    #[async_trait::async_trait]
    impl ImageStorage for Shelf {
        async fn put(&self, key: &str, bytes: &bytes::Bytes, _: &str) -> Result<String, ImageStoreError> {
            self.files.lock().unwrap().insert(key.into(), bytes.clone());
            Ok(format!("{}/{key}", self.address))
        }
        async fn delete(&self, key: &str) -> Result<(), ImageStoreError> {
            self.files.lock().unwrap().remove(key);
            Ok(())
        }
        async fn get(&self, key: &str) -> Result<Option<(bytes::Bytes, String)>, ImageStoreError> {
            if self.down {
                return Err(ImageStoreError::UploadFailed("S3 GET returned HTTP 503".into()));
            }
            Ok(self.files.lock().unwrap().get(key).map(|b| (b.clone(), "image/png".into())))
        }
        fn id(&self) -> Option<String> {
            self.name.map(str::to_string)
        }
        fn key_of(&self, url: &str) -> Option<String> {
            url.strip_prefix(self.address)?.strip_prefix('/').map(str::to_string)
        }
    }

    fn file(url: &str, place: Option<(&str, &str)>) -> KeptFile {
        KeptFile { url: url.into(), place: place.map(|(store, key)| Place { store: store.into(), key: key.into() }) }
    }

    /// Where `locate` finds `file` of generation `g1`: the store's address and the key.
    async fn found(stores: &[&Shelf], file: &KeptFile) -> Result<Option<(String, String)>, String> {
        let shelves: Vec<&dyn ImageStorage> = stores.iter().map(|s| *s as &dyn ImageStorage).collect();
        let at = locate(&shelves, "g1", file).await.map_err(|e| e.to_string())?;
        Ok(at.map(|(store, key)| {
            let which = stores.iter().find(|s| std::ptr::addr_eq(**s, store)).unwrap();
            (which.address.to_string(), key)
        }))
    }

    /// A file is found by where it is, whatever its store's address was when it was stored.
    #[tokio::test]
    async fn a_file_is_found_by_its_place_then_by_its_url_then_by_its_name() {
        let key = "litegen/3d/g1/model.glb";
        let theirs = Shelf::new(Some("s3:theirs"), "https://their.example", &[]);
        let ours = Shelf::new(Some("local"), "https://new.example", &[key]);
        let here = Some(("https://new.example".to_string(), key.to_string()));
        for (what, kept, want) in [
            ("by its place, at an address nobody knows", file("https://old.example/a/b.glb", Some(("local", key))), here.clone()),
            ("by its URL", file(&format!("https://new.example/{key}"), None), here.clone()),
            ("by its name, stored at an older address", file(&format!("https://old.example/files/{key}?v=1"), None), here.clone()),
            ("by its key, once another store had it", file("https://old.example/x", Some(("s3:former", key))), here.clone()),
            ("not when its key is in none of them", file(&format!("https://old.example/{key}"), Some(("s3:former", "litegen/3d/g1/other.glb"))), None),
            ("not a vendor's file", file("https://cdn.vendor.example/output/model.glb", None), None),
        ] {
            assert_eq!(found(&[&theirs, &ours], &kept).await, Ok(want), "{what}");
        }
        // An app's bucket with a prefix of its own: the generation's id names the key.
        let bucket = Shelf::new(Some("s3:theirs"), "https://their.example", &["renders/g1/video.mp4"]);
        let kept = file("https://former-cdn.example/renders/g1/video.mp4", None);
        assert_eq!(found(&[&bucket, &ours], &kept).await, Ok(Some(("https://their.example".into(), "renders/g1/video.mp4".into()))));
        // `video.mp4` alone could be anyone's.
        let bucket = Shelf::new(Some("s3:theirs"), "https://their.example", &["video.mp4", "g1"]);
        assert_eq!(found(&[&bucket, &ours], &kept).await, Ok(None));
    }

    /// A store that can't say whether it has a file leaves the question open.
    #[tokio::test]
    async fn a_store_that_does_not_answer_is_not_an_empty_one() {
        let down = Shelf { down: true, ..Shelf::new(Some("s3:ours"), "https://new.example", &[]) };
        let kept = file("https://old.example/litegen/3d/g1/model.glb", None);
        assert!(found(&[&down], &kept).await.is_err_and(|e| e.contains("503")));
        // It isn't asked about a file whose row says it has it.
        assert!(found(&[&down], &file("https://old.example/x", Some(("s3:ours", "k")))).await.is_ok_and(|at| at.is_some()));
    }

    #[test]
    fn a_row_says_which_files_were_kept_and_where() {
        let store = Shelf::new(Some("s3:ours"), "https://files.example", &[]);
        let mut metadata = json!({ "assets": [
            { "kind": "mesh", "url": "https://files.example/litegen/3d/g1/model.glb" },
            { "kind": "mesh", "url": "https://files.example/litegen/3d/g1/model.glb" },
            { "kind": "preview", "url": "https://cdn.vendor.example/p.png", "kept": false },
            { "kind": "texture", "url": "https://elsewhere.example/t.png" },
            { "kind": "texture" },
        ], "request": { "prompt": "a cube" } });
        record_places(&mut metadata, &store);
        let mesh = file("https://files.example/litegen/3d/g1/model.glb", Some(("s3:ours", "litegen/3d/g1/model.glb")));
        assert_eq!(kept_files(None, Some(&metadata)), [mesh, file("https://elsewhere.example/t.png", None)]);
        // A row that says nothing of its files has its one result, unless it kept nothing.
        let url = Some("https://files.example/v.mp4");
        for (metadata, kept) in [(None, 1), (Some(json!({ "assets": [] })), 1), (Some(json!({ "keep_outputs": false })), 0)] {
            assert_eq!(kept_files(url, metadata.as_ref()).len(), kept, "{metadata:?}");
        }
        assert!(kept_files(Some(""), None).is_empty());
    }

    #[test]
    fn a_file_is_known_by_its_key() {
        let key = "litegen/3d/g1/model.glb";
        assert!(file("https://old.example/api/v1/models3d/assets/litegen/3d/g1/model.glb", None).has_key(key));
        assert!(file("https://old.example/x", Some(("local", key))).has_key(key));
        assert!(!file("https://old.example/v1/models3d/assets/litegen/3d/g1/preview.png", None).has_key(key));
        assert!(!file("https://old.example/mylitegen/3d/g1/model.glb", None).has_key(key));
        assert!(!file("https://old.example/litegen/3d/g1/model.glb", Some(("local", "litegen/3d/g1/preview.png"))).has_key(key));
    }

    /// A row is litegen's working paper: which bucket its files are in, how its job goes on, whose key it runs on, who is at work
    /// on it and what it is charged to. An answer and a webhook have what was asked for and what was made.
    #[test]
    fn a_row_is_handed_out_without_what_litegen_keeps_for_itself() {
        #[derive(Serialize)]
        struct Row(#[serde(serialize_with = "hand_out")] Option<Value>);
        let store = Shelf::new(Some("s3:minio:9000/ours"), "https://files.example", &[]);
        let told = json!({
            "assets": [{ "url": "https://files.example/a.png" }],
            "request": { "prompt": "a cube", "metadata": { "project": "castle" } },
            "end_user": "ann",
            "keep_outputs": false,
            "segments": [{ "start_s": 0.0 }],
            "source": { "generation_id": "litegen-3d-1" },
        });
        let mut recorded = told.clone();
        record_places(&mut recorded, &store);
        assert_ne!(recorded, told);
        let own = json!({
            "image_job": { "resume": { "status_url": "http://operator:proxy-pass@proxy.example/requests/r1/status" } },
            "stage_context": { "endpoint": "fal-ai/trellis" },
            "delivery": { "requested_formats": ["glb"] },
            "requested_formats": ["glb"],
            "vendor_key": "8130bac7.a9fc20cc",
            "vendor_account": "platform",
            "vendor_model": "mock/image-gen",
            "leases": { "delivery": { "by": "poller:1" } },
            "billing": { "limits": [{ "entity_type": "user", "entity_id": "u-1" }] },
        });
        recorded.as_object_mut().unwrap().extend(own.as_object().unwrap().clone());
        for (row, out) in [
            (Some(recorded.clone()), told.clone()),
            (Some(told.clone()), told.clone()),
            (Some(own), json!({})),
            (Some(json!("text")), json!("text")),
            (None, Value::Null),
        ] {
            assert_eq!(serde_json::to_value(Row(row)).unwrap(), out);
        }

        // A webhook that an earlier version sent had all of it, and its log has it still.
        #[derive(Serialize)]
        struct Delivery(#[serde(serialize_with = "hand_out_sent")] String);
        let shown = |sent: String| serde_json::from_value::<String>(serde_json::to_value(Delivery(sent)).unwrap()).unwrap();
        recorded["assets"] = told["assets"].clone();
        let before = json!({ "id": "litegen-img-1", "metadata": recorded }).to_string();
        assert_eq!(serde_json::from_str::<Value>(&shown(before)).unwrap(), json!({ "id": "litegen-img-1", "metadata": told }));
        for sent in [
            format!(r#"{{ "id": 1, "metadata": {told} }}"#),
            r#"{ "metadata": null }"#.into(),
            r#"{"type": "alert.test"}"#.into(),
            String::new(),
            "no JSON".into(),
        ] {
            assert_eq!(shown(sent.clone()), sent, "as it was sent, to the letter");
        }
    }
}

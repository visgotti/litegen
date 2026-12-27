//! Which files litegen kept for a generation, and where each one is.
//!
//! A row's `metadata.assets` names them by the URL each was given. A URL stops
//! naming its file once litegen's address changes (`server.public_base_url`, a
//! bucket's endpoint, its `custom_public_url`), so beside it the row records
//! the file's [`Place`]: the store that has it and its key there. Rows from
//! before places were recorded have the URL alone.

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

/// A row's `metadata` as an answer carries it: without its files' places.
/// Serde's `serialize_with` of the one type that rows go out as.
pub(crate) fn hand_out<S: serde::Serializer>(metadata: &Option<Value>, serializer: S) -> Result<S::Ok, S::Error> {
    let assets = |m: &Value| m.get("assets").and_then(Value::as_array).is_some_and(|a| a.iter().any(|a| a.get(PLACE).is_some()));
    if !metadata.as_ref().is_some_and(assets) {
        return metadata.serialize(serializer);
    }
    let mut metadata = metadata.clone();
    let assets = metadata.as_mut().and_then(|m| m.get_mut("assets")).and_then(Value::as_array_mut);
    for asset in assets.into_iter().flatten().filter_map(Value::as_object_mut) {
        asset.remove(PLACE);
    }
    metadata.serialize(serializer)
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

    /// The place is for litegen: it names the operator's bucket.
    #[test]
    fn a_row_is_handed_out_without_its_files_places() {
        #[derive(Serialize)]
        struct Row(#[serde(serialize_with = "hand_out")] Option<Value>);
        let store = Shelf::new(Some("s3:minio:9000/ours"), "https://files.example", &[]);
        let plain = json!({ "assets": [{ "url": "https://files.example/a.png" }], "request": { "prompt": "a cube" } });
        let mut recorded = plain.clone();
        record_places(&mut recorded, &store);
        assert_ne!(recorded, plain);
        assert_eq!(serde_json::to_value(Row(Some(recorded))).unwrap(), plain);
        assert_eq!(serde_json::to_value(Row(Some(plain.clone()))).unwrap(), plain);
        assert_eq!(serde_json::to_value(Row(None)).unwrap(), Value::Null);
    }
}

/// A file of a deleted org or app, waiting to be deleted from litegen's own
/// store (migration 031), as a worker claims it (`proxy::tenant_files`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TenantFileDeletion {
    pub id: i64,
    /// What was deleted: `org` or `app`.
    pub scope: String,
    /// The deleted org's or app's id.
    pub tenant_id: String,
    pub generation_id: String,
    /// The file's URL, as its generation recorded it.
    pub url: String,
    /// The tries so far, this claim included.
    pub attempts: i32,
}

/// What asking for room for an upload came to ([`FileStore::reserve_upload`](super::FileStore::reserve_upload)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadReservation {
    /// Its row, which holds the room and says when the file is deleted.
    Reserved(i64),
    /// This upload has been sent already, or is arriving now.
    Used,
    /// Its owner's uploads leave too little room.
    Full,
}

/// The URLs of the files litegen kept for a generation, from its stored
/// `result_url` and `metadata`: each recorded asset's (`metadata.assets`)
/// that isn't `kept: false`; for a row that records no assets (from before
/// litegen kept results, or whose metadata isn't JSON), its one `result_url`,
/// unless it kept nothing (`keep_outputs: false`). What deleting its org or
/// app must delete (migration 031). Each URL once.
pub(crate) fn kept_file_urls(result_url: Option<&str>, metadata: Option<&str>) -> Vec<String> {
    let meta: Option<serde_json::Value> = metadata.and_then(|m| serde_json::from_str(m).ok());
    let assets = meta.as_ref().and_then(|m| m.get("assets")).and_then(|a| a.as_array()).filter(|a| !a.is_empty());
    let mut urls: Vec<String> = Vec::new();
    match assets {
        Some(assets) => {
            for asset in assets {
                let kept = asset.get("kept").and_then(|k| k.as_bool()).unwrap_or(true);
                let url = asset.get("url").and_then(|u| u.as_str()).filter(|u| kept && !u.is_empty());
                if let Some(url) = url.filter(|url| !urls.iter().any(|u| u == url)) {
                    urls.push(url.to_string());
                }
            }
        }
        None => {
            let kept_nothing = meta.as_ref().and_then(|m| m.get("keep_outputs")).and_then(|k| k.as_bool()) == Some(false);
            if let Some(url) = result_url.filter(|u| !kept_nothing && !u.is_empty()) {
                urls.push(url.to_string());
            }
        }
    }
    urls
}

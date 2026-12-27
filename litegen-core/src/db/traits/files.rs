use crate::store::{ImageStorage, KeptFile, Place};

/// A file waiting to be deleted (migration 031), as a worker claims it
/// (`proxy::tenant_files`): a deleted org's or app's, an upload at the end of
/// its day, or one stored for a job that ended without it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TenantFileDeletion {
    pub id: i64,
    /// Whose it is: an `org`'s, an `app`'s, or the `platform`'s (an upload of
    /// the master key's). `generation`: a job's that ended without it.
    pub scope: String,
    /// The org's or app's id; a `generation`'s app's.
    pub tenant_id: String,
    pub generation_id: String,
    /// The URL it was given when it was stored.
    pub url: String,
    /// The store that has it, as it names itself; `None` where that wasn't
    /// recorded (before migration 047), and it is litegen's own.
    pub store: Option<String>,
    /// Its key there, if recorded.
    pub object_key: Option<String>,
    /// The tries so far, this claim included.
    pub attempts: i32,
}

impl TenantFileDeletion {
    /// The file, as the stores find it. `own` is litegen's own store.
    pub fn file(&self, own: &dyn ImageStorage) -> KeptFile {
        let store = self.store.clone().or_else(|| own.id());
        KeptFile { url: self.url.clone(), place: store.zip(self.object_key.clone()).map(|(store, key)| Place { store, key }) }
    }
}

/// What serving one of a generation's files goes by.
#[derive(Debug, Clone, PartialEq)]
pub struct FileAccess {
    pub app_id: Option<String>,
    /// Its app's own settings, if it has any.
    pub settings: Option<crate::types::AppFileAccessRow>,
    /// The files its row names and litegen still keeps: none once they were
    /// deleted.
    pub files: Vec<KeptFile>,
}

/// Why a generation's files are deleted, where nobody asked and nobody set a
/// retention: litegen's own disk had kept them for its days
/// (`image_storage.retention_days`). A retention set later takes such a row up
/// again, since the request log may still have a copy of the output.
pub const LET_GO_BY_THE_DISK: &str = "local_store";

/// A finished generation whose files are due to be deleted.
#[derive(Debug, Clone, PartialEq)]
pub struct FilesDue {
    pub id: String,
    pub app_id: Option<String>,
    /// Those litegen kept for it ([`kept_files`](crate::store::kept_files)).
    pub files: Vec<KeptFile>,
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

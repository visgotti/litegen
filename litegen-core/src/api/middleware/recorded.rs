//! What an `Idempotency-Key` records of an answer whose pictures litegen keeps:
//! the answer with a mark in the place of each, and which file each is.
//!
//! So a picture isn't in the database as well, a few megabytes for a day with
//! every request that has a key. A repeat of the request is answered with what
//! is read from the files then, to the letter the first answer; and once a
//! picture was deleted, its key says so rather than bring it back.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

use super::body::BodyError;
use super::AppState;
use crate::api::errors::{error_with, internal, retry_later};
use crate::api::handlers::{generation_assets, read_asset};
use crate::proxy::model3d_source::SourceError;
use crate::types::{GenerationAsset, ImageGenerationResponse};
use crate::util::content::sha256_hex;
use crate::util::room::Room;

/// The most bytes a file is read of whose generation doesn't say how large it
/// is: one that litegen kept always does.
const MOST_OF_A_PICTURE: u64 = 64 * 1024 * 1024;

/// An answer as its key records it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InFiles {
    /// Its text, with a mark in the place of each picture.
    answer: String,
    /// The pictures, in the order they come in it.
    pictures: Vec<Picture>,
}

/// A picture that is in a file: which one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Picture {
    /// What stands for it, and nowhere else: nobody knew it when they asked.
    mark: String,
    generation: String,
    index: u32,
}

impl InFiles {
    /// How `answer` is recorded, where litegen `kept` pictures that are in it.
    /// `None` where it holds none of those.
    pub fn of(answer: &mut ImageGenerationResponse, kept: &[GenerationAsset]) -> Option<Self> {
        let (mut pictures, mut texts) = (Vec::new(), Vec::new());
        for (i, shown) in answer.data.iter_mut().enumerate() {
            let Some(file) = kept.iter().find(|file| file.kept && file.index as usize == i) else { continue };
            let Some(text) = shown.b64_json.as_mut() else { continue };
            let mark = format!("litegen-file-{}", uuid::Uuid::new_v4().simple());
            texts.push((i, std::mem::replace(text, mark.clone())));
            pictures.push(Picture { mark, generation: answer.id.clone(), index: file.index });
        }
        let marked = (!pictures.is_empty()).then(|| serde_json::to_string(answer));
        for (i, text) in texts {
            answer.data[i].b64_json = Some(text);
        }
        Some(Self { answer: marked?.ok()?, pictures })
    }

    /// The answer as it was sent first, or the one that says why it can't be
    /// sent again.
    pub(super) async fn read(recorded: &[u8], state: &AppState, room: &Room) -> Result<Vec<u8>, Response> {
        let unreadable = || internal("the record of an Idempotency-Key can't be read");
        let Self { answer, pictures } = serde_json::from_slice(recorded).map_err(|_| unreadable())?;
        let (mut whole, mut rest) = (String::new(), answer.as_str());
        for picture in &pictures {
            let (before, after) = rest.split_once(&picture.mark).ok_or_else(unreadable)?;
            let text = picture.read(state, room).await?;
            whole.reserve(before.len() + text.len() + after.len());
            whole.push_str(before);
            whole.push_str(&text);
            rest = after;
        }
        whole.push_str(rest);
        Ok(whole.into_bytes())
    }
}

impl Picture {
    /// It as the answer had it, read from its file.
    async fn read(&self, state: &AppState, room: &Room) -> Result<String, Response> {
        let gone = |why: &str| {
            let message = format!("this Idempotency-Key was answered with a picture that is gone: {why}. Nothing was made or billed now; to have another made, send a new Idempotency-Key");
            error_with(
                StatusCode::GONE,
                "files_deleted",
                &message,
                serde_json::json!({ "param": "Idempotency-Key", "generation_id": self.generation, "retryable": false }),
            )
        };
        let not_now = || {
            retry_later(
                StatusCode::SERVICE_UNAVAILABLE,
                "idempotency_unavailable",
                "the picture that this Idempotency-Key was answered with could not be read; retry shortly",
                1,
            )
        };
        let row = match state.db.get_generation(&self.generation).await {
            Ok(row) => row.ok_or_else(|| gone("so is its generation"))?,
            Err(e) => {
                tracing::error!(generation_id = %self.generation, error = %e, "could not read the generation that an Idempotency-Key was answered with");
                return Err(not_now());
            }
        };
        let file = generation_assets(&row).into_iter().find(|file| file.index == self.index).ok_or_else(|| gone("its generation names no such file"))?;
        let most = file.size_bytes.unwrap_or(MOST_OF_A_PICTURE);
        let bytes = match read_asset(state, &row, &file, "picture", most, room).await {
            Ok((bytes, _)) => bytes,
            Err(SourceError::Busy | SourceError::TooMuchNamed { .. }) => return Err(BodyError::Busy.into_response()),
            Err(SourceError::Unavailable(_)) => return Err(not_now()),
            Err(e) => return Err(gone(&e.message())),
        };
        // An application's own bucket is its owner's, who may have put something else there.
        let sum = crate::util::blocking::cpu_heavy(bytes.len(), || sha256_hex(&bytes));
        if file.sha256.is_some_and(|first| first != sum) {
            return Err(gone("its file holds something else now"));
        }
        room.base64("", bytes).map_err(|_| BodyError::Busy.into_response())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Of three pictures litegen kept the first and the last: they are in the record by their files, and the one between
    /// them as it is. The answer itself is left as it was.
    #[test]
    fn what_was_kept_is_recorded_by_its_file() {
        let shown = |index: u32| json!({ "content_type": "image/png", "index": index, "b64_json": format!("picture{index}") });
        let mut answer: ImageGenerationResponse = serde_json::from_value(
            json!({ "id": "gen", "created": 1, "model": "m", "provider": "p", "data": [shown(0), shown(1), shown(2)], "metadata": { "b64_json": "picture0" } }),
        )
        .unwrap();
        let kept = |index: u32| GenerationAsset {
            index,
            url: format!("https://files.example/{index}.png"),
            kept: true,
            ..serde_json::from_value(json!({ "index": 0, "kind": "image", "format": "png", "url": "u" })).unwrap()
        };
        let first = serde_json::to_string(&answer).unwrap();
        assert_eq!(InFiles::of(&mut answer, &[]), None, "nothing was kept, so it is recorded as it is");
        let recorded = InFiles::of(&mut answer, &[kept(0), kept(2)]).unwrap();
        assert_eq!(serde_json::to_string(&answer).unwrap(), first);
        let mut again = recorded.answer.clone();
        for (picture, index) in recorded.pictures.iter().zip([0, 2]) {
            assert_eq!((picture.generation.as_str(), picture.index), ("gen", index));
            assert_eq!(again.matches(&picture.mark).count(), 1);
            again = again.replace(&picture.mark, &format!("picture{index}"));
        }
        assert_eq!(again, first);
        assert_eq!((recorded.pictures.len(), recorded.answer.matches("picture1").count(), recorded.answer.matches("picture0").count()), (2, 1, 1));
    }
}

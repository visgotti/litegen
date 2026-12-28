//! A model's id that litegen doesn't have, and those that were probably meant: most who get one wrong leave out its provider.

use super::errors::repeated;
use super::middleware::{AppState, KeyContext};
use super::unrouted::letters_apart;
use crate::util::words::listed;

/// How many are named.
const MOST: usize = 3;
/// The longest id that is compared with those there are.
const LONGEST: usize = 200;
/// How many letters may be wrong in one that is taken for another.
const SLIPS: usize = 2;

/// How far an id is from the one that was sent: first by how the two differ, then by how much.
type Apart = (u8, usize);

/// The words and numbers of an id, without its provider: `openai/gpt-image-2.6` is `gpt`, `image`, `2`, `6`.
fn words(id: &str) -> Vec<String> {
    let name = id.split_once('/').map_or(id, |(_, name)| name).to_ascii_lowercase();
    name.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_string).collect()
}

/// How far `id` is from `asked`, `None` for one that wasn't meant.
fn apart(asked: &[String], id: &[String]) -> Option<Apart> {
    if asked == id {
        return Some((0, 0));
    }
    let sorted = |words: &[String]| {
        let mut words = words.to_vec();
        words.sort_unstable();
        words
    };
    let (some, others) = (sorted(asked), sorted(id));
    if some == others {
        return Some((1, 0));
    }
    // A slip or two in a name long enough to tell it by.
    let (one, other) = (asked.join("-"), id.join("-"));
    if one.len().abs_diff(other.len()) <= SLIPS {
        let slips = letters_apart(&one, &other);
        if slips <= SLIPS && slips * 4 <= one.len().min(other.len()) {
            return Some((2, slips));
        }
    }
    // One with a date behind it, or without its last word. Two words tell a model, one doesn't.
    let shorter = asked.len().min(id.len());
    let more = asked.len().max(id.len()) - shorter;
    if shorter >= 2 && asked[..shorter] == id[..shorter] {
        return Some((3, more));
    }
    (shorter >= 2 && asked.iter().all(|word| id.contains(word))).then_some((4, more))
}

/// Those of `ids` that `asked` was probably meant to be: the nearest, and what is as near in the same way.
fn near<'a>(asked: &str, ids: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    if asked.len() > LONGEST {
        return Vec::new();
    }
    let provider = asked.split_once('/').map(|(provider, _)| provider);
    let asked = words(asked);
    let mut found: Vec<(bool, Apart, bool, &str)> = ids
        .filter_map(|id| {
            let apart = apart(&asked, &words(id))?;
            let elsewhere = id.split_once('/').map(|(own, _)| own) != provider;
            // Another provider's is meant where it has the very words. One that only looks like it comes after whatever
            // the provider that was named has.
            Some((elsewhere && apart.0 > 1, apart, elsewhere, id))
        })
        .collect();
    found.sort_unstable();
    let way = found.first().map(|(other, (way, _), ..)| (*other, *way));
    found.into_iter().take_while(|(other, (as_near, _), ..)| Some((*other, *as_near)) == way).take(MOST).map(|(.., id)| id).collect()
}

/// What follows "model '…' not found".
fn instead(near: Vec<&str>) -> String {
    if near.is_empty() {
        ". GET /v1/models lists those there are".to_string()
    } else {
        format!(". Did you mean {}?", listed(near, "or"))
    }
}

/// The models that `asked` may mean, of those that `ctx`'s caller may generate with: the end of a sentence that says there
/// is none by that name.
pub(crate) async fn usable(state: &AppState, ctx: Option<&KeyContext>, asked: &str) -> String {
    let served = state.registry.served();
    let mut ids: Vec<&str> = served.iter().map(|m| m.id.as_str()).collect();
    if !near(asked, ids.iter().copied()).is_empty() {
        match crate::management::enforce::models_of(state, ctx).await {
            Ok(theirs) => ids.retain(|id| theirs.allowed.as_ref().is_none_or(|allowed| allowed.contains(*id))),
            // They are a hint. Whoever isn't told one still has the answer.
            Err(e) => {
                tracing::warn!(error = %e, "could not look up which models a caller may use");
                ids.clear();
            }
        }
    }
    instead(near(asked, ids.into_iter()))
}

/// [`usable`], for whoever sets what others may generate with: of all models.
pub(crate) fn any(state: &AppState, asked: &str) -> String {
    let served = state.registry.served();
    instead(near(asked, served.iter().map(|m| m.id.as_str())))
}

/// The sentence for a model's id, in a list or a filter, that litegen doesn't have.
pub(crate) fn no_model(state: &AppState, asked: &str) -> String {
    format!("litegen has no model '{}'{}", repeated(asked, LONGEST), any(state, asked))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_is_found_by_a_name_that_is_nearly_right() {
        let catalog = crate::capabilities::CapabilityRegistry::shipped();
        let ids: Vec<&str> = catalog.all().map(|m| m.id.as_str()).collect();
        let near = |asked: &str| near(asked, ids.iter().copied());
        for (asked, meant) in [
            ("gpt-image-2.6-flare", "openai/gpt-image-2.6-flare"),
            ("GPT_Image_2.6_Flare", "openai/gpt-image-2.6-flare"),
            ("openai/gpt-image-2.6-flair", "openai/gpt-image-2.6-flare"),
            ("openai/gpt-image-2.6-flare-2026-12-01", "openai/gpt-image-2.6-flare"),
            ("flux-2-pro", "bfl/flux-2-pro"),
            ("black-forest-labs/flux-2-pro", "bfl/flux-2-pro"),
        ] {
            let found = near(asked);
            assert!(found.contains(&meant) && found.len() <= MOST, "{asked}: {found:?}");
        }
        // The provider's own comes first, if it was named.
        assert_eq!(near("fal/flux-2-pr").first(), Some(&"fal/flux-2-pro"));
        assert_eq!(near("fal/kling-v3-pro").first(), Some(&"fal/kling-video-v3-pro"), "not Runway's klingO3_pro, two letters away");
        for nothing_like_it in ["", "/", "x", "gpt", "whisper-1", "nothing-like-it", &"gpt-image-2".repeat(100)] {
            assert!(near(nothing_like_it).is_empty(), "{nothing_like_it}: {:?}", near(nothing_like_it));
        }
        // Whatever is in the catalog is found without its provider.
        for id in &ids {
            let found = near(id.split_once('/').unwrap().1);
            let same = ids.iter().filter(|other| words(other) == words(id)).count();
            assert!(found.contains(id) || same > MOST, "{id}: {found:?}");
        }
    }
}

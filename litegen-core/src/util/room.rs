//! Room in memory for the files a request names: an upload, a stored
//! generation, a URL. 300 bytes can ask for a file of 256 MiB, or name one
//! image fifty times, so each file, and each copy made of one, is asked for
//! before it is held. Whoever runs the engine says how much room there is.

use std::sync::Arc;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use bytes::Bytes;

/// Why there is no room for a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NoRoom {
    /// litegen holds as much as it can. Later there may be some.
    #[error("litegen holds as much as it can at once: try again shortly")]
    Now,
    /// Its request holds as much as one may. No wait gets it more.
    #[error("the files this request names come to more than the {most} bytes litegen holds for one request: name fewer, or smaller ones")]
    ForOneRequest { most: u64 },
}

/// Whoever says how much room a request has.
pub trait Holder: Send + Sync {
    /// Whether what is held of a file may go from so many bytes to so many.
    fn grow(&self, from: u64, to: u64) -> Result<(), NoRoom>;

    /// Whether so many bytes more may be held, of copies of what is held.
    fn copy(&self, bytes: u64) -> Result<(), NoRoom>;
}

/// One that counts a copy as it does a file.
impl<F: Fn(u64, u64) -> Result<(), NoRoom> + Send + Sync> Holder for F {
    fn grow(&self, from: u64, to: u64) -> Result<(), NoRoom> {
        self(from, to)
    }

    fn copy(&self, bytes: u64) -> Result<(), NoRoom> {
        self(0, bytes)
    }
}

/// Where the files a request names are held, until the request ends. The
/// default sets no bound.
#[derive(Clone, Default)]
pub struct Room(Option<Arc<dyn Holder>>);

impl std::fmt::Debug for Room {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() { "Room(bounded)" } else { "Room" })
    }
}

impl Room {
    pub fn new(holder: impl Holder + 'static) -> Self {
        Self(Some(Arc::new(holder)))
    }

    /// Asked before `to` bytes are held of a file of which `from` are held
    /// already: 0 of one that isn't yet. None is ever given back early.
    pub fn grow(&self, from: u64, to: u64) -> Result<(), NoRoom> {
        match &self.0 {
            Some(holder) if to > from => holder.grow(from, to),
            _ => Ok(()),
        }
    }

    /// Asked before `bytes` more are held of copies of what is held here
    /// already, such as a vendor's request makes of an image. A request may
    /// name too many files; it can't have too many copies of them, only come
    /// when there is no room for those.
    pub fn copy(&self, bytes: u64) -> Result<(), NoRoom> {
        match &self.0 {
            Some(holder) if bytes > 0 => holder.copy(bytes),
            _ => Ok(()),
        }
    }

    /// Asked before a file of `bytes` that is held here goes to a vendor as text
    /// inside its JSON: that has it once, and so has what that is written from.
    pub fn in_json(&self, bytes: usize) -> Result<(), NoRoom> {
        self.copy(2 * (bytes as u64).div_ceil(3) * 4)
    }

    /// This room, for what is held here already and read once more: all of
    /// it counts as copies.
    pub fn for_copies(&self) -> Self {
        let first = self.clone();
        Self::new(move |from: u64, to: u64| first.copy(to.saturating_sub(from)))
    }

    /// Room for one file as it arrives, asked with how many bytes of it there
    /// are about to be in all.
    pub fn for_a_file(&self) -> impl FnMut(u64) -> Result<(), NoRoom> + Send + '_ {
        self.in_place_of(0)
    }

    /// The same for a file made of another, which is gone once the new one
    /// comes: it takes over the `held` bytes of that.
    pub fn in_place_of(&self, mut held: u64) -> impl FnMut(u64) -> Result<(), NoRoom> + Send + '_ {
        move |in_all| {
            self.grow(held, in_all)?;
            held = held.max(in_all);
            Ok(())
        }
    }

    /// `file`, which is held here, as base64 after `head`. The file goes, and
    /// the text takes over its room: a third more.
    pub fn base64(&self, head: &str, file: Bytes) -> Result<String, NoRoom> {
        self.text(head, &file, file.len() as u64)
    }

    /// `file` as base64 after `head`, a copy with room of its own: the file
    /// stays, in the body of its request.
    pub fn base64_copy(&self, head: &str, file: &[u8]) -> Result<String, NoRoom> {
        self.text(head, file, 0)
    }

    fn text(&self, head: &str, file: &[u8], held: u64) -> Result<String, NoRoom> {
        let len = head.len() + file.len().div_ceil(3) * 4;
        self.grow(held, len as u64)?;
        Ok(super::blocking::cpu_heavy(file.len(), || {
            let mut text = String::with_capacity(len);
            text.push_str(head);
            B64.encode_string(file, &mut text);
            text
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file that arrives in pieces is asked for as it grows, and its text
    /// takes over its room. A copy of one that stays takes room of its own.
    #[test]
    fn a_files_text_takes_over_the_room_of_the_file() {
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let room = Room::new({
            let asked = asked.clone();
            move |from, to| {
                asked.lock().unwrap().push((from, to));
                if to < 100 {
                    Ok(())
                } else {
                    Err(NoRoom::Now)
                }
            }
        });
        let mut hold = room.for_a_file();
        // As a download asks: what each piece makes of it.
        for (in_all, there_is) in [(0, true), (5, true), (5, true), (12, true), (100, false), (13, true)] {
            assert_eq!(hold(in_all).is_ok(), there_is, "{in_all}");
        }
        drop(hold);
        assert_eq!(room.base64("data:", vec![7; 12].into()).as_deref(), Ok("data:BwcHBwcHBwcHBwcH"));
        assert_eq!(room.base64_copy("", &[7; 12]).as_deref(), Ok("BwcHBwcHBwcHBwcH"));
        assert_eq!(room.base64_copy("", &[7; 99]), Err(NoRoom::Now));
        assert_eq!(*asked.lock().unwrap(), [(0, 5), (5, 12), (12, 100), (12, 13), (12, 21), (0, 16), (0, 132)]);
        assert_eq!((room.copy(60), room.copy(0), room.copy(100)), (Ok(()), Ok(()), Err(NoRoom::Now)));
        assert_eq!(asked.lock().unwrap()[7..], [(0, 60), (0, 100)]);

        // What is read once more is a copy, however it arrives.
        struct Files(std::sync::atomic::AtomicU64);
        impl Holder for Arc<Files> {
            fn grow(&self, _: u64, _: u64) -> Result<(), NoRoom> {
                panic!("a file more");
            }
            fn copy(&self, bytes: u64) -> Result<(), NoRoom> {
                self.0.fetch_add(bytes, std::sync::atomic::Ordering::Relaxed);
                Ok(())
            }
        }
        let files = Arc::new(Files(Default::default()));
        let again = Room::new(files.clone()).for_copies();
        let mut hold = again.for_a_file();
        assert!((hold(5).is_ok(), hold(12).is_ok()) == (true, true));
        drop(hold);
        assert!(again.base64("", vec![7; 12].into()).is_ok() && again.copy(4).is_ok());
        assert_eq!(files.0.load(std::sync::atomic::Ordering::Relaxed), 12 + 4 + 4, "the text takes over the file's room");
        for bytes in 0..5 {
            let text = Room::default().base64_copy("x", &vec![7; bytes]).expect("the default sets no bound");
            assert_eq!(text.len(), text.capacity(), "the room asked for is what the text takes");
        }
    }
}

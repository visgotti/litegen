//! Names, from files and into them: one way to hand out names no two of which
//! are the same, and one way to quote what a file says in a message.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

/// Hands out names, no two the same.
///
/// It remembers the names it gave, and where each one's numbering stopped, so
/// a name asked for a thousand times costs a thousand steps. Counting up from
/// the first number each time costs the square of that, and looking through a
/// list for each number its cube: 16,000 images of one name took most of half
/// an hour.
pub(super) struct FreeNames {
    /// What makes two names the same: names that come out alike clash. One
    /// that comes out empty is no name, and is never given.
    key: fn(&str) -> String,
    used: HashSet<String>,
    /// By a name's key, the number its next repeat tries first.
    next: HashMap<String, usize>,
    /// Names tried, for the tests to count.
    #[cfg(test)]
    pub tried: usize,
}

impl FreeNames {
    /// Names that clash only when they are equal.
    pub fn exact() -> FreeNames {
        FreeNames::keyed(str::to_string)
    }

    /// File names: two that differ only in case are one file on macOS and
    /// Windows, and one part of an OPC package.
    pub fn files() -> FreeNames {
        FreeNames::keyed(str::to_ascii_lowercase)
    }

    pub fn keyed(key: fn(&str) -> String) -> FreeNames {
        FreeNames {
            key,
            used: HashSet::new(),
            next: HashMap::new(),
            #[cfg(test)]
            tried: 0,
        }
    }

    /// Never give out `name`.
    pub fn reserve(&mut self, name: &str) {
        self.used.insert((self.key)(name));
    }

    /// The first of `spell(0)`, `spell(1)`, `spell(2)`, … that is free:
    /// `spell(0)` is the name as asked for, the others its numbered forms.
    pub fn take(&mut self, spell: impl Fn(usize) -> String) -> String {
        let asked = (self.key)(&spell(0));
        let mut n = self.next.get(&asked).copied().unwrap_or(0);
        loop {
            let name = spell(n);
            n += 1;
            #[cfg(test)]
            {
                self.tried += 1;
            }
            let key = (self.key)(&name);
            if !key.is_empty() && self.used.insert(key) {
                self.next.insert(asked, n);
                return name;
            }
        }
    }

    /// `base`, or `base_1`, `base_2`, … when it is taken.
    pub fn numbered(&mut self, base: &str) -> String {
        self.take(|n| if n == 0 { base.to_string() } else { format!("{base}_{n}") })
    }

    /// `stem.ext`, or `stem_1.ext`, …: the number goes before the extension,
    /// so the file still opens as what it is.
    pub fn file(&mut self, stem: &str, ext: &str) -> String {
        self.take(|n| if n == 0 { format!("{stem}.{ext}") } else { format!("{stem}_{n}.{ext}") })
    }
}

/// At most `max` characters of `s`, then "…". A message quotes what a file
/// says through this, or the file's length would be the message's: an error
/// goes back to the caller, into logs and into a generation's row.
pub(super) fn clip(s: &str, max: usize) -> Cow<'_, str> {
    match s.char_indices().nth(max) {
        Some((end, _)) => Cow::Owned(format!("{}…", &s[..end])),
        None => Cow::Borrowed(s),
    }
}

/// A word from a file, in quotes, bounded: longer than any real identifier
/// or number needs to be recognised.
pub(super) fn quoted(s: &str) -> String {
    format!("{:?}", clip(s, 60))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeats_are_numbered_and_a_number_already_given_is_passed_over() {
        let mut names = FreeNames::exact();
        let given: Vec<String> = ["a_1", "a", "a", "a", "A"].iter().map(|n| names.numbered(n)).collect();
        assert_eq!(given, ["a_1", "a", "a_2", "a_3", "A"]);
        names.reserve("b");
        assert_eq!(names.numbered("b"), "b_1");
    }

    #[test]
    fn file_names_that_differ_only_in_case_are_one_file() {
        let mut files = FreeNames::files();
        let given: Vec<String> = ["wood", "Wood", "wood"].iter().map(|n| files.file(n, "png")).collect();
        assert_eq!(given, ["wood.png", "Wood_1.png", "wood_2.png"]);
        assert_eq!(files.file("wood", "jpg"), "wood.jpg", "another extension is another file");
    }

    /// What a name costs does not grow with how often it was asked
    /// for. Counted, not timed: two tries a name at most, whatever the count.
    #[test]
    fn a_name_asked_for_often_costs_the_same_each_time() {
        for count in [100, 2_000] {
            let mut names = FreeNames::files();
            for _ in 0..count {
                names.file("texture", "png");
            }
            assert!(names.tried <= 2 * count, "{count} names took {} tries", names.tried);
        }
    }

    #[test]
    fn what_a_message_quotes_is_bounded_by_characters_not_bytes() {
        assert_eq!(clip("héllo", 5), "héllo");
        assert_eq!(clip("héllo", 2), "hé…");
        assert_eq!(quoted("a\"b"), r#""a\"b""#);
        assert_eq!(quoted(&"é".repeat(1000)).chars().count(), 60 + 3);
    }
}

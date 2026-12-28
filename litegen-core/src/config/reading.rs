//! How what an operator wrote becomes litegen's settings.
//!
//! config-rs puts the sources together, and turns a variable's text into the type that a setting has. What it says of a
//! value that can't be right names the setting for a wrong type alone: a choice that there isn't was `enum Mode does not
//! have variant constructor host`, and a section with nothing below it `invalid type: unit value, expected a map`. So serde
//! gets the values from [`Reading`]: whatever is refused is named, with where it was written and what it takes, and a
//! section with nothing in it sets nothing.
//!
//! On the way it writes down what serde skips, the settings litegen doesn't have (`docs/configuration.md`, "A setting
//! litegen doesn't have"): a misspelt one would change nothing and say nothing. So the list of settings is the config's own
//! types, never a second one kept by hand.

use std::cell::{Cell, RefCell};

use config::{ConfigError, Value, ValueKind};
use serde::de::{self, Deserialize as _, DeserializeOwned, DeserializeSeed, IntoDeserializer as _};

use super::AppConfig;
use crate::util::words::listed;

/// The `LITEGEN__` variables litegen reads straight from the environment
/// (`docs/configuration.md`, "Variables that only the environment sets"), as
/// the settings their names would spell.
const ENVIRONMENT_ONLY: [&str; 3] = ["allow_no_auth", "cookie_insecure_dev", "oauth"];

/// What `tree` sets, or the refusal of a setting there that can't be right.
pub(crate) fn read<T: DeserializeOwned>(tree: Value) -> Result<T, ConfigError> {
    let noted = Noted::default();
    T::deserialize(Reading { value: tree, path: String::new(), noted: &noted })
}

/// Each setting in `tree` that litegen doesn't have: where it was written (a
/// variable, or the config file) and its path. Never its value.
pub(super) fn settings_litegen_lacks(tree: Value) -> Vec<(String, String)> {
    let noted = Noted::default();
    // The settings loaded once already, so a failure here has nothing to say.
    let _ = AppConfig::deserialize(Reading { value: tree, path: String::new(), noted: &noted });
    let skipped = noted.skipped.into_inner();
    let mut found = Vec::new();
    skipped.iter().for_each(|(path, value)| leaves(path, value, &mut found));
    let mut lacks: Vec<(String, String)> = found.into_iter().map(|(path, value)| (written_in(value), path)).collect();
    lacks.retain(|(written_in, path)| {
        let a_variables = written_in.starts_with("LITEGEN__") || written_in.starts_with("litegen__");
        !(a_variables && ENVIRONMENT_ONLY.contains(&path.split('.').next().unwrap_or_default()))
    });
    lacks.sort();
    lacks
}

/// Each setting in `tree` that says something, by its path, and where it was
/// written.
pub(super) fn set_by(tree: &Value) -> std::collections::BTreeMap<String, String> {
    let mut found = Vec::new();
    leaves("", tree, &mut found);
    let blank = |value: &Value| match &value.kind {
        ValueKind::Nil => true,
        ValueKind::String(text) => text.trim().is_empty(),
        ValueKind::Table(table) => table.is_empty(),
        ValueKind::Array(items) => items.is_empty(),
        _ => false,
    };
    found.into_iter().filter(|(_, value)| !blank(value)).map(|(path, value)| (path, written_in(value))).collect()
}

/// The config file's name, or the variable's.
fn written_in(value: &Value) -> String {
    value.origin().unwrap_or("the configuration").to_string()
}

/// The path of `key` in the section at `path`.
fn below(path: &str, key: &str) -> String {
    if path.is_empty() || key.starts_with('[') {
        format!("{path}{key}")
    } else {
        format!("{path}.{key}")
    }
}

/// The names of litegen's own settings: the top level of its config file.
pub(crate) fn setting_names() -> &'static [&'static str] {
    /// Answers nothing, and keeps the names serde asks for.
    struct Asked<'a>(&'a std::cell::Cell<&'static [&'static str]>);
    impl<'de> de::Deserializer<'de> for Asked<'_> {
        type Error = ConfigError;
        fn deserialize_struct<V: de::Visitor<'de>>(self, _name: &'static str, fields: &'static [&'static str], visitor: V) -> Result<V::Value, ConfigError> {
            self.0.set(fields);
            self.deserialize_any(visitor)
        }
        fn deserialize_any<V: de::Visitor<'de>>(self, _visitor: V) -> Result<V::Value, ConfigError> {
            Err(ConfigError::Message("only the names were asked for".into()))
        }
        serde::forward_to_deserialize_any! {
            bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option unit unit_struct
            newtype_struct seq tuple tuple_struct map enum identifier ignored_any
        }
    }
    let names = std::cell::Cell::new([].as_slice());
    let _ = AppConfig::deserialize(Asked(&names));
    names.get()
}

/// The settings below `value`, each with its path: a section has no origin of
/// its own.
fn leaves<'v>(path: &str, value: &'v Value, out: &mut Vec<(String, &'v Value)>) {
    match &value.kind {
        ValueKind::Table(table) if !table.is_empty() => table.iter().for_each(|(key, value)| leaves(&below(path, key), value, out)),
        _ => out.push((path.to_string(), value)),
    }
}

/// What is learned while the settings are read.
#[derive(Default)]
struct Noted {
    /// What serde skipped, each with its path.
    skipped: RefCell<Vec<(String, Value)>>,
    /// Whether the refusal on its way up says already what it is about.
    named: Cell<bool>,
}

impl Noted {
    /// `refusal` of the setting at `path`, written in `origin`, with both in it. The innermost section it comes through
    /// knows them best.
    fn name(&self, refusal: ConfigError, path: &str, origin: Option<&str>) -> ConfigError {
        if self.named.replace(true) {
            return refusal;
        }
        match refusal {
            ConfigError::Type { origin: its, unexpected, expected, .. } => {
                ConfigError::Type { origin: its.or_else(|| origin.map(String::from)), unexpected, expected, key: Some(path.to_string()) }
            }
            // A hook's entry says its place in the one file that it can stand in.
            ConfigError::Message(text) if text.starts_with("hooks[") => ConfigError::Message(text),
            ConfigError::Message(text) => {
                // Of a list's item, one that names the list says enough.
                let text = if text.contains(path.split('[').next().unwrap_or(path)) { text } else { format!("{path}: {text}") };
                ConfigError::Message(origin.filter(|origin| !text.contains(origin)).map_or(text.clone(), |origin| format!("{text} (in {origin})")))
            }
            other => other,
        }
    }
}

/// A config-rs value on its way to serde.
struct Reading<'a> {
    value: Value,
    path: String,
    noted: &'a Noted,
}

impl<'a> Reading<'a> {
    fn below(&self, key: &str, value: Value) -> Reading<'a> {
        Reading { value, path: below(&self.path, key), noted: self.noted }
    }

    /// `seed` made of this, whose refusal names it.
    fn give<'de, S: DeserializeSeed<'de>>(self, seed: S) -> Result<S::Value, ConfigError> {
        let (noted, path, origin) = (self.noted, self.path.clone(), self.value.origin().map(String::from));
        seed.deserialize(self).map_err(|refusal| noted.name(refusal, &path, origin.as_deref()))
    }

    /// The refusal of a value where settings of their own go. What was written there may be a key in the wrong place, so it
    /// isn't shown.
    fn no_section(&self, takes: &str) -> ConfigError {
        ConfigError::Message(format!("{} is a section: {takes} below it, each on a line of its own, and nothing beside it", self.path))
    }
}

/// Scalars are config-rs's to read: it turns a variable's text into the type
/// the setting has.
macro_rules! read_by_config_rs {
    ($($method:ident)*) => {$(
        fn $method<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, ConfigError> {
            self.value.$method(visitor)
        }
    )*};
}

impl<'de> de::Deserializer<'de> for Reading<'_> {
    type Error = ConfigError;

    fn deserialize_any<V: de::Visitor<'de>>(mut self, visitor: V) -> Result<V::Value, ConfigError> {
        match std::mem::replace(&mut self.value.kind, ValueKind::Nil) {
            ValueKind::Table(table) => visitor.visit_map(Entries { entries: table.into_iter(), next: None, of: self }),
            ValueKind::Array(items) => visitor.visit_seq(Items { items: items.into_iter().enumerate(), of: self }),
            kind => {
                self.value.kind = kind;
                self.value.deserialize_any(visitor)
            }
        }
    }

    /// Whoever takes the `#` off a section's first line alone has set nothing.
    fn deserialize_struct<V: de::Visitor<'de>>(mut self, _name: &'static str, fields: &'static [&'static str], visitor: V) -> Result<V::Value, ConfigError> {
        match self.value.kind {
            ValueKind::Nil => self.value.kind = ValueKind::Table(Default::default()),
            ValueKind::Table(_) => {}
            _ => return Err(self.no_section(&format!("its settings ({}) go", fields.join(", ")))),
        }
        self.deserialize_any(visitor)
    }

    fn deserialize_map<V: de::Visitor<'de>>(mut self, visitor: V) -> Result<V::Value, ConfigError> {
        match self.value.kind {
            ValueKind::Nil => self.value.kind = ValueKind::Table(Default::default()),
            ValueKind::Table(_) => {}
            _ => return Err(self.no_section("what it holds goes")),
        }
        self.deserialize_any(visitor)
    }

    fn deserialize_seq<V: de::Visitor<'de>>(mut self, visitor: V) -> Result<V::Value, ConfigError> {
        match self.value.kind {
            ValueKind::Nil => self.value.kind = ValueKind::Array(Vec::new()),
            ValueKind::Array(_) => {}
            _ => return Err(ConfigError::Message(format!("{} is a list: what it holds goes below it, each on a line that begins with a dash", self.path))),
        }
        self.deserialize_any(visitor)
    }

    /// A setting that is a choice between words, taken in any case and with blanks around it, as a file from Windows has
    /// them.
    fn deserialize_enum<V: de::Visitor<'de>>(self, name: &'static str, words: &'static [&'static str], visitor: V) -> Result<V::Value, ConfigError> {
        let written = match self.value.kind {
            ValueKind::Table(_) | ValueKind::Array(_) => return self.value.deserialize_enum(name, words, visitor),
            _ => self.value.into_string().unwrap_or_default(),
        };
        let written = written.trim();
        if let Some(word) = words.iter().find(|word| word.eq_ignore_ascii_case(written)) {
            return visitor.visit_enum((*word).into_deserializer());
        }
        let instead = if written.is_empty() { "and is blank".to_string() } else { format!("not {written:?}") };
        Err(ConfigError::Message(format!("{} must be {}, {instead}", self.path, listed(words, "or"))))
    }

    fn deserialize_ignored_any<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, ConfigError> {
        self.noted.skipped.borrow_mut().push((self.path, self.value));
        visitor.visit_unit()
    }

    fn deserialize_option<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, ConfigError> {
        match self.value.kind {
            ValueKind::Nil => visitor.visit_none(),
            _ => visitor.visit_some(self),
        }
    }

    fn deserialize_newtype_struct<V: de::Visitor<'de>>(self, _name: &'static str, visitor: V) -> Result<V::Value, ConfigError> {
        visitor.visit_newtype_struct(self)
    }

    read_by_config_rs! {
        deserialize_bool deserialize_i8 deserialize_i16 deserialize_i32 deserialize_i64 deserialize_u8 deserialize_u16
        deserialize_u32 deserialize_u64 deserialize_f32 deserialize_f64 deserialize_str deserialize_string
    }

    serde::forward_to_deserialize_any! {
        char bytes byte_buf unit unit_struct tuple tuple_struct identifier
    }
}

/// A table's entries, each value a [`Reading`] of its own.
struct Entries<'a> {
    entries: <config::Map<String, Value> as IntoIterator>::IntoIter,
    next: Option<(String, Value)>,
    of: Reading<'a>,
}

impl<'de> de::MapAccess<'de> for Entries<'_> {
    type Error = ConfigError;

    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>, ConfigError> {
        self.next = self.entries.next();
        let Some((key, value)) = &self.next else { return Ok(None) };
        // A section that takes no other names refuses one here.
        let name = |refusal| self.of.noted.name(refusal, &self.of.path, value.origin());
        seed.deserialize(key.clone().into_deserializer()).map(Some).map_err(name)
    }

    fn next_value_seed<S: DeserializeSeed<'de>>(&mut self, seed: S) -> Result<S::Value, ConfigError> {
        let (key, value) = self.next.take().ok_or_else(|| ConfigError::Message("a value with no key".into()))?;
        self.of.below(&key, value).give(seed)
    }
}

/// An array's items, each a [`Reading`] of its own.
struct Items<'a> {
    items: std::iter::Enumerate<std::vec::IntoIter<Value>>,
    of: Reading<'a>,
}

impl<'de> de::SeqAccess<'de> for Items<'_> {
    type Error = ConfigError;

    fn next_element_seed<S: DeserializeSeed<'de>>(&mut self, seed: S) -> Result<Option<S::Value>, ConfigError> {
        match self.items.next() {
            Some((i, value)) => self.of.below(&format!("[{i}]"), value).give(seed).map(Some),
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::setting_names;

    #[test]
    fn the_names_are_the_config_files_own() {
        for name in ["master_key", "secrets_key", "database_url", "providers", "server", "hooks"] {
            assert!(setting_names().contains(&name), "{name}: {:?}", setting_names());
        }
        // Set by litegen itself, never by a file.
        assert!(!setting_names().contains(&"startup_warnings"));
    }
}

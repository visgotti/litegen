//! Which of the settings an operator wrote litegen doesn't have
//! (`docs/configuration.md`, "A setting litegen doesn't have"): serde skips a
//! key no field takes, so a misspelt one would change nothing and say
//! nothing.
//!
//! The settings are read once more through [`Noting`], which answers as
//! config-rs does and writes down what serde skips. So the list of settings
//! is the config's own types, never a second one kept by hand.

use std::cell::RefCell;

use config::{ConfigError, Value, ValueKind};
use serde::de::{self, Deserialize as _, DeserializeSeed, IntoDeserializer as _};

use super::AppConfig;

/// The `LITEGEN__` variables litegen reads straight from the environment
/// (`docs/configuration.md`, "Variables that only the environment sets"), as
/// the settings their names would spell.
const ENVIRONMENT_ONLY: [&str; 3] = ["allow_no_auth", "cookie_insecure_dev", "oauth"];

/// Each setting in `tree` that litegen doesn't have: where it was written (a
/// variable, or the config file) and its path. Never its value.
pub(super) fn settings_litegen_lacks(tree: Value) -> Vec<(String, String)> {
    let skipped = RefCell::new(Vec::new());
    // The settings loaded once already, so a failure here has nothing to say.
    let _ = AppConfig::deserialize(Noting { value: tree, path: String::new(), skipped: &skipped });
    let mut found = Vec::new();
    for (path, value) in skipped.into_inner() {
        leaves(&path, &value, &mut found);
    }
    found.sort();
    found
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

/// The settings below `value`, each with where it was written: a section
/// that variables spelled out has no origin of its own.
fn leaves(path: &str, value: &Value, out: &mut Vec<(String, String)>) {
    match &value.kind {
        ValueKind::Table(table) if !table.is_empty() => {
            for (key, value) in table {
                leaves(&format!("{path}.{key}"), value, out);
            }
        }
        _ => {
            let written_in = value.origin().unwrap_or("the configuration").to_string();
            let environment_only = written_in.starts_with("LITEGEN__") || written_in.starts_with("litegen__");
            if environment_only && ENVIRONMENT_ONLY.contains(&path.split('.').next().unwrap_or_default()) {
                return;
            }
            out.push((written_in, path.to_string()));
        }
    }
}

/// A config-rs value that notes what is skipped while it is read.
struct Noting<'a> {
    value: Value,
    path: String,
    skipped: &'a RefCell<Vec<(String, Value)>>,
}

impl<'a> Noting<'a> {
    fn below(&self, key: impl std::fmt::Display, value: Value) -> Noting<'a> {
        let path = if self.path.is_empty() { key.to_string() } else { format!("{}.{key}", self.path) };
        Noting { value, path, skipped: self.skipped }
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

impl<'de> de::Deserializer<'de> for Noting<'_> {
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

    fn deserialize_ignored_any<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, ConfigError> {
        self.skipped.borrow_mut().push((self.path, self.value));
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

    fn deserialize_enum<V: de::Visitor<'de>>(self, name: &'static str, variants: &'static [&'static str], visitor: V) -> Result<V::Value, ConfigError> {
        self.value.deserialize_enum(name, variants, visitor)
    }

    read_by_config_rs! {
        deserialize_bool deserialize_i8 deserialize_i16 deserialize_i32 deserialize_i64 deserialize_u8 deserialize_u16
        deserialize_u32 deserialize_u64 deserialize_f32 deserialize_f64 deserialize_str deserialize_string
    }

    serde::forward_to_deserialize_any! {
        char bytes byte_buf unit unit_struct seq tuple tuple_struct map struct identifier
    }
}

/// A table's entries, each value a [`Noting`] of its own.
struct Entries<'a> {
    entries: <config::Map<String, Value> as IntoIterator>::IntoIter,
    next: Option<(String, Value)>,
    of: Noting<'a>,
}

impl<'de> de::MapAccess<'de> for Entries<'_> {
    type Error = ConfigError;

    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>, ConfigError> {
        self.next = self.entries.next();
        match &self.next {
            Some((key, _)) => seed.deserialize(key.clone().into_deserializer()).map(Some),
            None => Ok(None),
        }
    }

    fn next_value_seed<S: DeserializeSeed<'de>>(&mut self, seed: S) -> Result<S::Value, ConfigError> {
        let (key, value) = self.next.take().ok_or_else(|| ConfigError::Message("a value with no key".into()))?;
        seed.deserialize(self.of.below(key, value))
    }
}

/// An array's items, each a [`Noting`] of its own.
struct Items<'a> {
    items: std::iter::Enumerate<std::vec::IntoIter<Value>>,
    of: Noting<'a>,
}

impl<'de> de::SeqAccess<'de> for Items<'_> {
    type Error = ConfigError;

    fn next_element_seed<S: DeserializeSeed<'de>>(&mut self, seed: S) -> Result<Option<S::Value>, ConfigError> {
        match self.items.next() {
            Some((i, value)) => seed.deserialize(self.of.below(i, value)).map(Some),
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

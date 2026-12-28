//! `.env` files: litegen's own at startup, and the key files an admin imports.
//!
//! A setting is `NAME=value`, with `export` before it or not, and with a
//! comment after it or not (docs/configuration.md, ".env"). It is read as it
//! stands or is a [`Fault`]. It is never cut short, and never takes another
//! line with it: a secret without its end, or a setting that is gone, is
//! something nobody would be told of.

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};

/// The settings of a `.env` file in its order, and what the log should say
/// about them. No `Debug`: it would print the secrets.
#[derive(Default)]
pub struct DotEnv {
    /// Where it is; `None` when there is none.
    pub file: Option<PathBuf>,
    pub settings: Vec<(String, String)>,
    pub warnings: Vec<String>,
}

/// The `.env` file in `cwd`, or in the nearest folder above it that has one;
/// nothing without a file. An `Err` is the message to refuse to start with: a
/// line that can't be read may be the master key, or the mode of the stored
/// files.
pub fn dot_env(cwd: &Path) -> Result<DotEnv, String> {
    let Some(path) = cwd.ancestors().map(|dir| dir.join(".env")).find(|path| path.is_file()) else { return Ok(DotEnv::default()) };
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{} cannot be read: {e}", path.display()))?;
    let (settings, faults) = settings_of(&text, |name| std::env::var(name).ok());
    if let Some(fault) = faults.first() {
        return Err(format!("{}, {fault}", path.display()));
    }
    let warnings = set_twice(&settings).iter().map(|name| format!("{} sets {name} more than once: the first one counts", path.display())).collect();
    Ok(DotEnv { warnings, settings, file: Some(path) })
}

/// The names that stand there more than once, for different values. The first
/// one counts.
fn set_twice(settings: &[(String, String)]) -> BTreeSet<&str> {
    let mut first: HashMap<&str, &str> = HashMap::new();
    settings.iter().filter(|(name, value)| *first.entry(name).or_insert(value) != value).map(|(name, _)| name.as_str()).collect()
}

/// A line that can't be read as it stands. It names the setting, never what
/// the line holds.
pub(crate) struct Fault<'a> {
    line: usize,
    /// The setting's name; none for a line that is no setting at all.
    pub name: Option<&'a str>,
    why: &'static str,
}

impl fmt::Display for Fault<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.name {
            Some(name) => write!(f, "line {}: {name} has {}", self.line, self.why),
            None => write!(f, "line {}: {}", self.line, self.why),
        }
    }
}

const NO_SETTING: &str = "not a setting, which is NAME=value";
const BLANK: &str = "a blank in its value: put the value in single quotes";
const HASH: &str = "a # right behind its =: put the value in single quotes, or a blank before a comment";
const DOLLAR: &str = "a $ that names no variable: put the value in single quotes, or write ${NAME} for another variable's value";
const BACKSLASH: &str = "a backslash that stands for nothing: put the value in single quotes";
const UNCLOSED: &str = "a quote that isn't closed where the value ends: a value with a ' in it goes in double quotes, and so does one of several lines, with \\n for each line's end";

/// What the `$NAME`s of one file may stand for in all: without a bound, a few
/// lines of `A=$B$B` would fill the memory.
const MAX_STOOD_FOR: usize = 1 << 20;

/// The settings of `text` in its order, and the lines that aren't one. A
/// `$NAME` or `${NAME}` stands for what `environment` says, else for the
/// setting of that name further up.
pub(crate) fn settings_of(text: &str, environment: impl Fn(&str) -> Option<String>) -> (Vec<(String, String)>, Vec<Fault<'_>>) {
    let (mut settings, mut faults): (Vec<(String, String)>, Vec<Fault>) = Default::default();
    let mut above: HashMap<&str, usize> = HashMap::new();
    let mut room = MAX_STOOD_FOR;
    let (mut rest, mut line) = (text.trim_start_matches('\u{feff}'), 1);
    while !rest.is_empty() {
        let first = rest.lines().next().unwrap_or_default();
        let mut end = 0;
        if !first.trim_start().is_empty() && !first.trim_start().starts_with('#') {
            let read = named(first).ok_or((None, NO_SETTING)).and_then(|(name, at)| {
                let stands_for = |name: &str| {
                    let value = environment(name).or_else(|| above.get(name).map(|at| settings[*at].1.clone()))?;
                    room = room.checked_sub(value.len())?;
                    Some(value)
                };
                value_of(&rest[at..], stands_for).map(|(value, length)| (name, value, at + length)).map_err(|why| (Some(name), why))
            });
            match read {
                Ok((name, value, to)) => {
                    above.entry(name).or_insert(settings.len());
                    settings.push((name.to_string(), value));
                    end = to;
                }
                // Only this line is lost: the next may be a setting.
                Err((name, why)) => faults.push(Fault { line, name, why }),
            }
        }
        let taken = rest[end..].find('\n').map_or(rest.len(), |at| end + at + 1);
        line += rest[..taken].matches('\n').count();
        rest = &rest[taken..];
    }
    (settings, faults)
}

/// The name of the setting `line` makes, and where the text behind its `=`
/// begins.
fn named(line: &str) -> Option<(&str, usize)> {
    fn word(line: &str) -> (&str, &str) {
        let line = line.trim_start();
        let end = line.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '.'))).unwrap_or(line.len());
        (&line[..end], line[end..].trim_start())
    }
    let (mut name, mut after) = word(line);
    if name == "export" && !after.starts_with('=') {
        (name, after) = word(after);
    }
    let value = after.strip_prefix('=')?;
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_').then_some((name, line.len() - value.len()))
}

/// The value that `text`, from behind its `=`, begins with, and how far it
/// goes; or why it can't be read as it stands.
fn value_of(text: &str, mut stands_for: impl FnMut(&str) -> Option<String>) -> Result<(String, usize), &'static str> {
    // Nothing but blanks and a comment follows on its line.
    let is_end = |at: usize| {
        let line = text[at..].lines().next().unwrap_or_default().trim_start();
        line.is_empty() || line.starts_with('#')
    };
    let mut value = String::new();
    let mut quote: Option<(usize, char)> = None;
    let mut chars = text.char_indices().peekable();
    while chars.next_if(|(_, c)| c.is_whitespace() && *c != '\n').is_some() {}
    let first = chars.peek().map_or(text.len(), |(at, _)| *at);
    while let Some((at, c)) = chars.next() {
        match (quote, c) {
            (Some((_, open)), _) if c == open => {
                // One that closes on a later line may be the first of another
                // setting's. Then something follows it, or a line it took
                // reads as a setting.
                let mut taken = text[first..at].lines().skip(1).peekable();
                if taken.peek().is_some() && (chars.peek().is_some_and(|(_, next)| !next.is_whitespace()) || taken.any(is_setting)) {
                    return Err(UNCLOSED);
                }
                quote = None;
            }
            // Only a value that is all quoted has several lines.
            (Some((opened, _)), '\n') if opened != first => return Err(UNCLOSED),
            (Some((_, '\'')), _) => value.push(c),
            (None, '\n') => return Ok((value, at)),
            (None, '#') if at == first => {
                let comment = first > 0 || chars.peek().is_none_or(|(_, next)| next.is_whitespace());
                return if comment { Ok((value, at)) } else { Err(HASH) };
            }
            (None, _) if c.is_whitespace() => return if is_end(at) { Ok((value, at)) } else { Err(BLANK) },
            (None, '\'' | '"') => quote = Some((at, c)),
            (_, '\\') => match chars.next() {
                // Nobody sees the blank it would stand for: the value ends in the backslash.
                Some((at, ' ')) if quote.is_none() && is_end(at) => return Err(BACKSLASH),
                Some((_, c @ ('\\' | '\'' | '"' | '$' | ' '))) => value.push(c),
                Some((_, 'n')) => value.push('\n'),
                _ => return Err(BACKSLASH),
            },
            (_, '$') => {
                let after = &text[at + 1..];
                let (name, length) = match after.strip_prefix('{') {
                    Some(braced) => braced.split_once('}').map_or(("", 0), |(name, _)| (name, name.len() + 2)),
                    None => {
                        let end = after.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(after.len());
                        (&after[..end], end)
                    }
                };
                value.push_str(&Some(name).filter(|name| !name.is_empty()).and_then(&mut stands_for).ok_or(DOLLAR)?);
                while chars.next_if(|(next, _)| *next <= at + length).is_some() {}
            }
            _ => value.push(c),
        }
    }
    if quote.is_some() {
        Err(UNCLOSED)
    } else {
        Ok((value, text.len()))
    }
}

/// Whether `line` sets something. `QUJD=`, the last line of a key in base64,
/// doesn't.
fn is_setting(line: &str) -> bool {
    named(line).is_some_and(|(_, at)| !line[at..].trim_start_matches('=').trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a `.env` of `text` sets, or the message litegen refuses to start with.
    fn read(text: &str) -> Result<Vec<(String, String)>, String> {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".env"), text).unwrap();
        dot_env(dir.path()).map(|file| file.settings)
    }

    fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
        expected.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
    }

    #[test]
    fn a_setting_is_read_as_it_stands() {
        for (written, value) in [
            ("plain", "plain"),
            ("  plain \t", "plain"),
            ("plain # a $comment that isn't read", "plain"),
            ("a#b", "a#b"),
            ("a=b==", "a=b=="),
            ("", ""),
            (" # none", ""),
            ("# none", ""),
            ("'two words' # and it's quoted", "two words"),
            ("'pa$sword # 1'", "pa$sword # 1"),
            ("'a\\b\\'", "a\\b\\"),
            ("\"it's\"", "it's"),
            ("\"a \\\"b\\\" \\$c \\\\ d\\ne\"", "a \"b\" $c \\ d\ne"),
            ("two\\ words", "two words"),
            ("a-secret\\\\", "a-secret\\"),
            ("'pa$sword'\\\\", "pa$sword\\"),
            ("pa\\$sword", "pa$sword"),
            ("it\\'s", "it's"),
            ("'a'\"b\"c", "abc"),
            ("${FIRST}2", "12"),
            ("$FIRST/$OF_ALL.", "1/2."),
            ("\"$FIRST and more, $OF_ALL\"", "1 and more, 2"),
            ("'-----BEGIN KEY-----\nQUJD\nREVG=\n-----END KEY-----'", "-----BEGIN KEY-----\nQUJD\nREVG=\n-----END KEY-----"),
            ("\"{\n  \\\"a\\\": \\\"b=c\\\"\n}\" # in lines", "{\n  \"a\": \"b=c\"\n}"),
        ] {
            for (before, name, end) in [("", "=", "\n"), ("export ", " = ", "\n"), ("  ", "=", "\r\n")] {
                let text = format!("\u{feff}FIRST=1{end}OF_ALL=2{end}{before}LITEGEN__MASTER_KEY{name}{written}{end}# it's a $comment{end}{end}LAST=3");
                let expected = pairs(&[("FIRST", "1"), ("OF_ALL", "2"), ("LITEGEN__MASTER_KEY", value), ("LAST", "3")]);
                assert_eq!(read(&text), Ok(expected), "{text:?}");
            }
        }
    }

    /// `pa$word` was read as `pa`, a password that begins with a `#` as none,
    /// and nobody was told. A refusal names the line and its setting, never
    /// what it holds.
    #[test]
    fn a_value_that_would_lose_something_is_refused() {
        for (lost, says) in [
            ("pa$sword", "$"),
            ("$sword", "$"),
            ("\"pa$sword\"", "$"),
            ("sword$", "$"),
            ("sword${NO_SUCH_VARIABLE}b", "$"),
            ("sword${b", "$"),
            ("sword$1y", "$"),
            // The one at its end took the line's end with it, seen or not.
            ("sword\\", "backslash"),
            ("\"sword\"\\", "backslash"),
            ("sword\\ \t", "backslash"),
            ("sword\\  # a comment", "backslash"),
            ("C:\\sword", "backslash"),
            ("#sword", "#"),
            ("two swords", "blank"),
            ("'two' swords", "blank"),
        ] {
            let refused = read(&format!("FIRST=1\n\nLITEGEN__MASTER_KEY={lost}\n# a $comment\nLAST=2\n")).expect_err(lost);
            assert!(
                refused.contains(".env, line 3: LITEGEN__MASTER_KEY has a ") && refused.contains(says) && refused.contains("single quotes"),
                "{lost}: {refused}"
            );
            assert!(!refused.contains("sword"), "{lost}: {refused}");
        }
        for no_setting in ["a secret by itself", "=a secret", "my-secret=1", "2SECRETS=1", "export SECRET"] {
            let refused = read(&format!("FIRST=1\n{no_setting}\nLAST=2\n")).expect_err(no_setting);
            assert!(refused.contains(".env, line 2: ") && !refused.to_lowercase().contains("secret"), "{no_setting}: {refused}");
        }
    }

    /// A comment is one however many blanks stand before it. Behind two, the
    /// apostrophe in it opened a quote that ended at the next one, lines
    /// later: the settings between were gone, the master key among them, and
    /// litegen started without a word.
    #[test]
    fn no_line_takes_another_with_it() {
        let text = "LITEGEN__SERVER__PORT=4000  # don't change\n\
                    LITEGEN__MASTER_KEY=the-master-key\n\
                    LITEGEN__STORAGE_ACCESS__MODE=private\t \t# the customers' own\n\
                    LITEGEN__MODE=# it's the default\n\
                    LITEGEN__PROVIDERS__MOCK__API_KEY=mock  # it's only the mock\n";
        let expected = [
            ("LITEGEN__SERVER__PORT", "4000"),
            ("LITEGEN__MASTER_KEY", "the-master-key"),
            ("LITEGEN__STORAGE_ACCESS__MODE", "private"),
            ("LITEGEN__MODE", ""),
            ("LITEGEN__PROVIDERS__MOCK__API_KEY", "mock"),
        ];
        assert_eq!(read(text), Ok(pairs(&expected)));

        // Nor does a quote that a value opens and doesn't close.
        for open in ["it's", "\"half a secret", "'half a secret", "''it's"] {
            for between in ["LITEGEN__MASTER_KEY=the-master-key\nLAST=", "LITEGEN__MASTER_KEY=the-master-key\n# isn't it\nLAST=", "# isn't it\nLAST="] {
                for close in ["it's", "the other half\"", "'", "\"it's\"", "4"] {
                    let refused = read(&format!("FIRST={open}\n{between}{close}\n"));
                    assert!(
                        refused.as_ref().is_err_and(|why| why.contains("line 1: FIRST has a quote") && !why.contains("secret")),
                        "{open} {between} {close}: {refused:?}"
                    );
                }
            }
        }
    }

    /// A line that can't be read costs that line alone, and a name stands for
    /// a line above or for what the caller lets it.
    #[test]
    fn the_lines_that_can_be_read_are() {
        let text = "A=it's\nB=$HOME\nC=$OUTER-$D\nD=4\nE=$D$D\nD=5\nF=$D\nnothing\nG='x\n";
        let (settings, faults) = settings_of(text, |name| (name == "OUTER").then(|| "outer".to_string()));
        assert_eq!(settings, pairs(&[("D", "4"), ("E", "44"), ("D", "5"), ("F", "4")]));
        let said: Vec<(usize, Option<&str>)> = faults.iter().map(|fault| (fault.line, fault.name)).collect();
        assert_eq!(said, [(1, Some("A")), (2, Some("B")), (3, Some("C")), (8, None), (9, Some("G"))]);
    }

    /// Ten lines could stand for a thousand million characters.
    #[test]
    fn names_stand_for_a_megabyte_at_most() {
        let mut text = format!("A0={}\n", "x".repeat(1000));
        for n in 1..12 {
            text.push_str(&format!("A{n}={}\n", format!("$A{}", n - 1).repeat(10)));
        }
        let (settings, faults) = settings_of(&text, |_| None);
        assert!(settings.iter().map(|(_, value)| value.len()).sum::<usize>() <= MAX_STOOD_FOR + 1000);
        assert_eq!(settings.len() + faults.len(), 12);
        assert!(faults.len() > 5, "{}", faults.len());
    }

    #[test]
    fn a_setting_that_stands_twice_is_said_when_the_values_differ() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".env"), "A=1\nB=a-secret\nA=1\nB=another\nB=\n").unwrap();
        let said = dot_env(dir.path()).map(|file| file.warnings).unwrap();
        assert!(said.len() == 1 && said[0].contains(".env sets B more than once") && !said[0].contains("secret"), "{said:?}");
        assert!(dot_env(Path::new("/")).is_ok_and(|file| file.settings.is_empty()), "no file, no settings");
    }
}

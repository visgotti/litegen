//! Sentences made of values, for what people read.

use std::fmt::Display;

/// `words` as a sentence lists them, with `last` before the last of them: `a, b and c`.
pub fn listed<W: Display>(words: impl IntoIterator<Item = W>, last: &str) -> String {
    let words: Vec<String> = words.into_iter().map(|word| word.to_string()).collect();
    match &words[..] {
        [rest @ .., one] if !rest.is_empty() => format!("{} {last} {one}", rest.join(", ")),
        _ => words.concat(),
    }
}

/// What may be from `min` to `max`: `1 to 50`, `0.5 or more`, `at most 9`.
pub fn range<N: Display + PartialEq>(min: Option<N>, max: Option<N>) -> String {
    match (min, max) {
        (Some(min), Some(max)) if min == max => format!("only {min}"),
        (Some(min), Some(max)) => format!("{min} to {max}"),
        (Some(min), None) => format!("{min} or more"),
        (None, Some(max)) => format!("at most {max}"),
        (None, None) => "any number".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_and_ranges_read_as_sentences_have_them() {
        assert_eq!([&[][..], &["a"], &["a", "b"], &["a", "b", "c"]].map(|words| listed(words, "or")), ["", "a", "a or b", "a, b or c"]);
        assert_eq!(listed([24, 30], "and"), "24 and 30");
        let ranges = [(Some(1), Some(50)), (Some(5), Some(5)), (Some(1), None), (None, Some(9)), (None, None)];
        assert_eq!(ranges.map(|(min, max)| range(min, max)), ["1 to 50", "only 5", "1 or more", "at most 9", "any number"]);
        assert_eq!(range(Some(0.5), Some(10.0)), "0.5 to 10");
    }
}

//! Finding values in JSON text, and laying it out, without building them.
//!
//! The text is known to be valid: somebody parsed it, or serialized it. What is
//! not is refused where it matters, never trusted for memory safety.

use std::borrow::Cow;
use std::ops::Range;

/// The text is not the JSON it was taken for.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Malformed;

type Result<T> = std::result::Result<T, Malformed>;

/// Where the next thing that is not white space starts.
pub(super) fn skip_space(text: &str, mut at: usize) -> usize {
    let bytes = text.as_bytes();
    while matches!(bytes.get(at), Some(b' ' | b'\n' | b'\r' | b'\t')) {
        at += 1;
    }
    at
}

/// Where the string that starts at `at` ends.
fn string_end(bytes: &[u8], at: usize) -> Result<usize> {
    let mut end = at + 1;
    loop {
        match bytes.get(end) {
            Some(b'"') => return Ok(end + 1),
            Some(b'\\') => end += 2,
            Some(_) => end += 1,
            None => return Err(Malformed),
        }
    }
}

/// Where the value that starts at `at` ends.
fn value_end(text: &str, at: usize) -> Result<usize> {
    let bytes = text.as_bytes();
    match bytes.get(at) {
        Some(b'"') => string_end(bytes, at),
        Some(b'[' | b'{') => {
            let (mut end, mut depth) = (at, 0_usize);
            loop {
                match bytes.get(end) {
                    Some(b'"') => {
                        end = string_end(bytes, end)?;
                        continue;
                    }
                    Some(b'[' | b'{') => depth += 1,
                    Some(b']' | b'}') => {
                        depth -= 1;
                        if depth == 0 {
                            return Ok(end + 1);
                        }
                    }
                    Some(_) => {}
                    None => return Err(Malformed),
                }
                end += 1;
            }
        }
        _ => {
            let is_scalar =
                |byte: &u8| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'+' | b'-' | b'.' | b'E');
            let length = bytes[at.min(bytes.len())..]
                .iter()
                .take_while(|byte| is_scalar(byte))
                .count();
            if length == 0 {
                return Err(Malformed);
            }
            Ok(at + length)
        }
    }
}

/// One item of an array, or one member of an object.
pub(super) struct Item {
    /// With its quotes. Empty in an array.
    pub key: Range<usize>,
    pub value: Range<usize>,
}

/// Goes through what an array or an object holds.
pub(super) struct Items<'a> {
    text: &'a str,
    at: usize,
    close: u8,
    first: bool,
}

impl<'a> Items<'a> {
    /// `None` if the value is not an array or an object.
    pub(super) fn of(text: &'a str) -> Option<Self> {
        let at = skip_space(text, 0);
        let close = match text.as_bytes().get(at) {
            Some(b'[') => b']',
            Some(b'{') => b'}',
            _ => return None,
        };
        Some(Self {
            text,
            at: at + 1,
            close,
            first: true,
        })
    }

    pub(super) fn are_members(&self) -> bool {
        self.close == b'}'
    }

    fn expect(&mut self, byte: u8) -> Result<()> {
        self.at = skip_space(self.text, self.at);
        if self.text.as_bytes().get(self.at) != Some(&byte) {
            return Err(Malformed);
        }
        self.at = skip_space(self.text, self.at + 1);
        Ok(())
    }

    fn value(&mut self) -> Result<Range<usize>> {
        let start = self.at;
        self.at = value_end(self.text, start)?;
        Ok(start..self.at)
    }

    pub(super) fn next(&mut self) -> Result<Option<Item>> {
        self.at = skip_space(self.text, self.at);
        if self.text.as_bytes().get(self.at) == Some(&self.close) {
            return Ok(None);
        }
        if !self.first {
            self.expect(b',')?;
        }
        self.first = false;
        let key = if self.are_members() {
            let key = self.value()?;
            if !self.text[key.clone()].starts_with('"') {
                return Err(Malformed);
            }
            self.expect(b':')?;
            key
        } else {
            0..0
        };
        let value = self.value()?;
        Ok(Some(Item { key, value }))
    }
}

/// What a JSON string says. `None` for half of a surrogate pair, which no
/// Rust string can hold.
pub(super) fn unquote(string: &str) -> Option<Cow<'_, str>> {
    let inner = string.strip_prefix('"')?.strip_suffix('"')?;
    if inner.contains('\\') {
        serde_json::from_str(string).ok().map(Cow::Owned)
    } else {
        Some(Cow::Borrowed(inner))
    }
}

pub(super) fn new_line(depth: usize, out: &mut String) {
    const SPACES: &str = "                                ";
    out.push('\n');
    let mut left = depth * 2;
    while left > 0 {
        let part = left.min(SPACES.len());
        out.push_str(&SPACES[..part]);
        left -= part;
    }
}

/// Append `text` the way `JSON.stringify(value, null, 2)` lays it out, as a
/// value `depth` levels deep. Strings and numbers stay as they are written.
pub(super) fn lay_out(text: &str, mut depth: usize, out: &mut String) -> Result<()> {
    let bytes = text.as_bytes();
    let mut at = skip_space(text, 0);
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b'[' | b'{' => {
                out.push(char::from(byte));
                at = skip_space(text, at + 1);
                if let Some(close @ (b']' | b'}')) = bytes.get(at) {
                    out.push(char::from(*close));
                    at += 1;
                } else {
                    depth += 1;
                    new_line(depth, out);
                }
            }
            b']' | b'}' => {
                depth = depth.checked_sub(1).ok_or(Malformed)?;
                new_line(depth, out);
                out.push(char::from(byte));
                at += 1;
            }
            b',' => {
                out.push(',');
                new_line(depth, out);
                at += 1;
            }
            b':' => {
                out.push_str(": ");
                at += 1;
            }
            _ => {
                let end = value_end(text, at)?;
                out.push_str(&text[at..end]);
                at = end;
            }
        }
        at = skip_space(text, at);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn laid_out(text: &str) -> String {
        let mut out = String::new();
        lay_out(text, 0, &mut out).unwrap();
        out
    }

    #[test]
    fn layout_is_that_of_serde_json() {
        let value = json!({
            "a": [1, 2.5, {"b": []}, [[], {}]], "c": {}, "d": "x\"[{,:\\", "": null, "é": [true, false],
        });
        let pretty = serde_json::to_string_pretty(&value).unwrap();
        assert_eq!(laid_out(&value.to_string()), pretty);
        assert_eq!(laid_out(&pretty), pretty);
        assert_eq!(laid_out(&format!(" \r\n\t{pretty}\n")), pretty);
        for scalar in ["1", "-1.5E+3", "null", "\"\"", " true "] {
            assert_eq!(laid_out(scalar), scalar.trim());
        }
    }

    #[test]
    fn numbers_and_strings_keep_their_spelling() {
        let text = r#"[1.0, 12345678901234567890.123, 1E5, "\u00e9\/"]"#;
        let expected = "[\n  1.0,\n  12345678901234567890.123,\n  1E5,\n  \"\\u00e9\\/\"\n]";
        assert_eq!(laid_out(text), expected);
    }

    #[test]
    fn items_are_found_whatever_the_white_space() {
        let text = " { \"a\" : [1 , 2] ,\n\"b\\\"\":{\"c\":\"]}\"} } ";
        let mut items = Items::of(text).unwrap();
        let mut found = vec![];
        while let Some(Item { key, value }) = items.next().unwrap() {
            found.push((&text[key], &text[value]));
        }
        assert_eq!(
            found,
            [("\"a\"", "[1 , 2]"), ("\"b\\\"\"", "{\"c\":\"]}\"}")]
        );
        assert!(Items::of("12").is_none());
        assert!(Items::of("[]").unwrap().next().unwrap().is_none());
    }

    #[test]
    fn broken_text_is_refused_and_does_not_panic() {
        let whole = json!({"a": [1, "x\\", {"b": null}], "é": "ü"}).to_string();
        for end in 0..whole.len() {
            let Some(cut) = whole.get(..end) else {
                continue;
            };
            assert!(serde_json::from_str::<Value>(cut).is_err());
            let _ = lay_out(cut, 0, &mut String::new());
            if let Some(mut items) = Items::of(cut) {
                while let Ok(Some(_)) = items.next() {}
            }
        }
        for text in ["[1 2]", "{\"a\" 1}", "{1:2}", "[,]", "[", "{\"a\":", "\"\\"] {
            let mut items = Items::of(text);
            while let Some(Ok(Some(_))) = items.as_mut().map(Items::next) {}
        }
    }
}

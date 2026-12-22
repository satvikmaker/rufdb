//! How rufdb reads and writes JSON.

use std::io::{self, Write};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Serializer;
use serde_json::ser::{CompactFormatter, Formatter, PrettyFormatter};

use crate::error::Error;

/// The deepest nesting rufdb reads or writes.
///
/// Parsing is recursive, and overflowing the stack aborts the process, which
/// no caller can catch. This is `serde_json`'s own limit. Optimized, it takes
/// less than 96 KiB of stack, so it is safe even on musl's 128 KiB threads.
pub const MAX_DEPTH: usize = 127;

pub(crate) fn parse<T: DeserializeOwned>(text: &str) -> Result<T, Error> {
    serde_json::from_str(text).map_err(|e| {
        // serde_json has no dedicated error for its recursion limit, which it
        // counts as a syntax error, so ask the text. Only failures pay for the
        // scan.
        if e.is_syntax() && depth(text) > MAX_DEPTH {
            Error::DepthLimit { path: None }
        } else {
            Error::json(e)
        }
    })
}

/// Two-space indentation, no trailing newline: what
/// `JSON.stringify(data, null, 2)` produces.
pub(crate) fn to_pretty<T: Serialize>(data: &T) -> Result<String, Error> {
    serialize(data, PrettyFormatter::new())
}

pub(crate) fn to_compact<T: Serialize>(data: &T) -> Result<String, Error> {
    serialize(data, CompactFormatter)
}

fn serialize<T: Serialize>(data: &T, formatter: impl Formatter) -> Result<String, Error> {
    let mut text = Vec::with_capacity(128);
    let bounded = DepthBounded {
        inner: formatter,
        depth: 0,
    };
    data.serialize(&mut Serializer::with_formatter(&mut text, bounded))
        .map_err(|e| {
            // Writing to a `Vec` cannot fail, so an I/O error is the bound's.
            if e.is_io() {
                Error::DepthLimit { path: None }
            } else {
                Error::json(e)
            }
        })?;
    Ok(String::from_utf8(text).expect("serde_json writes UTF-8"))
}

/// Stops serialization past [`MAX_DEPTH`], so rufdb never writes a file it
/// could not read back, and never overflows the stack trying.
struct DepthBounded<F> {
    inner: F,
    depth: usize,
}

impl<F> DepthBounded<F> {
    fn enter(&mut self) -> io::Result<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(io::Error::other("nested too deeply"));
        }
        Ok(())
    }
}

impl<F: Formatter> Formatter for DepthBounded<F> {
    fn begin_array<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.enter()?;
        self.inner.begin_array(w)
    }

    fn end_array<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.depth -= 1;
        self.inner.end_array(w)
    }

    fn begin_array_value<W: ?Sized + Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        self.inner.begin_array_value(w, first)
    }

    fn end_array_value<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.inner.end_array_value(w)
    }

    fn begin_object<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.enter()?;
        self.inner.begin_object(w)
    }

    fn end_object<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.depth -= 1;
        self.inner.end_object(w)
    }

    fn begin_object_key<W: ?Sized + Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        self.inner.begin_object_key(w, first)
    }

    fn end_object_key<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.inner.end_object_key(w)
    }

    fn begin_object_value<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.inner.begin_object_value(w)
    }

    fn end_object_value<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.inner.end_object_value(w)
    }
}

/// Maximum nesting of JSON text, measured without recursing.
fn depth(text: &str) -> usize {
    let (mut depth, mut max) = (0_usize, 0);
    let (mut in_string, mut escaped) = (false, false);
    for byte in text.bytes() {
        match byte {
            _ if escaped => escaped = false,
            b'\\' if in_string => escaped = true,
            b'"' => in_string = !in_string,
            _ if in_string => {}
            b'{' | b'[' => {
                depth += 1;
                max = max.max(depth);
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    max
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn nested(levels: usize) -> String {
        "[".repeat(levels) + &"]".repeat(levels)
    }

    #[test]
    fn output_matches_serde_json() {
        let value = json!({"a": [1, 2.5, {"b": []}], "c": {}, "d": "x\"[{", "e": null});
        assert_eq!(
            to_pretty(&value).unwrap(),
            serde_json::to_string_pretty(&value).unwrap()
        );
        assert_eq!(to_compact(&value).unwrap(), value.to_string());
    }

    #[test]
    fn the_limit_is_the_same_in_both_directions() {
        let deepest: Value = parse(&nested(MAX_DEPTH)).expect("at the limit");
        assert_eq!(
            parse::<Value>(&to_pretty(&deepest).unwrap()).unwrap(),
            deepest
        );

        let too_deep = Value::Array(vec![deepest]);
        let results = [
            to_pretty(&too_deep).map(drop),
            to_compact(&too_deep).map(drop),
            parse::<Value>(&nested(MAX_DEPTH + 1)).map(drop),
        ];
        for result in results {
            assert!(matches!(result, Err(Error::DepthLimit { .. })));
        }
    }

    /// Fields that are skipped may nest deeper, so depth is not what is wrong.
    #[test]
    fn other_errors_are_not_blamed_on_depth() {
        #[derive(serde::Deserialize, Debug)]
        struct Data {
            #[allow(dead_code)]
            n: i32,
        }
        let skipped = nested(MAX_DEPTH + 1);
        parse::<Data>(&format!(r#"{{"n": 1, "skipped": {skipped}}}"#)).unwrap();
        let error = parse::<Data>(&format!(r#"{{"n": "x", "skipped": {skipped}}}"#)).unwrap_err();
        assert!(error.to_string().contains("expected i32"), "{error}");
    }

    #[test]
    fn brackets_inside_strings_are_not_nesting() {
        let text = format!(r#"{{"s": "\"{}"}}"#, "[".repeat(500));
        assert_eq!(depth(&text), 1);
        assert!(parse::<Value>(&text).is_ok());
    }
}

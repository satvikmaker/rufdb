use serde::de::DeserializeOwned;

use crate::error::RufDbError;

/// The deepest nesting rufdb will read or write.
///
/// The limit has to exist: `serde_json` parses recursively, so with no cap a
/// deeply nested document overflows the stack and *aborts* the process. There
/// is no catching that — through the C FFI or either binding it takes the host
/// runtime down with it.
///
/// The value is set by the smallest stack rufdb can be called on, not by what
/// looks generous. Parsing costs roughly 480 bytes of stack per level, and the
/// caller's thread is not ours to choose: musl's default thread stack is 128
/// KiB (~278 levels), macOS gives a non-main thread 512 KiB, and only the main
/// thread gets 8 MiB. An earlier 1024 was sized against that 8 MiB main thread
/// and duly aborted a C caller on an ordinary worker thread — worse, it aborted
/// on *file contents*, in the band the check itself let through.
///
/// 120 costs ~58 KiB, fits every case above with room for the caller's own
/// frames, and sits just under `serde_json`'s own default ceiling of 127 —
/// which matters, because that ceiling is what a document has to clear on the
/// way back in. Writing anything deeper than the reader accepts is precisely
/// the "written but unreadable" failure this constant exists to prevent.
/// Documents this deep do not occur outside adversarial input.
///
/// Enforced on read *and* write, so rufdb never writes a file it would refuse
/// to read back.
pub const MAX_DEPTH: usize = 120;

/// Maximum nesting of a JSON document, measured without recursing.
///
/// Scanning the text is what makes the check safe: computing depth by parsing
/// first would already have blown the stack.
fn json_depth(text: &str) -> usize {
    let (mut depth, mut max, mut in_string, mut escaped) = (0usize, 0usize, false, false);
    for byte in text.bytes() {
        if in_string {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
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

/// Reject a document nested deeper than [`MAX_DEPTH`].
pub(crate) fn check_depth(text: &str) -> Result<(), RufDbError> {
    let depth = json_depth(text);
    if depth > MAX_DEPTH {
        return Err(RufDbError::DepthLimit {
            depth,
            max: MAX_DEPTH,
        });
    }
    Ok(())
}

/// Parse JSON, enforcing [`MAX_DEPTH`].
///
/// Depth is checked on the raw text first, so an over-deep document is a clean
/// error naming the depth rather than a stack overflow. `serde_json`'s own
/// recursion limit is deliberately left in place underneath as a backstop: it
/// accepts up to 127 levels, just above ours, so a document that somehow
/// slipped past the scanner still meets a hard stop instead of the stack.
pub(crate) fn parse_json<T>(s: &str) -> Result<T, RufDbError>
where
    T: DeserializeOwned,
{
    check_depth(s)?;
    let mut deserializer = serde_json::Deserializer::from_str(s);
    let value = T::deserialize(&mut deserializer).map_err(RufDbError::from)?;
    // `from_str` does this for us; doing it by hand means trailing garbage is
    // still rejected rather than silently ignored.
    deserializer.end().map_err(RufDbError::from)?;
    Ok(value)
}

// Private: these types are re-exported flat below, so `adapters::JSONFileSync`
// is the one public path to each. `browser` stays public — it is a
// feature-gated namespace, not a second route to the same items.
pub(crate) mod memory;
pub(crate) mod node;

#[cfg(feature = "browser")]
pub mod browser;

pub use memory::{Memory, MemorySync};
#[cfg(feature = "async")]
pub use node::{DataFile, JSONFile, TextFile};
pub use node::{DataFileSync, JSONFileSync, TextFileSync};

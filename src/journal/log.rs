//! What is in a journal file: a header, then a line for each change.
//!
//! Every line has a position, which only grows. The header says which position
//! the first line has, and up to which position the changes are already in the
//! JSON file. While the JSON file is being replaced, it says that for both
//! versions, so that it is right before and after.

use std::fs::File;
use std::io;
use std::ops::RangeInclusive;

use xxhash_rust::xxh3::xxh3_64_with_seed;

use crate::fs::{FileId, Links};

const MAGIC: &str = "rufdb-journal-1";
const FIELDS: usize = 14;
const FIELD: usize = 1 + 16;
/// The magic, the fields, and a newline.
pub(super) const HEADER: u64 = (MAGIC.len() + FIELDS * FIELD + 1) as u64;

/// The checksum in front of a change, with the space after it.
const CHECK: usize = 16 + 1;

/// A version of the JSON file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Base {
    /// The changes before this position are in it.
    pub at: u64,
    /// Of its contents.
    pub hash: u64,
    pub id: FileId,
}

impl Base {
    /// There is no such version.
    const NONE: Self = Self {
        at: u64::MAX,
        hash: 0,
        id: FileId {
            inode: 0,
            length: u64::MAX,
            modified: 0,
        },
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Header {
    /// Another one each time that the changes start over.
    pub epoch: u64,
    /// Whether somebody relies on it to survive a power cut. Then nobody may
    /// replace the JSON file in a way that does not.
    pub is_durable: bool,
    /// The position of the first line.
    pub start: u64,
    bases: [Base; 2],
}

impl Header {
    pub(super) fn new(epoch: u64, base: Base) -> Self {
        Self {
            epoch,
            is_durable: false,
            start: base.at,
            bases: [base, Base::NONE],
        }
    }

    pub(super) fn parse(bytes: &[u8]) -> Option<Self> {
        let text = str::from_utf8(bytes.get(..HEADER as usize)?).ok()?;
        let fields = text.strip_prefix(MAGIC)?.strip_suffix('\n')?;
        let mut numbers = [0; FIELDS];
        let mut words = fields.split(' ').skip(1);
        for number in &mut numbers {
            *number = u64::from_str_radix(words.next()?, 16).ok()?;
        }
        let [epoch, is_durable, start, bases @ .., _] = numbers;
        let base = |[at, hash, inode, length, modified]: [u64; 5]| Base {
            at,
            hash,
            id: FileId {
                inode,
                length,
                modified,
            },
        };
        let (first, second) = bases.split_at(5);
        let header = Self {
            epoch,
            is_durable: is_durable != 0,
            start,
            bases: [base(first.try_into().ok()?), base(second.try_into().ok()?)],
        };
        // With that, the checksum is right too.
        (header.to_text() == text).then_some(header)
    }

    pub(super) fn to_text(self) -> String {
        let numbers = self.bases.map(|Base { at, hash, id }| {
            let FileId {
                inode,
                length,
                modified,
            } = id;
            format!(" {at:016x} {hash:016x} {inode:016x} {length:016x} {modified:016x}")
        });
        let [first, second] = numbers;
        let text = format!(
            "{MAGIC} {:016x} {:016x} {:016x}{first}{second}",
            self.epoch, self.is_durable as u8, self.start
        );
        let check = xxh3_64_with_seed(text.as_bytes(), 0);
        format!("{text} {check:016x}\n")
    }

    /// Where the line at this position is in the file.
    pub(super) fn offset(&self, at: u64) -> u64 {
        HEADER + at.saturating_sub(self.start)
    }

    /// The positions that a journal of this length has.
    pub(super) fn positions(&self, length: u64) -> RangeInclusive<u64> {
        self.start..=self.start + (length - HEADER)
    }

    pub(super) fn find(&self, is_it: impl Fn(&Base) -> bool) -> Option<Base> {
        let mut bases = self.bases.into_iter();
        bases.find(|base| *base != Base::NONE && is_it(base))
    }

    /// The version with these contents. The newest may also be a copy, as long as
    /// the journal was copied with it. But when it is about to be replaced, the
    /// one before it has to be the same file: somebody who puts back what was
    /// there before wants to be rid of the changes.
    pub(super) fn version(&self, hash: u64, id: FileId) -> Option<Base> {
        let [first, second] = self.bases;
        let newest = if second == Base::NONE { first } else { second };
        self.find(|base| {
            let is_it = base.id == id || (*base == newest && base.id.length == id.length);
            base.hash == hash && is_it
        })
    }

    /// Say that `next` is about to replace `current`.
    pub(super) fn before(self, current: Base, next: Base) -> Self {
        let bases = [current, next];
        Self { bases, ..self }
    }

    /// Say that it has. `start` is the position of the first line.
    pub(super) fn after(self, base: Base, start: u64) -> Self {
        let bases = [base, Base::NONE];
        Self {
            start,
            bases,
            ..self
        }
    }
}

/// Append the line for a change at this position.
pub(super) fn push_line(patch: &str, epoch: u64, at: u64, out: &mut Vec<u8>) {
    let check = xxh3_64_with_seed(patch.as_bytes(), epoch ^ at);
    out.reserve(CHECK + patch.len() + 1);
    for shift in (0..16).rev() {
        out.push(b"0123456789abcdef"[(check >> (shift * 4)) as usize & 15]);
    }
    out.push(b' ');
    out.extend_from_slice(patch.as_bytes());
    out.push(b'\n');
}

/// The changes in a part of a journal that starts at this position, up to the
/// first line that is not whole, or not from this epoch. A crash can leave such
/// lines at the end.
#[derive(Debug)]
pub(super) struct Lines<'a> {
    bytes: &'a [u8],
    epoch: u64,
    /// The position after the changes so far.
    pub at: u64,
}

impl<'a> Lines<'a> {
    pub(super) fn new(bytes: &'a [u8], epoch: u64, at: u64) -> Self {
        Self { bytes, epoch, at }
    }
}

impl<'a> Iterator for Lines<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        let length = self.bytes.iter().position(|byte| *byte == b'\n')?;
        let (line, rest) = self.bytes.split_at(length);
        let (check, patch) = line.split_at_checked(CHECK)?;
        let check = str::from_utf8(check).ok()?.strip_suffix(' ')?;
        let check = u64::from_str_radix(check, 16).ok()?;
        if check != xxh3_64_with_seed(patch, self.epoch ^ self.at) {
            return None;
        }
        let patch = str::from_utf8(patch).ok()?;
        self.bytes = &rest[1..];
        self.at += length as u64 + 1;
        Some(patch)
    }
}

/// Read a part of a file: at most `limit` bytes.
pub(super) fn read_from(file: &File, mut offset: u64, limit: u64) -> io::Result<Vec<u8>> {
    let length = Links::of(file)?.length.saturating_sub(offset).min(limit);
    let mut bytes = vec![0; usize::try_from(length).map_err(io::Error::other)?];
    let mut filled = 0;
    while filled < bytes.len() {
        let result = read_at(file, &mut bytes[filled..], offset);
        match result {
            Ok(0) => break,
            Ok(count) => {
                filled += count;
                offset += count as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    bytes.truncate(filled);
    Ok(bytes)
}

#[cfg(unix)]
fn read_at(file: &File, bytes: &mut [u8], offset: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, bytes, offset)
}

#[cfg(unix)]
pub(super) fn write_at(file: &File, bytes: &[u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(file, bytes, offset)
}

#[cfg(windows)]
fn read_at(file: &File, bytes: &mut [u8], offset: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, bytes, offset)
}

#[cfg(windows)]
pub(super) fn write_at(file: &File, mut bytes: &[u8], mut offset: u64) -> io::Result<()> {
    while !bytes.is_empty() {
        let count = std::os::windows::fs::FileExt::seek_write(file, bytes, offset)?;
        if count == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        bytes = &bytes[count..];
        offset += count as u64;
    }
    Ok(())
}

/// Elsewhere there are no files to begin with.
#[cfg(not(any(unix, windows)))]
fn read_at(_: &File, _: &mut [u8], _: u64) -> io::Result<usize> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(not(any(unix, windows)))]
pub(super) fn write_at(_: &File, _: &[u8], _: u64) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: FileId = FileId {
        inode: 5,
        length: 9,
        modified: u64::MAX,
    };

    #[test]
    fn a_header_is_read_back() {
        let base = Base {
            at: 7,
            hash: u64::MAX,
            id: ID,
        };
        let header = Header::new(3, base);
        let text = header.to_text();
        assert_eq!(text.len() as u64, HEADER);
        assert_eq!(Header::parse(text.as_bytes()), Some(header));
        assert_eq!(header.find(|base| base.id == ID), Some(base));
        assert_eq!(header.find(|base| base.hash == 0), None);

        let next = Base { at: 90, ..base };
        let mut both = header.before(base, next);
        both.is_durable = true;
        let longer = both.to_text() + "and a line";
        assert_eq!(Header::parse(longer.as_bytes()), Some(both));

        for damaged in 0..text.len() {
            let mut bytes = text.clone().into_bytes();
            bytes[damaged] ^= 1;
            assert_eq!(Header::parse(&bytes), None);
            assert_eq!(Header::parse(&bytes[..damaged]), None);
        }
    }

    #[test]
    fn only_the_newest_version_can_be_a_copy() {
        let id = |inode| FileId { inode, ..ID };
        let base = |at, hash, inode| Base {
            at,
            hash,
            id: id(inode),
        };
        let (old, new) = (base(0, 1, 1), base(9, 2, 2));
        let header = Header::new(3, old);
        assert_eq!(header.version(1, id(7)), Some(old));
        let header = header.before(old, new);
        assert_eq!(header.version(1, id(1)), Some(old));
        assert_eq!(header.version(1, id(7)), None);
        assert_eq!(header.version(2, id(7)), Some(new));
        let header = header.after(new, 9);
        assert_eq!(header.version(1, id(1)), None);
        assert_eq!(header.version(2, id(7)), Some(new));
        assert_eq!(header.offset(0), HEADER);
    }

    #[test]
    fn lines_stop_at_the_first_that_is_not_whole() {
        let (epoch, start) = (0xabc, 1000);
        let mut bytes = vec![];
        let mut ends = vec![0];
        for patch in ["[1]", "[\"é\"]", "[3]"] {
            push_line(patch, epoch, start + bytes.len() as u64, &mut bytes);
            ends.push(bytes.len());
        }
        let count = |bytes: &[u8], epoch, start| Lines::new(bytes, epoch, start).count();
        assert_eq!(count(&bytes, epoch, start), 3);
        assert_eq!(count(&bytes, epoch + 1, start), 0);
        assert_eq!(count(&bytes, epoch, start + 1), 0);

        for end in 0..=bytes.len() {
            let mut lines = Lines::new(&bytes[..end], epoch, start);
            let whole = lines.by_ref().count();
            assert_eq!(whole, ends.iter().filter(|e| **e <= end).count() - 1);
            assert_eq!(lines.at, start + ends[whole] as u64);
        }
        // The change is there again, but not where it was made.
        let twice = [&bytes[..ends[1]], &bytes[..]].concat();
        assert_eq!(count(&twice, epoch, start), 1);
    }
}

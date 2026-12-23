//! The text of a JSON file, with changes on top.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

use xxhash_rust::xxh3::xxh3_64;

use super::text::{Item, Items, Malformed, lay_out, new_line, unquote};

/// A path longer than this is refused. What was changed is a tree in memory,
/// which is written and dropped recursively.
const MAX_PATH: usize = 128;

/// An object is searched from start to end up to this many members.
const SMALL: usize = 16;

/// JSON text that small changes can be made to in a small amount of time.
///
/// Only what a change goes through is taken apart, once. The rest stays the text
/// that it was, down to the spelling of its numbers and the order of its keys.
#[derive(Debug)]
pub(super) struct Document<'a> {
    text: &'a str,
    root: Node,
    /// How much was added on top of `text`, in bytes.
    added: usize,
}

#[derive(Debug)]
enum Node {
    /// A part of the document's text.
    Text(Range<usize>),
    /// The text of a value that a change brought.
    New(Box<str>),
    Array(Vec<Node>),
    Object(Box<Members>),
}

/// The change does not fit the document: it goes through something that is not
/// there, or its text is not a JSON Patch.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct DoesNotFit;

impl From<Malformed> for DoesNotFit {
    fn from(_: Malformed) -> Self {
        Self
    }
}

#[derive(Debug)]
enum Key {
    Text(Range<usize>),
    New(Box<str>),
}

impl Key {
    /// With its quotes.
    fn quoted<'a>(&'a self, text: &'a str) -> &'a str {
        match self {
            Self::Text(range) => &text[range.clone()],
            Self::New(key) => key,
        }
    }

    fn name<'a>(&'a self, text: &'a str) -> Option<Cow<'a, str>> {
        unquote(self.quoted(text))
    }
}

/// The members of an object, in order.
#[derive(Debug, Default)]
struct Members {
    /// Removing leaves a gap, so that the places in `index` stay right.
    slots: Vec<Option<(Key, Node)>>,
    gaps: usize,
    /// The slot of each name, by its hash. Empty for a small object, or if two
    /// names have the same hash.
    index: HashMap<u64, usize>,
}

impl Members {
    fn find(&self, name: &str, text: &str) -> Option<usize> {
        let is_it = |slot: &Option<(Key, Node)>| matches!(slot, Some((key, _)) if key.name(text).as_deref() == Some(name));
        if self.index.is_empty() {
            return self.slots.iter().position(is_it);
        }
        let slot = *self.index.get(&xxh3_64(name.as_bytes()))?;
        is_it(&self.slots[slot]).then_some(slot)
    }

    fn build_index(&mut self, text: &str) {
        self.index.clear();
        if self.slots.len() - self.gaps <= SMALL {
            return;
        }
        for (slot, member) in self.slots.iter().enumerate() {
            let Some((key, _)) = member else { continue };
            // A name with half of a surrogate pair cannot be looked for.
            let Some(name) = key.name(text) else { continue };
            if self.index.insert(xxh3_64(name.as_bytes()), slot).is_some() {
                self.index.clear();
                return;
            }
        }
    }

    fn push(&mut self, name: &str, node: Node, text: &str) {
        let quoted = serde_json::to_string(name).expect("a string is JSON");
        let slot = self.slots.len();
        self.slots.push(Some((Key::New(quoted.into()), node)));
        if self.index.is_empty() {
            // Once, when it stops being small. Again only after two equal
            // hashes, which do not happen.
            if slot - self.gaps == SMALL {
                self.build_index(text);
            }
        } else if self.index.insert(xxh3_64(name.as_bytes()), slot).is_some() {
            self.index.clear();
        }
    }

    fn remove(&mut self, slot: usize, name: &str, text: &str) {
        self.slots[slot] = None;
        self.gaps += 1;
        self.index.remove(&xxh3_64(name.as_bytes()));
        if self.gaps > SMALL && self.gaps * 2 > self.slots.len() {
            self.slots.retain(Option::is_some);
            self.gaps = 0;
            self.build_index(text);
        }
    }
}

impl Node {
    /// Take an array or an object apart, if it is not yet.
    fn open(&mut self, text: &str) -> Result<(), DoesNotFit> {
        let (source, offset) = match self {
            Self::Text(range) => (&text[range.clone()], Some(range.start)),
            Self::New(value) => (&**value, None),
            Self::Array(_) | Self::Object(_) => return Ok(()),
        };
        let part = |range: Range<usize>| match offset {
            Some(offset) => Self::Text(range.start + offset..range.end + offset),
            None => Self::New(source[range].into()),
        };
        let mut items = Items::of(source).ok_or(DoesNotFit)?;
        *self = if items.are_members() {
            let mut members = Members::default();
            while let Some(Item { key, value }) = items.next()? {
                let key = match offset {
                    Some(offset) => Key::Text(key.start + offset..key.end + offset),
                    None => Key::New(source[key].into()),
                };
                members.slots.push(Some((key, part(value))));
            }
            members.merge_duplicates(text);
            members.build_index(text);
            Self::Object(Box::new(members))
        } else {
            let mut array = vec![];
            while let Some(Item { value, .. }) = items.next()? {
                array.push(part(value));
            }
            Self::Array(array)
        };
        Ok(())
    }

    fn write(&self, text: &str, depth: usize, out: &mut String) -> Result<(), Malformed> {
        match self {
            Self::Text(range) => return lay_out(&text[range.clone()], depth, out),
            Self::New(value) => return lay_out(value, depth, out),
            Self::Array(items) if items.is_empty() => out.push_str("[]"),
            Self::Array(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    new_line(depth + 1, out);
                    item.write(text, depth + 1, out)?;
                }
                new_line(depth, out);
                out.push(']');
            }
            Self::Object(members) if members.slots.len() == members.gaps => out.push_str("{}"),
            Self::Object(members) => {
                out.push('{');
                for (i, (key, value)) in members.slots.iter().flatten().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    new_line(depth + 1, out);
                    out.push_str(key.quoted(text));
                    out.push_str(": ");
                    value.write(text, depth + 1, out)?;
                }
                new_line(depth, out);
                out.push('}');
            }
        }
        Ok(())
    }
}

impl Members {
    /// Of a name that occurs twice, parsers keep the last value.
    fn merge_duplicates(&mut self, text: &str) {
        let mut seen = HashMap::with_capacity(self.slots.len());
        for slot in 0..self.slots.len() {
            let Some((key, _)) = &self.slots[slot] else {
                continue;
            };
            let Some(name) = key.name(text) else { continue };
            let Some(first) = seen.insert(xxh3_64(name.as_bytes()), slot) else {
                continue;
            };
            let is_same = matches!(&self.slots[first], Some((key, _)) if key.name(text).as_ref() == Some(&name));
            if is_same {
                seen.insert(xxh3_64(name.as_bytes()), first);
                let (_, value) = self.slots[slot].take().expect("it was there");
                self.slots[first].as_mut().expect("it was there").1 = value;
                self.gaps += 1;
            }
        }
    }
}

/// One operation of a JSON Patch ([RFC 6902]): `add`, `remove` or `replace`.
///
/// [RFC 6902]: https://datatracker.ietf.org/doc/html/rfc6902
#[derive(Debug, Default)]
struct Operation<'a> {
    name: &'a str,
    path: Cow<'a, str>,
    value: Option<&'a str>,
}

impl<'a> Operation<'a> {
    fn parse(text: &'a str) -> Result<Self, DoesNotFit> {
        let mut members = Items::of(text).ok_or(DoesNotFit)?;
        let mut operation = Self::default();
        while let Some(Item { key, value }) = members.next()? {
            let value = &text[value];
            match &text[key] {
                "\"op\"" => operation.name = value.trim_matches('"'),
                "\"path\"" => operation.path = unquote(value).ok_or(DoesNotFit)?,
                "\"value\"" => operation.value = Some(value),
                _ => return Err(DoesNotFit),
            }
        }
        Ok(operation)
    }
}

/// `at` as an index into something of this length.
fn index(at: &str, length: usize) -> Result<usize, DoesNotFit> {
    let is_plain = at == "0" || !at.starts_with(['0', '+']);
    match at.parse() {
        Ok(index) if is_plain && index < length => Ok(index),
        _ => Err(DoesNotFit),
    }
}

impl<'a> Document<'a> {
    /// `text` has to be valid JSON.
    pub(super) fn new(text: &'a str) -> Self {
        Self {
            root: Node::Text(0..text.len()),
            text,
            added: 0,
        }
    }

    /// Apply a JSON Patch. If it does not fit, the document is no longer good
    /// for anything.
    pub(super) fn apply(&mut self, patch: &str) -> Result<(), DoesNotFit> {
        let mut operations = Items::of(patch).ok_or(DoesNotFit)?;
        if operations.are_members() {
            return Err(DoesNotFit);
        }
        while let Some(Item { value, .. }) = operations.next()? {
            self.apply_operation(&Operation::parse(&patch[value])?)?;
        }
        Ok(())
    }

    fn apply_operation(&mut self, operation: &Operation<'_>) -> Result<(), DoesNotFit> {
        let text = self.text;
        let path = operation.path.strip_prefix('/').ok_or(DoesNotFit)?;
        let unescape = |key: &'_ str| -> String { key.replace("~1", "/").replace("~0", "~") };
        let key_of = |key| match key {
            key if str::contains(key, '~') => Cow::Owned(unescape(key)),
            key => Cow::Borrowed(key),
        };

        let (parents, last) = match path.rsplit_once('/') {
            Some((parents, last)) => (Some(parents), key_of(last)),
            None => (None, key_of(path)),
        };
        let mut node = &mut self.root;
        for (depth, key) in parents.into_iter().flat_map(|p| p.split('/')).enumerate() {
            if depth + 2 > MAX_PATH {
                return Err(DoesNotFit);
            }
            node.open(text)?;
            node = match node {
                Node::Array(items) => {
                    let at = index(key, items.len())?;
                    &mut items[at]
                }
                Node::Object(members) => {
                    let slot = members.find(&key_of(key), text).ok_or(DoesNotFit)?;
                    &mut members.slots[slot].as_mut().ok_or(DoesNotFit)?.1
                }
                Node::Text(_) | Node::New(_) => return Err(DoesNotFit),
            };
        }

        node.open(text)?;
        let value = operation.value.map(|value| {
            self.added += value.len();
            Node::New(value.into())
        });
        match (node, operation.name, value) {
            (Node::Array(items), "add", Some(value)) => {
                let at = match &*last {
                    "-" => items.len(),
                    at => index(at, items.len() + 1)?,
                };
                items.insert(at, value);
            }
            (Node::Array(items), "replace", Some(value)) => {
                let at = index(&last, items.len())?;
                items[at] = value;
            }
            (Node::Array(items), "remove", None) => {
                items.remove(index(&last, items.len())?);
            }
            (Node::Object(members), name @ ("add" | "replace"), Some(value)) => {
                match members.find(&last, text) {
                    Some(slot) => members.slots[slot].as_mut().ok_or(DoesNotFit)?.1 = value,
                    None if name == "add" => {
                        self.added += last.len();
                        members.push(&last, value, text);
                    }
                    None => return Err(DoesNotFit),
                }
            }
            (Node::Object(members), "remove", None) => {
                let slot = members.find(&last, text).ok_or(DoesNotFit)?;
                members.remove(slot, &last, text);
            }
            _ => return Err(DoesNotFit),
        }
        Ok(())
    }

    /// The whole document, laid out like `JSON.stringify(value, null, 2)` does.
    pub(super) fn to_text(&self) -> Result<String, Malformed> {
        let mut out = String::with_capacity(self.text.len() + self.added + self.added / 2);
        self.root.write(self.text, 0, &mut out)?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests;

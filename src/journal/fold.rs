//! Putting the changes of a journal in the JSON file.

use std::fs::{File, OpenOptions};
use std::path::Path;
use std::time::Duration;

use xxhash_rust::xxh3::xxh3_64;

use super::log::{self, Base, HEADER, Header};
use super::{Snapshot, journal_path, open_if_there};
use crate::error::{Error, Operation};
use crate::fs::{self, FileId, Flush, Links, LockFile, Staged};

/// While somebody keeps writing, what was folded cannot be cut off the journal.
/// Once it is this long, they have to wait until it can.
const TOO_LONG: u64 = 64 << 20;

/// Below this, it is not worth it to make the journal shorter.
const SHORT: u64 = 1 << 20;

/// Fold the changes that there are now. Others can go on making changes: only
/// putting the new file in place takes the lock.
///
/// Returns whether it is done. If not, somebody held the lock for longer than
/// `patience`.
pub(super) fn fold(path: &Path, durable: bool, patience: Duration) -> Result<bool, Error> {
    fold_with(path, durable, patience, None)
}

/// Fold all changes, and delete the journal and the lock file, unless somebody
/// else uses them.
pub(super) fn finish(path: &Path, durable: bool, patience: Duration) -> Result<bool, Error> {
    let Some(lock) = LockFile::lock_within(path, patience)? else {
        return Ok(false);
    };
    fold_with(path, durable, patience, Some(&lock))?;

    let journal_path = journal_path(path)?;
    let options = OpenOptions::new().read(true).write(true).clone();
    let journal = open_if_there(&journal_path, &options, Operation::Write)?;
    let is_used = |journal: File| cfg!(unix) && journal.try_lock().is_err();
    if !journal.is_some_and(is_used) {
        fs::remove(&journal_path)?;
        lock.remove(path)?;
    }
    Ok(true)
}

fn fold_with(
    path: &Path,
    durable: bool,
    patience: Duration,
    held: Option<&LockFile>,
) -> Result<bool, Error> {
    let journal_path = journal_path(path)?;
    let error = |e| Error::io(Operation::Write, &journal_path, e);
    let mut lock = held.cloned();
    loop {
        let Some(snapshot) = Snapshot::take(path)? else {
            return Ok(true);
        };
        let Some((text, at)) = snapshot.fold().map_err(|e| e.in_file(path))? else {
            return Ok(true);
        };
        let header = snapshot.log.expect("the changes are from it").header;
        if lock.is_none() && header.offset(at) > TOO_LONG {
            lock = LockFile::lock_within(path, patience)?;
            if lock.is_none() {
                return Ok(false);
            }
            continue;
        }

        let flush = if durable {
            Flush::Everything
        } else {
            // Until now the old file and the journal had everything. Do not
            // risk that for a file that might be empty after a power cut.
            Flush::Contents
        };
        let staged = Staged::new(path, &text, flush)?;
        let next = Base {
            at,
            hash: xxh3_64(text.as_bytes()),
            id: staged.id(),
        };

        let _lock = match &lock {
            Some(lock) => lock.clone(),
            None => match LockFile::lock_within(path, patience)? {
                Some(lock) => lock,
                None => return Ok(false),
            },
        };
        let options = OpenOptions::new().read(true).write(true).clone();
        let Some(journal) = open_if_there(&journal_path, &options, Operation::Write)? else {
            continue;
        };
        let start = log::read_from(&journal, 0, HEADER).map_err(error)?;
        if Header::parse(&start) != Some(header) || FileId::of(path)? != Some(snapshot.base.id) {
            // Somebody replaced the file, or folded it.
            continue;
        }

        // First the journal, then the file: see the `log` module.
        let header = header.with_next(snapshot.base, next);
        log::write_at(&journal, header.to_text().as_bytes(), 0).map_err(error)?;
        if durable {
            journal.sync_data().map_err(error)?;
        }
        staged.commit()?;

        let end = Links::of(&journal).map_err(error)?.length;
        if end == header.offset(at) && end > SHORT {
            // All of it is folded.
            journal.set_len(HEADER).map_err(error)?;
            let shorter = header.starting_at(at).to_text();
            log::write_at(&journal, shorter.as_bytes(), 0).map_err(error)?;
        }
        return Ok(true);
    }
}

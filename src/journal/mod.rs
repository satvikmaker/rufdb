//! Small changes to a large JSON file, each in the same small amount of time.
//!
//! Replacing the file takes as long as writing all of it. So a change is
//! appended to `.<name>.journal` beside it instead, as a JSON Patch on a line of
//! its own. About once a second a thread in the background folds the changes
//! into the JSON file, which it replaces in one atomic step, as every other
//! write does.
//!
//! Everything in this crate that reads the file adds the changes that are not in
//! it yet, so to them it is always up to date. Every writer takes the same lock.
//! A program that is killed leaves the journal behind, for the next one to read.
//!
//! This is for the language bindings in this repository. It is not a part of the
//! public API, and can change in any release.

mod background;
mod document;
mod fold;
mod log;
mod text;

use std::fs::{File, OpenOptions};
use std::hash::{BuildHasher, RandomState};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, SystemTime};

use xxhash_rust::xxh3::xxh3_64;

pub use background::fold_all;

use crate::error::{Error, Operation};
use crate::fs::{self, FileId, Flush, Links, LockFile, WriteLock};
use background::Job;
use document::Document;
use log::{Base, HEADER, Header, Lines};

/// JSON text laid out as every JSON file here is, with two spaces. The JSON
/// writers of JavaScript and Python are several times as fast without that.
pub fn lay_out(json: &str) -> Result<String, Error> {
    // Not much is saved by a closer guess.
    let mut text = String::with_capacity(json.len() * 2);
    text::lay_out(json, 0, &mut text).map_err(|text::Malformed| Error::custom("not JSON"))?;
    Ok(text)
}

fn journal_path(path: &Path) -> Result<PathBuf, Error> {
    fs::sibling(Operation::Write, path, "journal")
}

fn open_if_there(path: &Path, options: &OpenOptions, op: Operation) -> Result<Option<File>, Error> {
    match fs::open(path, options) {
        Ok(file) => Ok(Some(file)),
        // The last two are for paths where there cannot be such a file. Whoever
        // opens the JSON file itself gets a better error, or none.
        Err(e)
            if matches!(
                e.kind(),
                ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::InvalidFilename
            ) =>
        {
            Ok(None)
        }
        Err(e) => Err(Error::io(op, path, e)),
    }
}

/// The JSON file, and the changes that are not in it yet, at one moment.
#[derive(Debug)]
struct Snapshot {
    text: String,
    base: Base,
    /// `None` if there is no journal, or it is about another version of the
    /// file: somebody replaced that, and what they wrote counts.
    log: Option<Log>,
}

#[derive(Debug)]
struct Log {
    header: Header,
    /// Everything after the changes that are in the file.
    bytes: Vec<u8>,
}

impl Snapshot {
    /// Takes no lock. The two files are read one after the other, so it can take
    /// more than one attempt to get two that belong together.
    fn take(path: &Path) -> Result<Option<Self>, Error> {
        let journal_path = journal_path(path)?;
        let read_journal = || -> Result<Option<(Header, Vec<u8>)>, Error> {
            // Somebody can be writing the header right now, and not every system
            // hides that. A journal that is damaged stays that way.
            for pause in [100, 200, 400, 800, 0].map(Duration::from_micros) {
                let options = OpenOptions::new().read(true).clone();
                let Some(file) = open_if_there(&journal_path, &options, Operation::Read)? else {
                    break;
                };
                let bytes = log::read_from(&file, 0, u64::MAX)
                    .map_err(|e| Error::io(Operation::Read, &journal_path, e))?;
                if bytes.is_empty() {
                    break;
                }
                if let Some(header) = Header::parse(&bytes) {
                    return Ok(Some((header, bytes)));
                }
                thread::sleep(pause);
            }
            Ok(None)
        };

        let mut journal = read_journal()?;
        loop {
            let Some((text, id)) = fs::read(path)? else {
                return Ok(None);
            };
            let hash = xxh3_64(text.as_bytes());
            let mut base = Base { at: 0, hash, id };
            let Some((header, mut bytes)) = journal else {
                return Ok(Some(Self {
                    text,
                    base,
                    log: None,
                }));
            };
            if let Some(known) = header.version(hash, id) {
                base.at = known.at;
                let start = usize::try_from(header.offset(known.at)).unwrap_or(usize::MAX);
                bytes.drain(..start.min(bytes.len()));
                let log = Some(Log { header, bytes });
                return Ok(Some(Self { text, base, log }));
            }
            // Either the file is newer than the journal that was read, or it was
            // replaced by somebody who does not know about journals.
            let again = read_journal()?;
            journal = again.filter(|(again, _)| *again != header);
        }
    }

    fn lines(&self) -> Lines<'_> {
        match &self.log {
            Some(log) => Lines::new(&log.bytes, log.header.epoch, self.base.at),
            None => Lines::new(&[], 0, 0),
        }
    }

    /// The JSON file as it is with the changes in it, if there are any. Also the
    /// position after them.
    fn fold(&self) -> Result<Option<(String, u64)>, Error> {
        let mut lines = self.lines();
        let mut document = Document::new(&self.text);
        for patch in lines.by_ref() {
            document.apply(patch).map_err(|_| does_not_fit())?;
        }
        if lines.at == self.base.at {
            return Ok(None);
        }
        let text = document.to_text().map_err(|_| does_not_fit())?;
        Ok(Some((text, lines.at)))
    }
}

/// Checksums tell that the journal is about this file, and what was written to
/// it. So this is a bug.
fn does_not_fit() -> Error {
    Error::custom("the journal has a change that does not fit the JSON file")
}

fn not_read() -> Error {
    Error::custom("the journal was used before its file was read")
}

/// Read a text file, with the changes from its journal, if it has one. `None` if
/// it does not exist.
pub(crate) fn read(path: &Path) -> Result<Option<String>, Error> {
    let Some(snapshot) = Snapshot::take(path)? else {
        return Ok(None);
    };
    let folded = snapshot.fold().map_err(|e| e.in_file(path))?;
    Ok(Some(folded.map_or(snapshot.text, |(text, _)| text)))
}

/// Replace a file, and delete its journal: the changes there are not for the new
/// contents. Without the lock, somebody could start one, and fold it over them.
pub(crate) fn replace(path: &Path, text: &str, flush: Flush, lock: WriteLock) -> Result<(), Error> {
    let result = fs::replace(path, text, flush)
        .and_then(|_| journal_path(path))
        .and_then(|journal| fs::remove(&journal));
    match lock {
        // So that a file that is only written has nothing beside it.
        WriteLock::Own(lock) => result.and(lock.remove(path)),
        WriteLock::Transaction(lock) => {
            // It can have ended meanwhile, and then this was the last to hold it.
            drop(lock);
            result
        }
        WriteLock::Impossible => result,
    }
}

/// What happened to the file since the last time.
#[derive(Debug, PartialEq, Eq)]
pub enum Since {
    /// Nothing.
    Unchanged,
    /// Somebody made these changes, each a JSON Patch on a line of its own.
    Changes(String),
    /// Something else: [`read`](Journal::read) it again.
    Replaced,
    /// There is no file. [`replace`](Journal::replace) it.
    Missing,
}

/// How far the changes in memory go.
#[derive(Debug, Clone, Copy)]
struct Seen {
    /// The version of the JSON file that was there.
    base: Base,
    /// The epoch of the journal, if there was one, and the position in it.
    epoch: Option<u64>,
    at: u64,
    /// Whether the JSON file has another id if it was changed after it was read.
    /// If it was new then, both can have happened within one tick of the clock.
    is_told: bool,
}

/// The journal of a JSON file, for one of those who change it.
#[derive(Debug)]
pub struct Journal {
    path: PathBuf,
    journal_path: PathBuf,
    durable: bool,
    lock: Option<LockFile>,
    /// Whether this holds the lock.
    held: bool,
    /// The journal, if it was opened to write to it.
    file: Option<Arc<File>>,
    /// Its header.
    header: Option<Header>,
    /// The one with changes that nobody flushed. By now `file` can be another.
    unflushed: Option<Arc<File>>,
    seen: Option<Seen>,
    was_read: bool,
    /// The next line. Kept, so that not every change needs memory of its own.
    line: Vec<u8>,
    job: Arc<Job>,
}

impl Journal {
    pub fn new(path: &Path, durable: bool) -> Result<Self, Error> {
        // The background has to find it even if the current directory changes.
        let absolute =
            std::path::absolute(path).map_err(|e| Error::io(Operation::Read, path, e))?;
        Ok(Self {
            journal_path: journal_path(&absolute)?,
            job: Arc::new(Job::new(absolute.clone(), durable)),
            path: absolute,
            durable,
            lock: None,
            held: false,
            file: None,
            header: None,
            unflushed: None,
            seen: None,
            was_read: false,
            line: vec![],
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The JSON file, and the changes that are not in it yet, each a JSON Patch
    /// on a line of its own. `None` if there is no file.
    pub fn read(&mut self) -> Result<Option<(String, String)>, Error> {
        let is_first = !std::mem::replace(&mut self.was_read, true);
        self.forget();
        let started = SystemTime::now();
        let Some(snapshot) = Snapshot::take(&self.path)? else {
            return Ok(None);
        };
        let mut lines = snapshot.lines();
        let changes = joined(&mut lines);
        self.seen = Some(Seen {
            base: snapshot.base,
            epoch: snapshot.log.as_ref().map(|log| log.header.epoch),
            at: lines.at,
            is_told: snapshot.base.id.tells_changes_since(started),
        });
        if is_first && !changes.is_empty() {
            self.job.there_is_work_of_others();
        }
        Ok(Some((snapshot.text, changes)))
    }

    /// Take the lock, unless somebody else has it.
    pub fn try_lock(&mut self) -> Result<bool, Error> {
        if !self.held {
            self.held = LockFile::try_lock(&self.path, &mut self.lock)?;
        }
        Ok(self.held)
    }

    /// Wait for the lock. That does not need the journal, so it can be done on
    /// another thread. Then give it to [`locked_with`](Self::locked_with).
    pub fn wait_for_lock(path: &Path) -> Result<Lock, Error> {
        LockFile::lock(path).map(Lock)
    }

    pub fn locked_with(&mut self, lock: Lock) {
        self.lock = Some(lock.0);
        self.held = true;
    }

    fn needs_lock(&self) -> Result<&LockFile, Error> {
        let lock = self.lock.as_ref().filter(|_| self.held);
        lock.ok_or_else(|| Error::custom("the journal was used without its lock"))
    }

    /// Find out what others did to the file. Needs the lock.
    pub fn since(&mut self) -> Result<Since, Error> {
        self.needs_lock()?;
        let id = FileId::of(&self.path)?;
        if let (Some(seen), Some(file)) = (self.seen, &self.file)
            && id == Some(seen.base.id)
            && self.is_current(file, seen.at)?
        {
            return Ok(Since::Unchanged);
        }
        let since = self.look(id);
        if !matches!(since, Ok(Since::Unchanged | Since::Changes(_))) {
            self.forget();
        }
        since
    }

    /// The slow part of [`since`](Self::since).
    fn look(&mut self, mut id: Option<FileId>) -> Result<Since, Error> {
        if !self.needs_lock()?.is_at(&self.path)? {
            // The directory was moved, and there may be another in its place.
            self.unlock()?;
            self.lock = None;
            if !self.try_lock()? {
                let path = self.path.display();
                return Err(Error::custom(format!(
                    "{path} is another file now, and somebody else is changing it: try again"
                )));
            }
            id = FileId::of(&self.path)?;
        }
        let Some(id) = id else {
            return Ok(Since::Missing);
        };
        let Some(seen) = self.seen else {
            return Ok(Since::Replaced);
        };
        if self.file.is_none() && id == seen.base.id {
            if !seen.is_told && !self.still_has(seen.base)? {
                return Ok(Since::Replaced);
            }
            if seen.epoch.is_none() && !fs::exists(&self.journal_path) {
                return Ok(Since::Unchanged);
            }
        }
        self.catch_up(seen, id)
    }

    /// Whether the JSON file has these contents.
    fn still_has(&mut self, base: Base) -> Result<bool, Error> {
        let started = SystemTime::now();
        let read = fs::read(&self.path)?;
        let is_same = read.is_some_and(|(text, _)| xxh3_64(text.as_bytes()) == base.hash);
        if let Some(seen) = &mut self.seen {
            seen.is_told = is_same && base.id.tells_changes_since(started);
        }
        Ok(is_same)
    }

    fn error(&self, op: Operation) -> impl FnOnce(std::io::Error) -> Error {
        let path = self.journal_path.clone();
        move |e| Error::io(op, &path, e)
    }

    /// Whether nobody wrote to the journal, or replaced it.
    fn is_current(&self, file: &File, at: u64) -> Result<bool, Error> {
        let Some(header) = &self.header else {
            return Ok(false);
        };
        let links = Links::of(file).map_err(self.error(Operation::Read))?;
        if links.length != header.offset(at) || !links.has_name {
            return Ok(false);
        }
        if cfg!(unix) {
            return Ok(true);
        }
        // Here a file without a name looks like any other.
        let on_disk = open_if_there(
            &self.journal_path,
            OpenOptions::new().read(true),
            Operation::Read,
        )?;
        let Some(on_disk) = on_disk else {
            return Ok(false);
        };
        let bytes = log::read_from(&on_disk, 0, HEADER).map_err(self.error(Operation::Read))?;
        Ok(Header::parse(&bytes).as_ref() == Some(header))
    }

    /// The journal as it is on disk now.
    fn reopened(&mut self) -> Result<Option<Arc<File>>, Error> {
        if let (true, Some(file)) = (cfg!(unix), self.file.take())
            && fs::is_at(&file, &self.journal_path, Operation::Read)?
        {
            return Ok(Some(file));
        }
        let options = OpenOptions::new().read(true).write(true).clone();
        let file = open_if_there(&self.journal_path, &options, Operation::Write)?;
        Ok(file.map(Arc::new))
    }

    /// Read what others wrote to the journal.
    fn catch_up(&mut self, seen: Seen, id: FileId) -> Result<Since, Error> {
        let Some(file) = self.reopened()? else {
            return Ok(Since::Replaced);
        };
        let read = |offset, limit| {
            log::read_from(&file, offset, limit).map_err(self.error(Operation::Read))
        };
        let length = Links::of(&file)
            .map_err(self.error(Operation::Read))?
            .length;
        let Some(header) = Header::parse(&read(0, HEADER)?) else {
            return Ok(Since::Replaced);
        };
        let at = if seen.epoch == Some(header.epoch) {
            seen.at
        } else {
            match header.find(|base| base.id == seen.base.id) {
                Some(base) if seen.epoch.is_none() => base.at,
                _ => return Ok(Since::Replaced),
            }
        };
        // It was folded by somebody, or it is the one that was there before.
        let base = match header.find(|base| base.id == id) {
            Some(base) => base,
            None if seen.base.id == id => seen.base,
            None => return Ok(Since::Replaced),
        };
        let positions = header.positions(length);
        if !positions.contains(&at) || base.at > *positions.end() {
            return Ok(Since::Replaced);
        }

        let tail = read(header.offset(at), u64::MAX)?;
        let mut lines = Lines::new(&tail, header.epoch, at);
        let changes = joined(&mut lines);
        let end = header.offset(lines.at);
        if end < length {
            // Whoever wrote the rest was killed before it was a whole line.
            file.set_len(end).map_err(self.error(Operation::Write))?;
        }
        self.seen = Some(Seen {
            base,
            epoch: Some(header.epoch),
            at: lines.at,
            is_told: seen.is_told,
        });
        self.header = Some(header);
        self.job.uses(&file);
        self.file = Some(file);
        if changes.is_empty() {
            Ok(Since::Unchanged)
        } else {
            Ok(Since::Changes(changes))
        }
    }

    /// Add a change, a JSON Patch without newlines, to what the file has. Needs
    /// the lock, and what [`since`](Self::since) said to be done.
    ///
    /// With `flush`, it survives a power cut once this returns.
    pub fn append(&mut self, patch: &str, flush: bool) -> Result<(), Error> {
        self.needs_lock()?;
        if self.file.is_none() {
            // It was read a moment ago, so if it has changes, they are known.
            let seen = self.seen.ok_or_else(not_read)?;
            if seen.epoch.is_none() || self.catch_up(seen, seen.base.id)? == Since::Replaced {
                self.start()?;
            }
        }
        if self.durable && self.header.is_some_and(|header| !header.is_durable) {
            self.make_durable()?;
        }
        let (Some(file), Some(header), Some(seen)) = (&self.file, &self.header, &mut self.seen)
        else {
            return Err(not_read());
        };
        self.line.clear();
        log::push_line(patch, header.epoch, seen.at, &mut self.line);
        let offset = header.offset(seen.at);
        let result = log::write_at(file, &self.line, offset)
            .and_then(|()| if flush { file.sync_data() } else { Ok(()) });
        if let Err(e) = result {
            // The checksum of half a line is wrong, so this is only to be tidy.
            let _ = file.set_len(offset);
            return Err(Error::io(Operation::Write, &self.journal_path, e));
        }
        if self.durable && !flush {
            self.unflushed = Some(Arc::clone(file));
        }
        seen.at += self.line.len() as u64;
        self.job.there_is_work();
        Ok(())
    }

    /// Start a journal for the JSON file as it is.
    fn start(&mut self) -> Result<(), Error> {
        let seen = self.seen.as_mut().ok_or_else(not_read)?;
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(true);
        // Whoever may not read the data may not read the changes. But all who
        // change them have to be able to write here, even if the file itself is
        // marked as read-only: nobody writes to that, it is replaced.
        #[cfg(unix)]
        let permissions = fs::permissions(&self.path)?.map(|mut permissions| {
            use std::os::unix::fs::PermissionsExt;
            permissions.set_mode(permissions.mode() | 0o600);
            permissions
        });
        #[cfg(not(unix))]
        let permissions = None;
        fs::keep_private(&mut options);
        let file = fs::open_sibling(Operation::Create, &self.journal_path, &options)?;

        let base = Base { at: 0, ..seen.base };
        let header = Header::new(RandomState::new().hash_one(()), base);
        let result = (|| {
            if let Some(permissions) = permissions {
                file.set_permissions(permissions)?;
            }
            log::write_at(&file, header.to_text().as_bytes(), 0)
        })();
        result.map_err(|e| Error::io(Operation::Write, &self.journal_path, e))?;

        *seen = Seen {
            base,
            epoch: Some(header.epoch),
            at: 0,
            is_told: seen.is_told,
        };
        self.header = Some(header);
        self.job.uses(self.file.insert(Arc::new(file)));
        Ok(())
    }

    /// A change is of no use without the file that it is a change to, which
    /// anybody can have written, and without the name of the journal. From now on
    /// everybody who folds it is as careful.
    fn make_durable(&mut self) -> Result<(), Error> {
        let flush = |path: &Path| {
            // Windows only flushes a file that is open for writing.
            let options = OpenOptions::new().read(true).write(cfg!(windows)).clone();
            let result = fs::open(path, &options).and_then(|file| file.sync_all());
            result.map_err(|e| Error::io(Operation::Flush, path, e))
        };
        flush(&self.path)?;
        if cfg!(unix) {
            flush(fs::directory(&self.path))?;
        }
        if let (Some(file), Some(mut header)) = (&self.file, self.header) {
            header.is_durable = true;
            // Flushed with the change.
            log::write_at(file, header.to_text().as_bytes(), 0)
                .map_err(self.error(Operation::Write))?;
            self.header = Some(header);
        }
        Ok(())
    }

    /// Replace the JSON file. Needs the lock.
    pub fn replace(&mut self, text: &str) -> Result<(), Error> {
        self.needs_lock()?;
        self.forget();
        let id = fs::replace(&self.path, text, Flush::if_durable(self.durable))?;
        fs::remove(&self.journal_path)?;
        let hash = xxh3_64(text.as_bytes());
        self.seen = Some(Seen {
            base: Base { at: 0, hash, id },
            epoch: None,
            at: 0,
            is_told: false,
        });
        // If it is durable, this was flushed, with all changes before it.
        self.unflushed = None;
        Ok(())
    }

    /// For when what was read, or appended, did not end up in memory: the next
    /// [`since`](Self::since) says to read the file again.
    pub fn forget(&mut self) {
        self.file = None;
        self.seen = None;
    }

    pub fn unlock(&mut self) -> Result<(), Error> {
        if self.held {
            self.held = false;
            if let Some(lock) = &self.lock {
                lock.unlock()?;
            }
        }
        Ok(())
    }

    /// Makes sure that the changes so far survive a power cut. It can be done on
    /// another thread, while others are made.
    pub fn flush(&self) -> impl FnOnce() -> Result<(), Error> + Send + use<> {
        // The others are in the JSON file, which was flushed when it was replaced.
        let (file, path) = (self.unflushed.clone(), self.journal_path.clone());
        move || match file {
            Some(file) => file
                .sync_data()
                .map_err(|e| Error::io(Operation::Flush, &path, e)),
            None => Ok(()),
        }
    }

    /// What is left to do: put the changes in the JSON file, and delete the
    /// journal and the lock file. It can be done on another thread.
    ///
    /// The journal can be used again after that.
    pub fn close(&mut self) -> Result<impl FnOnce() -> Result<(), Error> + Send + use<>, Error> {
        self.unlock()?;
        let used = self.lock.take().is_some();
        if let Some(file) = &self.unflushed {
            // It stays open for `flush`, but nobody here uses it any more.
            let _ = file.unlock();
        }
        self.forget();
        let job = Arc::clone(&self.job);
        Ok(move || if used { job.finish() } else { Ok(()) })
    }
}

impl Drop for Journal {
    fn drop(&mut self) {
        self.job.abandon();
    }
}

/// The lock of a JSON file.
#[derive(Debug)]
pub struct Lock(LockFile);

fn joined(lines: &mut Lines<'_>) -> String {
    let mut changes = String::new();
    for patch in lines {
        changes.push_str(patch);
        changes.push('\n');
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn journal(durable: bool) -> (tempfile::TempDir, Journal) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("db.json");
        std::fs::write(&path, "[]").unwrap();
        (directory, Journal::new(&path, durable).unwrap())
    }

    fn update(journal: &mut Journal, flush: bool) -> Result<(), Error> {
        while !journal.try_lock()? {}
        if journal.since()? == Since::Replaced {
            journal.read()?;
        }
        journal.append(r#"[{"op":"add","path":"/0","value":0}]"#, flush)?;
        journal.unlock()
    }

    /// Between an update and its flush, anything can happen to the journal.
    #[test]
    fn a_change_waits_for_its_flush() {
        let (_directory, mut journal) = journal(true);
        update(&mut journal, false).unwrap();
        journal.read().unwrap();
        assert!(journal.file.is_none() && journal.unflushed.is_some());
        journal.flush()().unwrap();

        update(&mut journal, false).unwrap();
        let close = journal.close().unwrap();
        assert!(journal.unflushed.is_some());
        close().unwrap();
        journal.flush()().unwrap();
        if cfg!(unix) {
            assert!(!fs::exists(&journal.journal_path));
        }
    }

    #[test]
    fn whoever_shares_a_durable_journal_is_as_careful() {
        let (_directory, mut one) = journal(false);
        update(&mut one, false).unwrap();
        assert!(!one.header.unwrap().is_durable && one.unflushed.is_none());
        let mut two = Journal::new(&one.path, true).unwrap();
        update(&mut two, true).unwrap();
        assert!(two.header.unwrap().is_durable);
        update(&mut one, false).unwrap();
        fold::fold(&one.path, false, Duration::from_secs(1)).unwrap();
        let snapshot = Snapshot::take(&one.path).unwrap().unwrap();
        assert!(snapshot.log.unwrap().header.is_durable);
        update(&mut one, false).unwrap();
        update(&mut two, true).unwrap();
        assert_eq!(read(&one.path).unwrap().unwrap().matches('0').count(), 5);
    }

    #[test]
    fn using_it_in_the_wrong_order_is_an_error() {
        let (_directory, mut journal) = journal(false);
        assert!(journal.since().is_err());
        assert!(journal.append("[]", false).is_err());
        assert!(journal.replace("[]").is_err());
        assert!(journal.try_lock().unwrap());
        assert!(journal.append("[]", false).is_err());
    }
}

//! The `rufdb` command-line tool.

use std::env;
use std::ffi::OsString;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rufdb::{Error, SyncAdapter, adapters::JsonFileSync, json_merge_patch};
use serde_json::{Map, Value};

const HELP: &str = "\
Read and edit a JSON file from the command line.

Usage: rufdb <file> <command>

Commands:
  get [path]         Print the file, or the value at a path
  set <path> <json>  Set the value at a path, creating what is missing
  delete <path>      Delete the value at a path
  patch <json>       Apply a JSON Merge Patch (RFC 7396)
  init [json]        Create the file, with {} unless given something else

Options:
  -h, --help         Print this help
  -V, --version      Print the version

A path is keys and array indexes joined by dots, like posts.0.title. Setting the
index just past the end of an array appends to it. Values are JSON, so strings
need quotes of their own: '\"text\"'.

Edits are atomic, and keep the other values and the order of the keys. Any
number of rufdb commands can edit a file at once.

Examples:
  rufdb db.json init '{\"posts\": []}'
  rufdb db.json set posts.0 '{\"title\": \"Hello\"}'
  rufdb db.json get posts.0.title
  rufdb db.json patch '{\"theme\": \"dark\"}'
  rufdb db.json delete posts.0
";

enum Command {
    Help,
    Version,
    Get(PathBuf, Option<String>),
    Set(PathBuf, String, Value),
    Delete(PathBuf, String),
    Patch(PathBuf, Value),
    Init(PathBuf, Value),
}

fn main() -> ExitCode {
    let command = match parse_arguments(env::args_os().skip(1).collect()) {
        Ok(command) => command,
        Err(message) => {
            eprintln!("error: {message}\n\nRun rufdb --help for usage.");
            return ExitCode::from(2);
        }
    };
    let printed = match run(command) {
        Ok(output) => io::stdout().write_all(output.as_bytes()),
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::FAILURE;
        }
    };
    match printed {
        Ok(()) => ExitCode::SUCCESS,
        // The reader stopped early, as in `rufdb db.json get | head -1`.
        Err(e) if e.kind() == ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: failed to print: {e}");
            ExitCode::FAILURE
        }
    }
}

fn parse_arguments(arguments: Vec<OsString>) -> Result<Command, String> {
    if arguments.iter().any(|a| a == "--help" || a == "-h") {
        return Ok(Command::Help);
    }
    if arguments.iter().any(|a| a == "--version" || a == "-V") {
        return Ok(Command::Version);
    }

    // A file name can be any bytes; everything after it has to be text.
    let mut arguments = arguments.into_iter();
    let file = arguments.next().ok_or("no file given")?;
    let rest: Vec<String> = arguments
        .map(|a| {
            a.into_string()
                .map_err(|a| format!("not valid UTF-8: {}", a.to_string_lossy()))
        })
        .collect::<Result<_, _>>()?;
    let rest: Vec<&str> = rest.iter().map(String::as_str).collect();

    let file = PathBuf::from(file);
    Ok(match rest[..] {
        ["get"] => Command::Get(file, None),
        ["get", path] => Command::Get(file, Some(path.into())),
        ["set", path, json] => Command::Set(file, path.into(), parse_value(json)?),
        ["delete", path] => Command::Delete(file, path.into()),
        ["patch", json] => Command::Patch(file, parse_value(json)?),
        ["init"] => Command::Init(file, Value::Object(Map::new())),
        ["init", json] => Command::Init(file, parse_value(json)?),
        [] => return Err("no command given".into()),
        ["get" | "set" | "delete" | "patch" | "init", ..] => {
            return Err(format!("wrong number of arguments for '{}'", rest[0]));
        }
        [unknown, ..] => return Err(format!("unknown command '{unknown}'")),
    })
}

fn parse_value(json: &str) -> Result<Value, String> {
    serde_json::from_str(json).map_err(|e| format!("'{json}' is not JSON: {e}"))
}

/// Carry out a command, returning what to print.
fn run(command: Command) -> Result<String, Error> {
    match command {
        Command::Help => return Ok(HELP.into()),
        Command::Version => return Ok(concat!("rufdb ", env!("CARGO_PKG_VERSION"), "\n").into()),
        Command::Get(file, path) => {
            let data = read(&file)?;
            let value = match &path {
                None => &data,
                Some(path) => get(&data, path)?,
            };
            return Ok(format!("{value:#}\n"));
        }
        Command::Set(file, path, value) => edit(&file, |data| set(data, &path, value))?,
        Command::Delete(file, path) => {
            // Fails if there is no file, where `edit` would start from `{}`.
            read(&file)?;
            edit(&file, |data| delete(data, &path))?;
        }
        Command::Patch(file, patch) => edit(&file, |data| {
            json_merge_patch(data, &patch);
            Ok(())
        })?,
        Command::Init(file, data) => {
            let file = JsonFileSync::new(file);
            let _lock = file.lock()?;
            if SyncAdapter::<Value>::read(&file)?.is_some() {
                let path = file.path().display();
                return Err(Error::custom(format!("{path} already exists")));
            }
            file.write(&data)?;
        }
    }
    Ok(String::new())
}

fn read(file: &Path) -> Result<Value, Error> {
    JsonFileSync::new(file)
        .read()?
        .ok_or_else(|| Error::custom(format!("{} does not exist", file.display())))
}

fn edit(file: &Path, change: impl FnOnce(&mut Value) -> Result<(), Error>) -> Result<(), Error> {
    rufdb::RufDBSync::new(JsonFileSync::new(file), Value::Object(Map::new())).transaction(change)
}

fn segments(path: &str) -> Result<Vec<&str>, Error> {
    let segments: Vec<_> = path.split('.').collect();
    if segments.contains(&"") {
        return Err(Error::custom(format!("'{path}' has an empty segment")));
    }
    Ok(segments)
}

/// Read a segment as an array index: `7`, but not `+7` or `07`.
fn index(segment: &str) -> Option<usize> {
    let index = segment.parse().ok()?;
    (usize::to_string(&index) == segment).then_some(index)
}

fn get<'a>(data: &'a Value, path: &str) -> Result<&'a Value, Error> {
    segments(path)?
        .into_iter()
        .try_fold(data, |value, segment| match value {
            Value::Object(object) => object.get(segment),
            Value::Array(array) => array.get(index(segment)?),
            _ => None,
        })
        .ok_or_else(|| Error::custom(format!("nothing at '{path}'")))
}

fn set(data: &mut Value, path: &str, value: Value) -> Result<(), Error> {
    let segments = segments(path)?;
    let mut target = data;
    for (i, segment) in segments.iter().enumerate() {
        // A container that has to be created takes the shape of what goes in it.
        if target.is_null() && i > 0 {
            *target = match index(segment) {
                Some(_) => Value::Array(vec![]),
                None => Value::Object(Map::new()),
            };
        }
        target = match target {
            Value::Object(object) => object.entry(*segment).or_insert(Value::Null),
            Value::Array(array) => {
                let length = array.len();
                let index = index(segment).filter(|&i| i <= length).ok_or_else(|| {
                    let array = match &segments[..i] {
                        [] => "the array in the file".into(),
                        path => format!("'{}'", path.join(".")),
                    };
                    Error::custom(format!(
                        "'{segment}' is not an index into {array}, which has length {length}"
                    ))
                })?;
                if index == length {
                    array.push(Value::Null);
                }
                &mut array[index]
            }
            _ => return Err(not_a_container(&segments[..i])),
        };
    }
    *target = value;
    Ok(())
}

fn delete(data: &mut Value, path: &str) -> Result<(), Error> {
    let segments = segments(path)?;
    let (last, parents) = segments.split_last().expect("split yields at least one");
    let parent = parents.iter().try_fold(data, |value, segment| match value {
        Value::Object(object) => object.get_mut(*segment),
        Value::Array(array) => array.get_mut(index(segment)?),
        _ => None,
    });
    let deleted = match parent {
        Some(Value::Object(object)) => {
            let before = object.len();
            // Unlike `remove`, this keeps the other keys in order.
            object.retain(|key, _| key != last);
            object.len() < before
        }
        Some(Value::Array(array)) => match index(last).filter(|&i| i < array.len()) {
            Some(index) => {
                array.remove(index);
                true
            }
            None => false,
        },
        _ => false,
    };
    if deleted {
        Ok(())
    } else {
        Err(Error::custom(format!("nothing at '{path}'")))
    }
}

fn not_a_container(path: &[&str]) -> Error {
    Error::custom(match path {
        [] => "the file does not hold an object or an array".into(),
        _ => format!("'{}' is not an object or an array", path.join(".")),
    })
}

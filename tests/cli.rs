//! The `rufdb` command, run as a program.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use tempfile::{TempDir, tempdir};

/// A directory to run commands in.
struct Cli(TempDir);

impl Cli {
    fn new() -> Self {
        Self(tempdir().unwrap())
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rufdb"));
        command.current_dir(&self.0).args(arguments);
        command
    }

    /// The exit status, standard output and standard error.
    fn run(&self, arguments: &[&str]) -> (i32, String, String) {
        let output = self.command(arguments).output().unwrap();
        (
            output.status.code().unwrap(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }

    fn ok(&self, arguments: &[&str]) -> String {
        let (status, stdout, stderr) = self.run(arguments);
        assert_eq!((status, stderr.as_str()), (0, ""), "{arguments:?}");
        stdout
    }

    fn fails(&self, arguments: &[&str], message: &str) {
        let expected = (1, String::new(), format!("error: {message}\n"));
        assert_eq!(self.run(arguments), expected, "{arguments:?}");
    }

    fn path(&self) -> PathBuf {
        self.0.path().join("db.json")
    }

    /// The database, without its whitespace.
    fn contents(&self) -> String {
        let text = fs::read_to_string(self.path()).unwrap();
        text.split_whitespace().collect()
    }
}

#[test]
fn the_examples_in_the_help_work() {
    let cli = Cli::new();
    let help = cli.ok(&["--help"]);
    let (_, examples) = help.split_once("Examples:\n").unwrap();
    let mut printed = String::new();
    for example in examples.lines() {
        let example = example.trim().strip_prefix("rufdb ").unwrap();
        let (words, quoted) = example.split_once(" '").unwrap_or((example, ""));
        let arguments: Vec<_> = words.split(' ').chain(quoted.strip_suffix('\'')).collect();
        printed += &cli.ok(&arguments);
    }
    assert_eq!(printed, "\"Hello\"\n");
    assert_eq!(cli.contents(), r#"{"posts":[],"theme":"dark"}"#);
}

#[test]
fn get_prints_the_file_or_a_value_in_it() {
    let cli = Cli::new();
    fs::write(cli.path(), r#"{"0": {"a": [10, "x"]}}"#).unwrap();
    assert_eq!(cli.ok(&["db.json", "get", "0.a.1"]), "\"x\"\n");
    assert_eq!(cli.ok(&["db.json", "get", "0.a"]), "[\n  10,\n  \"x\"\n]\n");
    assert_eq!(cli.ok(&["db.json", "get"]).lines().count(), 8);

    for path in ["1", "0.a.2", "0.a.+1", "0.a.01", "0.a.x", "0.a.0.b"] {
        cli.fails(&["db.json", "get", path], &format!("nothing at '{path}'"));
    }
    cli.fails(&["db.json", "get", "a..b"], "'a..b' has an empty segment");
    cli.fails(&["other.json", "get"], "other.json does not exist");
}

#[test]
fn set_creates_what_is_missing() {
    let cli = Cli::new();
    cli.ok(&["db.json", "set", "posts.0.tags.0", "\"rust\""]);
    cli.ok(&["db.json", "set", "posts.0.tags.1", "\"json\""]);
    cli.ok(&["db.json", "set", "posts.0.tags.0", "null"]);
    let contents = r#"{"posts":[{"tags":[null,"json"]}]}"#;
    assert_eq!(cli.contents(), contents);

    cli.fails(
        &["db.json", "set", "posts.5", "1"],
        "'5' is not an index into 'posts', which has length 1",
    );
    cli.fails(
        &["db.json", "set", "posts.0.tags.1.x", "1"],
        "'posts.0.tags.1' is not an object or an array",
    );
    assert_eq!(cli.contents(), contents);

    cli.ok(&["list.json", "init", "[1, 2]"]);
    cli.fails(
        &["list.json", "set", "x", "1"],
        "'x' is not an index into the array in the file, which has length 2",
    );
}

#[test]
fn delete_removes_one_thing() {
    let cli = Cli::new();
    cli.ok(&["db.json", "init", r#"{"z":1,"list":[1,2,3],"a":2,"m":3}"#]);
    cli.ok(&["db.json", "delete", "list.1"]);
    cli.ok(&["db.json", "delete", "a"]);
    assert_eq!(cli.contents(), r#"{"z":1,"list":[1,3],"m":3}"#);
    for path in ["a", "list.2", "z.y"] {
        cli.fails(
            &["db.json", "delete", path],
            &format!("nothing at '{path}'"),
        );
    }
    cli.fails(&["other.json", "delete", "a"], "other.json does not exist");
}

#[test]
fn edits_keep_the_order_of_keys_and_every_digit_of_numbers() {
    let cli = Cli::new();
    let before = r#"{"z":99999999999999999999999,"a":1.10,"m":1e+30,"b":{"y":1,"x":2}}"#;
    fs::write(cli.path(), before).unwrap();
    cli.ok(&["db.json", "set", "new", "0.10"]);
    cli.ok(&["db.json", "patch", r#"{"a":null,"b":{"y":null,"w":3}}"#]);
    assert_eq!(
        cli.contents(),
        r#"{"z":99999999999999999999999,"m":1e+30,"b":{"x":2,"w":3},"new":0.10}"#
    );
}

#[test]
fn init_never_overwrites() {
    let cli = Cli::new();
    cli.ok(&["db.json", "init"]);
    cli.fails(&["db.json", "init", "[]"], "db.json already exists");
    assert_eq!(cli.contents(), "{}");
}

#[test]
fn commands_running_at_once_do_not_lose_each_others_edits() {
    let cli = Cli::new();
    let spawn = |i| {
        let key = format!("key{i}");
        cli.command(&["db.json", "set", &key, "1"]).spawn().unwrap()
    };
    let commands: Vec<_> = (0..20).map(spawn).collect();
    for mut command in commands {
        assert!(command.wait().unwrap().success());
    }
    assert_eq!(cli.contents().matches(":1").count(), 20);
}

#[test]
fn usage_errors_exit_with_2_and_touch_nothing() {
    let cli = Cli::new();
    for (arguments, message) in [
        (&[][..], "no file given"),
        (&["db.json"], "no command given"),
        (&["db.json", "make"], "unknown command 'make'"),
        (
            &["db.json", "set", "a"],
            "wrong number of arguments for 'set'",
        ),
        (
            &["db.json", "get", "a", "b"],
            "wrong number of arguments for 'get'",
        ),
        (&["db.json", "set", "a", "Hello"], "'Hello' is not JSON"),
    ] {
        let (status, stdout, stderr) = cli.run(arguments);
        assert_eq!((status, stdout.as_str()), (2, ""), "{arguments:?}");
        assert!(stderr.starts_with(&format!("error: {message}")), "{stderr}");
    }
    assert!(!cli.path().exists());
}

#[test]
fn help_and_version_work_anywhere() {
    let cli = Cli::new();
    assert_eq!(cli.ok(&["db.json", "set", "--help"]), cli.ok(&["-h"]));
    let version = concat!("rufdb ", env!("CARGO_PKG_VERSION"), "\n");
    assert_eq!(cli.ok(&["--version"]), version);
    assert_eq!(cli.ok(&["-V"]), version);
}

#[test]
fn a_reader_that_stops_early_is_not_an_error() {
    let cli = Cli::new();
    fs::write(cli.path(), format!("[{}0]", "0,".repeat(100_000))).unwrap();
    let mut command = cli.command(&["db.json", "get"]);
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
}

/// Linux only: macOS does not allow such names, and Windows has its own.
#[cfg(target_os = "linux")]
#[test]
fn file_names_need_not_be_utf8() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let cli = Cli::new();
    let name = OsStr::from_bytes(b"caf\xe9.json");
    let status = cli.command(&[]).arg(name).args(["set", "a", "1"]).status();
    assert!(status.unwrap().success());
    assert!(cli.0.path().join(name).exists());
}

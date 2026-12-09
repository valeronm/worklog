mod agents;
mod completions;
mod context;
mod documents;
mod json;
mod serve;
mod setup;
mod store;
mod upgrade;
mod usage;

use agents::{hook_command, init_line, lines, snapshot, snapshot_without_cache};
use completions::fish_left_out;
use usage::commands;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{OnceLock, mpsc};
use std::time::{Duration, Instant};

use serde_json::Value;

const SUMMARY: (&str, &str) = ("summary = \"\"", "summary = \"Pin four\"");
const LANTERN_HERE: &str = "lantern — claimed at ~/projects/lantern: A thing\n  (no facts)\n";
const DESK: &str = "desk — this machine: A machine\n  (no facts)\n";
const DUE: &str = "due — before acting on one, read Open work in the worklog skill;\n`worklog show <id>` for one, `worklog due`, run here, for all:\n";
const CLOSING: &str = "Durable facts and ideas, by name where they fit and counted where not —\n\
     `worklog facts <topic>` for a topic's facts,\n\
     `worklog ideas <topic>` for a topic's ideas,\n\
     `worklog show <topic>/<name> [...]` to read one or several,\n\
     `worklog followups <topic>` for open work.\n\
     Before designing a change, search for each thing it touches, under every\n\
     word it goes by: `worklog search <term> --topic <topic>`.\n\
     Read the worklog skill before capturing, writing or triaging.\n";
const NOT_SET_UP: &str = "worklog: this machine is not set up; run `worklog init`\n";
const RELEASES: &str = "WORKLOG_RELEASES";
const OVERRIDE: &str = "WORKLOG_HOME";
const SESSIONS: [(&str, &str); 3] = [
    ("Claude Code", "CLAUDE_CODE_SESSION_ID"),
    ("Codex", "CODEX_THREAD_ID"),
    ("Antigravity", "ANTIGRAVITY_CONVERSATION_ID"),
];

struct Ran {
    stdout: String,
    stderr: String,
    code: Option<i32>,
}

impl From<Output> for Ran {
    fn from(output: Output) -> Ran {
        Ran {
            stdout: String::from_utf8(output.stdout).unwrap(),
            stderr: String::from_utf8(output.stderr).unwrap(),
            code: output.status.code(),
        }
    }
}

fn run_as(mut program: Command, dir: &Path, args: &[&str]) -> Ran {
    let output = program.current_dir(dir).args(args).output();
    Ran::from(output.expect("the binary runs"))
}

fn fed(mut program: Command, dir: &Path, args: &[&str], input: &str) -> Ran {
    let mut child = (program.current_dir(dir).args(args))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the binary runs");
    let mut stdin = child.stdin.take().expect("a piped stdin");
    // A run that never reads its input may have ended before it is written.
    let _ = stdin.write_all(input.as_bytes());
    drop(stdin);
    Ran::from(child.wait_with_output().expect("the binary ends"))
}

struct Host {
    _kept: tempfile::TempDir,
    root: PathBuf,
    linked: std::cell::OnceCell<tempfile::TempDir>,
    on_path: bool,
}

impl Host {
    fn new() -> Host {
        let kept = tempfile::tempdir().expect("a temp dir");
        let root = fs::canonicalize(kept.path()).expect("the temp dir's own path");
        fs::create_dir_all(root.join("home/projects/lantern")).unwrap();
        let host = Host {
            _kept: kept,
            root,
            linked: std::cell::OnceCell::new(),
            on_path: false,
        };
        fs::create_dir(host.unpublished()).unwrap();
        host
    }

    fn unpublished(&self) -> PathBuf {
        self.root.join("unpublished")
    }

    fn set_up(name: &str) -> Host {
        let host = Host::new();
        let store = host.store();
        host.created_on(name, &store)
    }

    fn sharing(&self, name: &str) -> Host {
        let host = Host::new();
        let store = self.store();
        let store = store.to_str().unwrap();
        let made = host.ok(&["join", name, "--store", store, "--summary", "A machine"]);
        assert_eq!(made, format!("{name} created\n"));
        host
    }

    fn created_on(self, name: &str, store: &Path) -> Host {
        assert_eq!(self.init(name, store), format!("{name} created\n"));
        self
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    fn store(&self) -> PathBuf {
        self.root.join("store")
    }

    fn init(&self, name: &str, store: &Path) -> String {
        let store = store.to_str().unwrap();
        self.ok(&["init", name, "--store", store, "--summary", "A machine"])
    }

    fn run_in(&self, dir: &Path, args: &[&str]) -> Ran {
        run_as(self.program(&binary()), dir, args)
    }

    /// Has `PATH` find the binary of each command `program` makes as `worklog`, as on a host it
    /// is installed on.
    fn on_path(mut self) -> Host {
        self.on_path = true;
        self
    }

    fn finding_as_worklog(&self, binary: &Path) -> OsString {
        let linked = self
            .linked
            .get_or_init(|| tempfile::tempdir().expect("a temp dir"));
        let link = linked.path().join("worklog");
        let _ = fs::remove_file(&link);
        let binary = fs::canonicalize(binary).expect("the binary");
        std::os::unix::fs::symlink(binary, &link).unwrap();
        path_finding(&link)
    }

    /// A command running `binary` on this host, away from the network and the real home; what a
    /// test sets on it afterwards wins.
    fn program(&self, binary: &Path) -> Command {
        let mut program = Command::new(binary);
        if self.on_path {
            program.env("PATH", self.finding_as_worklog(binary));
        }
        for (_, variable) in SESSIONS {
            program.env_remove(variable);
        }
        (program.env(RELEASES, self.unpublished()))
            .env(OVERRIDE, self.root.join("next"))
            .env("HOME", self.home())
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_STATE_HOME");
        program
    }

    fn found(&self) -> Command {
        let mut program = self.program(&binary());
        if !self.on_path {
            program.env("PATH", self.finding_as_worklog(&binary()));
        }
        program
    }

    fn run(&self, args: &[&str]) -> Ran {
        self.run_in(&self.home(), args)
    }

    fn ok_in(&self, dir: &Path, args: &[&str]) -> String {
        let ran = self.run_in(dir, args);
        assert_eq!(ran.stderr, "", "{args:?}");
        assert_eq!(ran.code, Some(0), "{args:?}");
        ran.stdout
    }

    fn ok(&self, args: &[&str]) -> String {
        self.ok_in(&self.home(), args)
    }

    fn drafted(&self, args: &[&str], edits: &[(&str, &str)]) -> PathBuf {
        let ran = self.run(args);
        assert_eq!(ran.code, Some(0), "{args:?}: {}", ran.stderr);
        let printed = ran.stdout;
        let path = PathBuf::from(printed.strip_suffix('\n').expect("one line"));
        assert!(path.starts_with(self.root.join("next/drafts")), "{printed}");
        let mut text = fs::read_to_string(&path).expect("the draft");
        let shown = format!("worklog: the draft holds:\n{text}");
        assert!(
            ran.stderr.is_empty()
                || ran.stderr == shown
                || ran.stderr.starts_with("worklog: the draft is saved by "),
            "{args:?}: {}",
            ran.stderr
        );
        for (from, to) in edits {
            assert!(text.contains(from), "{from:?} in {text}");
            text = text.replacen(from, to, 1);
        }
        fs::write(&path, text).unwrap();
        path
    }

    fn json_in(&self, dir: &Path, args: &[&str]) -> Value {
        let printed = self.ok_in(dir, &[args, &["--json"]].concat());
        one_value(&printed).unwrap_or_else(|| panic!("{args:?} printed {printed:?}"))
    }

    fn json(&self, args: &[&str]) -> Value {
        self.json_in(&self.home(), args)
    }

    fn id(&self, target: &str) -> String {
        let shown = self.json(&["show", target]);
        shown["document"].as_str().expect("a document")[..8].to_owned()
    }

    fn row(&self, target: &str, rest: &str) -> String {
        format!("{}  {rest}\n", self.id(target))
    }

    fn claim_of(&self, topic: &str) -> String {
        let placed = self.json(&["where", topic]);
        placed[0]["document"].as_str().expect("a claim")[..8].to_owned()
    }

    fn topic(&self, name: &str) -> String {
        self.drafted(
            &["new", "topic", name],
            &[("summary = \"\"", "summary = \"A thing\"")],
        );
        self.ok(&["save", name])
    }

    fn fact(&self, kind: &str, address: &str) {
        let confirmed = ("confirmed = ", "confirmed = 2026-01-05 # ");
        self.drafted(&["new", kind, address], &[SUMMARY, confirmed]);
        self.ok(&["save", address]);
    }

    fn stocked() -> Host {
        static BUILT: OnceLock<Stocked> = OnceLock::new();
        let built = BUILT.get_or_init(|| {
            let host = Host::set_up("desk");
            host.topic("lantern");
            host.topic("atlas");
            host.fact("fact", "lantern/relay");
            host.fact("fact", "lantern/fuse");
            host.fact("idea", "lantern/dimmer");
            Stocked {
                store: host.store().to_str().unwrap().to_owned(),
                files: (snapshot(&host).into_iter())
                    .filter_map(|(path, bytes)| Some((path, bytes?)))
                    .collect(),
            }
        });
        let host = Host::new();
        for (path, bytes) in &built.files {
            let target = host.root.join(path);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::write(target, bytes).unwrap();
        }
        let config = host.root.join("next/config.toml");
        let held = fs::read_to_string(&config).expect("the config");
        assert!(held.contains(&built.store), "{held}");
        let moved = held.replace(&built.store, host.store().to_str().unwrap());
        fs::write(&config, moved).unwrap();
        host
    }

    fn followup(&self, summary: &str) -> String {
        self.followup_with(summary, &[])
    }

    fn followup_with(&self, summary: &str, rest: &[&str]) -> String {
        let line = [
            "new",
            "followup",
            "--topics",
            "lantern",
            "--summary",
            summary,
        ];
        let triggered = (rest.iter()).any(|arg| ["--look-again", "--touching"].contains(arg));
        let trigger: &[&str] = if triggered {
            &[]
        } else {
            &["--look-again", "2999-12-31", "--why", "Later"]
        };
        let stored = self.ok(&[&line[..], trigger, rest].concat());
        let (id, version) = halves(&stored);
        assert!(is_hex(id, 8), "{stored}");
        assert!(is_hex(version, 12), "{stored}");
        id.to_owned()
    }

    fn due(&self, summary: &str, rest: &[&str]) -> String {
        let dated = ["--look-again", "2000-01-01", "--why", "The fuse blew"];
        self.followup_with(summary, &[&dated, rest].concat())
    }

    fn entry(&self, name: &str) -> String {
        let label = format!("2026-10-09-{name}");
        self.drafted(
            &["new", "entry", name, "--date", "2026-10-09"],
            &[SUMMARY, ("topics = []", "topics = [\"lantern\"]")],
        );
        assert_stored(&self.ok(&["save", &label]), &label);
        label
    }

    fn version_files(&self) -> Vec<PathBuf> {
        let mut found = Vec::new();
        version_files(&self.store(), &mut found);
        found
    }

    fn file_of(&self, version: &str) -> PathBuf {
        (self.version_files().into_iter())
            .find(|file| file.to_str().unwrap().contains(version))
            .unwrap_or_else(|| panic!("the file of version {version}"))
    }

    // A sync replaces a file by a rename, which changes its directory's modification time.
    fn damaged(&self, version: &str) {
        let file = self.file_of(version);
        let replacement = file.with_extension("partial");
        fs::write(&replacement, "not a version\n").unwrap();
        fs::rename(&replacement, &file).unwrap();
    }

    // A document directory changed within the cache's settling time is read again whatever
    // the cache holds, so a scenario of what the cache answers backdates every one first.
    fn settled(&self) {
        let earlier = std::time::SystemTime::now() - Duration::from_hours(1);
        for file in self.version_files() {
            let dir = file.parent().unwrap();
            fs::File::open(dir).unwrap().set_modified(earlier).unwrap();
        }
    }
}

struct Stocked {
    store: String,
    files: Vec<(PathBuf, Vec<u8>)>,
}

fn unclaimed(dir: &Path) -> String {
    format!(
        "{} is claimed by no topic — `worklog new topic <name>` opens one to write from what it \
         holds, then `worklog claim <name>`, run here, places it\n",
        dir.display()
    )
}

fn opened(sections: &[&str]) -> String {
    [sections, &[CLOSING]].concat().join("\n")
}

fn one_value(printed: &str) -> Option<Value> {
    let value = printed.strip_suffix('\n')?;
    if value.trim() != value {
        return None;
    }
    serde_json::from_str(value).ok()
}

fn fill(opened: &Value, edits: &[(&str, &str)]) {
    let path = opened["path"].as_str().expect("a draft's path");
    let mut text = fs::read_to_string(path).expect("the draft");
    for (from, to) in edits {
        assert!(text.contains(from), "{from:?} in {text}");
        text = text.replacen(from, to, 1);
    }
    fs::write(path, text).unwrap();
}

fn assert_written(written: &Value, label: &str) {
    assert_version(written, label, "stale_links");
}

fn assert_ended(ended: &Value, label: &str) {
    assert_version(ended, label, "linked_from");
}

fn assert_version(written: &Value, label: &str, last: &str) {
    let keys: Vec<&String> = written.as_object().expect("an object").keys().collect();
    let held = ["document", "label", "version", last];
    assert_eq!(keys, held, "{written}");
    assert!(
        is_hex(written["document"].as_str().unwrap(), 32),
        "{written}"
    );
    assert_eq!(written["label"], label, "{written}");
    let hash = written["version"]
        .as_str()
        .and_then(|id| id.strip_prefix("b3-"));
    assert!(hash.is_some_and(|hash| is_hex(hash, 64)), "{written}");
}

fn is_hex(text: &str, length: usize) -> bool {
    text.len() == length && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn halves(line: &str) -> (&str, &str) {
    line.strip_suffix('\n')
        .and_then(|line| line.rsplit_once(' '))
        .unwrap_or_else(|| panic!("two words on one line: {line:?}"))
}

fn undated(listed: &str) -> String {
    listed
        .split_inclusive('\n')
        .map(|line| line.split_once("  ").expect("a date, then the row").1)
        .collect()
}

fn assert_stored(printed: &str, label: &str) {
    let (shown, version) = halves(printed);
    assert_eq!(shown, label, "{printed}");
    assert!(is_hex(version, 12), "{printed}");
}

fn assert_refused(ran: &Ran, code: i32, stderr: &str) {
    assert_eq!(ran.stdout, "");
    assert_eq!(ran.stderr, stderr);
    assert_eq!(ran.code, Some(code));
}

fn version_files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            version_files(&path, found);
        } else if path.extension().is_some_and(|e| e == "md") {
            found.push(path);
        }
    }
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_tree(&path, &target);
        } else {
            fs::copy(&path, &target).unwrap();
        }
    }
}

fn binary() -> PathBuf {
    static CANONICAL: OnceLock<PathBuf> = OnceLock::new();
    let canonical =
        || fs::canonicalize(env!("CARGO_BIN_EXE_worklog")).expect("the binary's own path");
    CANONICAL.get_or_init(canonical).clone()
}

fn path_finding(binary: &Path) -> OsString {
    let ahead = binary.parent().map(Path::to_path_buf).into_iter();
    let rest = std::env::var_os("PATH").unwrap_or_default();
    std::env::join_paths(ahead.chain(std::env::split_paths(&rest))).expect("a path")
}

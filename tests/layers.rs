//! A convention nothing checks is one a routine edit falsifies.

use std::fs;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn src() -> PathBuf {
    root().join("src")
}

fn crates() -> PathBuf {
    root().join("crates")
}

fn layer(name: &str) -> PathBuf {
    crates().join(name).join("src")
}

fn program_sources() -> Vec<(String, String)> {
    let mut found = Vec::new();
    sources(&src(), &mut found);
    sources(&crates(), &mut found);
    found
}

fn from_root(path: &str) -> String {
    let file = Path::new(path)
        .strip_prefix(root())
        .expect("a file of the repository");
    file.display().to_string()
}

// A chain rustfmt breaks across lines matches only with all whitespace removed.
fn squeezed(text: &str) -> String {
    text.split_whitespace().collect()
}

fn files(path: &Path, extension: &str, found: &mut Vec<(String, String)>) {
    if path.is_dir() {
        for entry in fs::read_dir(path).expect("readable source directory") {
            files(&entry.expect("readable entry").path(), extension, found);
        }
    } else if path.extension().is_some_and(|e| e == extension) {
        found.push((
            path.display().to_string(),
            fs::read_to_string(path).expect("readable source"),
        ));
    }
}

fn sources(path: &Path, found: &mut Vec<(String, String)>) {
    files(path, "rs", found);
}

// The adapters and the web server reach the host.
const WITH_STD: [&str; 2] = ["wiring", "web"];

// A crate without `std` names none of `std`'s files, clock, environment or process, and
// prints nothing.
fn without_std() -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(crates())
        .expect("the crates")
        .map(|entry| {
            entry
                .expect("a crate")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| !WITH_STD.contains(&name.as_str()))
        .collect();
    names.sort_unstable();
    names
}

fn std_taken_back(text: &str) -> Vec<String> {
    let code = uncommented(outside_tests(text));
    (tokens(&code).windows(3))
        .filter(|run| *run == ["extern", "crate", "std"])
        .map(|_| "takes `std` back".to_owned())
        .collect()
}

#[test]
fn every_crate_but_the_wiring_and_web_builds_without_std() {
    let names = without_std();
    assert!(names.len() > WITH_STD.len());
    for name in names {
        let root = layer(&name).join("lib.rs");
        assert_eq!(violations(&root, std_kept), [""; 0]);
        assert_eq!(violations(&layer(&name), std_taken_back), [""; 0]);
    }
}

fn std_kept(text: &str) -> Vec<String> {
    let code = uncommented(text);
    let declared = (tokens(&code).windows(5)).any(|run| run == ["#", "!", "[", "no_std", "]"]);
    if declared {
        Vec::new()
    } else {
        vec!["does not declare `#![no_std]`".to_owned()]
    }
}

#[test]
fn a_crate_root_that_keeps_std_is_found() {
    let declared = "//! The model.\n\n#![no_std]\n\nextern crate alloc;\n";
    assert_eq!(std_kept(declared), [""; 0]);
    for kept in [
        "//! The model.\n\nextern crate alloc;\n",
        "// #![no_std]\nextern crate alloc;\n",
        "#![cfg_attr(not(test), no_std)]\n",
    ] {
        assert_eq!(std_kept(kept), ["does not declare `#![no_std]`"], "{kept}");
    }
}

#[test]
fn a_file_that_takes_std_back_is_found() {
    for clean in [
        "#[cfg(test)]\nmod tests {\n    extern crate std;\n}\n",
        "// extern crate std;\nextern crate alloc;",
    ] {
        assert_eq!(std_taken_back(clean), [""; 0], "{clean}");
    }
    for broken in [
        "extern crate std;",
        "extern crate std as host;",
        "#[cfg(test)]\nextern crate std;",
        "#[cfg(test)]\nmod tried {\n    extern crate std;\n}\n",
    ] {
        assert_eq!(std_taken_back(broken), ["takes `std` back"], "{broken}");
    }
}

// A line of the usage log is a format of the store, worded by the file that writes it.
const WORDS_ITS_OWN_LINE: &str = "crates/wiring/src/fs/usage.rs";

#[test]
fn a_result_is_given_its_json_form_by_the_command_line_alone() {
    let mut found = Vec::new();
    sources(&layer("wiring"), &mut found);
    let naming: Vec<String> = found
        .iter()
        .filter(|(_, text)| text.contains("serde_json"))
        .map(|(path, _)| from_root(path))
        .collect();
    assert_eq!(naming, [WORDS_ITS_OWN_LINE]);
}

#[test]
fn a_result_s_json_carries_every_field_under_the_convention() {
    let found = program_sources();
    assert!(!found.is_empty());
    for (path, text) in found {
        let text = squeezed(&text);
        for needle in [
            "serde(skip",
            "skip_serializing",
            "serde(flatten",
            "serde(untagged",
        ] {
            assert!(!text.contains(needle), "{path} holds `{needle}`");
        }
        for (at, _) in text.match_indices("rename_all") {
            let cased = &text[at..];
            assert!(
                cased.starts_with("rename_all=\"snake_case\""),
                "{path} renames its keys to another case"
            );
        }
    }
}

fn json_written_by_hand(text: &str) -> Vec<String> {
    let text = uncommented(text);
    let tokens = tokens(&text);
    let mut written = Vec::new();
    for at in 0..tokens.len().saturating_sub(2) {
        if tokens[at] == "Serialize" && tokens[at + 1] == "for" {
            written.push(tokens[at + 2].to_owned());
        }
    }
    written
}

#[test]
fn a_result_s_json_is_written_by_hand_for_these_alone() {
    let mut by_hand = violations(&app(), json_written_by_hand);
    by_hand.sort();
    assert_eq!(
        by_hand,
        [
            format!(
                "{}: Compared",
                app()
                    .join("read")
                    .join("show")
                    .join("document.rs")
                    .display()
            ),
            format!("{}: Made", app().join("write").join("made.rs").display()),
        ]
    );
}

#[test]
fn a_result_that_writes_its_own_json_is_found() {
    for (text, found) in [
        ("impl Serialize for Checked {", &["Checked"][..]),
        ("impl\n    Serialize\n    for Checked {", &["Checked"]),
        ("impl serde::Serialize for Made {}", &["Made"]),
        ("#[derive(Serialize)]\npub struct Checked {", &[]),
        ("// impl Serialize for Checked {", &[]),
        ("impl<S: Serialize> Render for S {", &[]),
    ] {
        assert_eq!(json_written_by_hand(text), found, "{text}");
    }
}

fn cargo(args: &[&str]) -> String {
    let ran = std::process::Command::new(env!("CARGO"))
        .current_dir(root())
        .args(args)
        .output()
        .expect("cargo runs");
    let stderr = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{stderr}");
    String::from_utf8(ran.stdout).expect("cargo prints text")
}

fn packages() -> Vec<serde_json::Value> {
    let metadata = cargo(&[
        "metadata",
        "--offline",
        "--locked",
        "--no-deps",
        "--format-version",
        "1",
    ]);
    let mut metadata: serde_json::Value =
        serde_json::from_str(&metadata).expect("cargo's metadata in JSON");
    let serde_json::Value::Array(packages) = metadata["packages"].take() else {
        panic!("cargo's metadata lists no packages");
    };
    packages
}

fn package_name(package: &serde_json::Value) -> &str {
    package["name"].as_str().expect("a package name")
}

fn dependencies(package: &serde_json::Value) -> &[serde_json::Value] {
    package["dependencies"]
        .as_array()
        .expect("a package's dependencies")
}

// chrono's `now` enables `Utc::now` without the rest of `clock`.
const CLOCK: [&str; 2] = ["clock", "now"];

fn built_alone() -> Vec<String> {
    let config: toml::Table = fs::read_to_string(root().join(".cargo").join("config.toml"))
        .expect("a readable config")
        .parse()
        .expect("a config in TOML");
    let alias = config["alias"]["alone"]
        .as_str()
        .expect("the `alone` alias");
    let words: Vec<&str> = alias.split_whitespace().collect();
    let mut alone: Vec<String> = words
        .windows(2)
        .filter(|pair| pair[0] == "-p")
        .map(|pair| pair[1].to_owned())
        .collect();
    alone.sort_unstable();
    alone
}

#[test]
fn the_crates_built_alone_resolve_chrono_without_its_clock() {
    let alone = built_alone();
    let mut args = vec![
        "tree",
        "--offline",
        "--locked",
        "--target",
        "all",
        "--invert",
        "chrono",
        "--depth",
        "0",
        "--format",
        "{f}",
    ];
    for name in &alone {
        args.extend(["--package", name]);
    }
    let features = cargo(&args);
    assert!(
        !features
            .split([',', '\n'])
            .any(|feature| CLOCK.contains(&feature)),
        "chrono resolves with [{}]",
        features.trim()
    );
}

#[test]
fn the_crates_built_alone_are_those_without_std() {
    let packages: Vec<String> = (without_std().iter())
        .map(|name| format!("worklog-{name}"))
        .collect();
    assert_eq!(built_alone(), packages);
}

fn tokens(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let length = if first.is_whitespace() {
            rest.find(|c: char| !c.is_whitespace())
                .unwrap_or(rest.len())
        } else if word(first) {
            rest.find(|c: char| !word(c)).unwrap_or(rest.len())
        } else if rest.starts_with("::") {
            2
        } else {
            first.len_utf8()
        };
        if !first.is_whitespace() {
            found.push(&rest[..length]);
        }
        rest = &rest[length..];
    }
    found
}

fn uncommented(text: &str) -> String {
    text.lines()
        .map(|line| line.split("//").next().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

fn store_port_named(text: &str) -> Vec<String> {
    let tokens = tokens(text);
    let mut named = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        let variant = at >= 2 && tokens[at - 1] == "::" && tokens[at - 2] == "Failure";
        if *token == "MemoryStore" || ((matches!(*token, "Store" | "StoreRead")) && !variant) {
            named.push((*token).to_owned());
        }
    }
    named
}

const MAIN: &str = "fn main() { std::process::exit(worklog::cli::main()); }";

fn logic_in_main(text: &str) -> Vec<String> {
    if tokens(&uncommented(text)) == tokens(MAIN) {
        Vec::new()
    } else {
        vec![format!("is not `{MAIN}`")]
    }
}

fn violations(root: &Path, rule: impl Fn(&str) -> Vec<String>) -> Vec<String> {
    violations_in(root, "rs", rule)
}

fn violations_in(root: &Path, extension: &str, rule: impl Fn(&str) -> Vec<String>) -> Vec<String> {
    let mut found = Vec::new();
    files(root, extension, &mut found);
    assert!(!found.is_empty());
    let mut broken = Vec::new();
    for (path, text) in found {
        for what in rule(&text) {
            broken.push(format!("{path}: {what}"));
        }
    }
    broken
}

#[test]
fn the_binary_s_main_only_calls_the_command_line() {
    assert_eq!(violations(&src().join("main.rs"), logic_in_main), [""; 0]);
}

#[test]
fn a_main_that_decides_anything_is_found() {
    let calling = "fn main() {\n    std::process::exit(worklog::cli::main());\n}\n";
    assert_eq!(logic_in_main(calling), [""; 0]);
    let spread = "// The exit code is the command line's.\nfn main()\n{\n    std::process::exit(\n                          worklog::cli::main()\n    );\n}\n";
    assert_eq!(logic_in_main(spread), [""; 0]);

    let deciding = "fn main() {\n    let code = worklog::cli::main();\n    if code != 0 {\n        panic!();\n    }\n}\n";
    assert_eq!(logic_in_main(deciding), [format!("is not `{MAIN}`")]);
}

#[test]
fn the_command_line_names_no_store_in_its_tests_either() {
    assert_eq!(violations(&src().join("cli"), store_port_named), [""; 0]);
}

#[test]
fn a_command_line_file_that_names_the_store_is_found() {
    for clean in [
        "use worklog_app::{Deps, Failure, Stored};\n",
        "Failure::Refused(_) | Failure::Store(_) => 1,",
        "Failure::Store(StoreError::io(\"desk\", \"gone\"))",
        "store: Stored::new(&FailingStore),",
    ] {
        assert_eq!(store_port_named(clean), [""; 0], "{clean}");
    }
    for (broken, found) in [
        ("use worklog_domain::ports::Store;", "Store"),
        ("use worklog_domain::ports::{Host, Store as _};", "Store"),
        ("fn read(store: &dyn Store) {}", "Store"),
        ("use worklog_domain::ports::StoreRead;", "StoreRead"),
        ("let store = MemoryStore::default();", "MemoryStore"),
    ] {
        assert_eq!(store_port_named(broken), [found], "{broken}");
    }
}

const TEST_MODULE: &str = "#[cfg(test)]\nmod tests";

fn outside_tests(text: &str) -> &str {
    text.split(TEST_MODULE).next().unwrap_or_default()
}

const TERMINAL: [&str; 4] = ["stdin", "Stdin", "is_terminal", "IsTerminal"];

fn process_read(text: &str) -> Vec<String> {
    let text = outside_tests(text);
    let mut read = modules_named(text, "std", &["env"]);
    let code = uncommented(text);
    let mut terminal: Vec<&str> = tokens(&code)
        .into_iter()
        .filter(|token| TERMINAL.contains(token))
        .collect();
    terminal.sort_unstable();
    terminal.dedup();
    read.extend(terminal.iter().map(|name| format!("names `{name}`")));
    read
}

#[test]
fn the_command_line_reads_its_process_where_it_starts_and_where_a_shell_asks() {
    let cli = src().join("cli");
    let mut found = Vec::new();
    sources(&cli, &mut found);
    let mut readers = Vec::new();
    for (path, text) in found {
        let file = Path::new(&path).strip_prefix(&cli).expect("a file of it");
        for read in process_read(&text) {
            readers.push(format!("{}: {read}", file.display()));
        }
    }
    readers.sort();
    assert_eq!(
        readers,
        [
            "complete.rs: names `std::env` as `std::env::var_os`",
            "mod.rs: names `IsTerminal`",
            "mod.rs: names `is_terminal`",
            "mod.rs: names `std::env` as `std::env::args_os`",
            "mod.rs: names `std::env` as `std::env::current_dir`",
            "mod.rs: names `std::env` as `std::env::current_exe`",
            "mod.rs: names `std::env` as `std::env::var_os`",
            "mod.rs: names `stdin`",
        ]
    );
}

#[test]
fn a_command_line_file_that_reads_the_process_is_found() {
    for clean in [
        "let cwd = environment.cwd.as_deref();\nlet path = (environment.variable)(\"PATH\");",
        "// std::env::var_os is read where the process starts.\nlet env = 1;",
        "let name = env!(\"CARGO_PKG_NAME\");",
        "pub fn run() {}\n\n#[cfg(test)]\nmod tests {\n    fn joined() {\n        std::env::join_paths(dirs).unwrap();\n    }\n}\n",
    ] {
        assert_eq!(process_read(clean), [""; 0], "{clean}");
    }
    for (broken, found) in [
        (
            "let home = std::env::var_os(\"HOME\");",
            "names `std::env` as `std::env::var_os`",
        ),
        (
            "use std::env;\nlet cwd = env::current_dir();",
            "names `std::env` as `std::env`",
        ),
        (
            "use std::{env::args_os, io};",
            "names `std::env` as `std::env::args_os`",
        ),
        (
            "let words: Vec<_> = std :: env :: args().collect();",
            "names `std::env` as `std::env::args`",
        ),
        (
            "let mut line = String::new();\nstd::io::stdin().read_line(&mut line);",
            "names `stdin`",
        ),
        ("use std::io::IsTerminal as _;", "names `IsTerminal`"),
        (
            "let asked = std::io::stderr().is_terminal();",
            "names `is_terminal`",
        ),
    ] {
        let named = process_read(broken);
        assert_eq!(named.first().map(String::as_str), Some(found), "{broken}");
    }
}

const ADAPTERS: [&str; 2] = ["fs", "net"];

fn wiring_opened(text: &str) -> Vec<String> {
    let code = uncommented(outside_tests(text));
    let tokens = tokens(&code);
    let holds = |run: &[&str]| tokens.windows(run.len()).any(|window| window == run);
    let mut found = Vec::new();
    for module in ADAPTERS {
        if !holds(&["mod", module, ";"]) {
            found.push(format!("does not declare `mod {module};`"));
        }
        if holds(&["pub", "mod", module]) {
            found.push(format!("declares `pub mod {module}`"));
        }
    }
    if holds(&["pub", "use"]) {
        found.push("has a `pub use`".to_owned());
    }
    match adapters_fields(&tokens) {
        Some(fields) if fields.iter().any(|field| field_is_pub(field)) => {
            found.push("`Adapters` has a `pub` field".to_owned());
        }
        Some(_) => {}
        None => found.push("has no `Adapters` with fields".to_owned()),
    }
    found
}

// A comma inside an attribute or a type's brackets does not end a field.
fn adapters_fields<'a>(tokens: &[&'a str]) -> Option<Vec<Vec<&'a str>>> {
    let start = tokens
        .windows(3)
        .position(|window| window == ["struct", "Adapters", "{"])?
        + 3;
    let mut fields = vec![Vec::new()];
    let mut depth = 0usize;
    let mut previous = "";
    for token in &tokens[start..] {
        match *token {
            "}" if depth == 0 => return Some(fields),
            "," if depth == 0 => {
                fields.push(Vec::new());
                continue;
            }
            "(" | "[" | "<" | "{" => depth += 1,
            ")" | "]" | "}" => depth = depth.saturating_sub(1),
            ">" if previous != "-" => depth = depth.saturating_sub(1),
            _ => {}
        }
        fields.last_mut()?.push(*token);
        previous = token;
    }
    None
}

fn field_is_pub(field: &[&str]) -> bool {
    let mut rest = field;
    while let ["#", "[", ..] = rest {
        let mut depth = 0;
        let Some(close) = rest.iter().position(|token| {
            depth += i32::from(*token == "[") - i32::from(*token == "]");
            depth == 0 && *token == "]"
        }) else {
            return false;
        };
        rest = &rest[close + 1..];
    }
    // A restricted `pub(…)` keeps the field inside the wiring crate.
    rest.first() == Some(&"pub") && rest.get(1) != Some(&"(")
}

#[test]
fn the_wiring_keeps_its_adapters_to_itself() {
    let wiring = layer("wiring").join("lib.rs");
    assert_eq!(violations(&wiring, wiring_opened), [""; 0]);
}

#[test]
fn a_wiring_that_lets_an_adapter_out_is_found() {
    let kept = "mod fs;\nmod net;\n\nuse fs::{FsHost, FsStore};\nuse net::GitHubReleases;\n\npub struct Adapters {\n    store: FsStore,\n    host: FsHost,\n}\n\n#[cfg(test)]\nmod tests {\n    pub use super::*;\n}\n";
    assert_eq!(wiring_opened(kept), [""; 0]);
    for (from, to, found) in [
        ("mod fs;", "pub mod fs;", "declares `pub mod fs`"),
        ("mod fs;", "pub  mod\nfs;", "declares `pub mod fs`"),
        ("mod fs;", "", "does not declare `mod fs;`"),
        ("mod net;", "pub mod net;", "declares `pub mod net`"),
        ("mod net;", "", "does not declare `mod net;`"),
        (
            "use net::GitHubReleases;",
            "pub use net::GitHubReleases;",
            "has a `pub use`",
        ),
        ("use fs::{", "pub use fs::{", "has a `pub use`"),
        (
            "    host: FsHost,",
            "    pub host: FsHost,",
            "`Adapters` has a `pub` field",
        ),
        (
            "    host: FsHost,",
            "    /// The host.\n    pub host: FsHost,",
            "`Adapters` has a `pub` field",
        ),
        (
            "    store: FsStore,",
            "    #[allow(dead_code, reason = \"kept\")]\n    pub store: FsStore,",
            "`Adapters` has a `pub` field",
        ),
        (
            "pub struct Adapters {",
            "pub struct Ports {",
            "has no `Adapters` with fields",
        ),
    ] {
        assert!(kept.contains(from), "{from}");
        let broken = kept.replacen(from, to, 1);
        assert_eq!(wiring_opened(&broken), [found], "{broken}");
    }
    for (from, to) in [
        ("    host: FsHost,", "    published: FsHost,"),
        ("    store: FsStore,", "    pub(crate) store: FsStore,"),
        ("mod fs;", "pub(crate) mod fs;"),
        ("use fs::{", "pub(crate) use fs::{"),
    ] {
        let kept = kept.replacen(from, to, 1);
        assert_eq!(wiring_opened(&kept), [""; 0], "{kept}");
    }
}

fn network_reached(text: &str) -> Vec<String> {
    let text = uncommented(text);
    let mut found = Vec::new();
    for path in paths(&text) {
        let named = path.join("::");
        // Inside the wiring, `crate` and `super` both reach its modules.
        if (path.windows(2)).any(|pair| pair == ["crate", "net"] || pair == ["super", "net"]) {
            found.push(format!("names `wiring::net` as `{named}`"));
        }
        if path.contains(&"ureq") {
            found.push(format!("names `ureq` as `{named}`"));
        }
    }
    found
}

#[test]
fn the_network_is_reached_by_one_module_the_wiring_alone_names() {
    let reader = layer("wiring").join("net.rs");
    let mut found = Vec::new();
    sources(&layer("wiring"), &mut found);
    let mut broken = Vec::new();
    let mut readers = 0;
    for (path, text) in found {
        if Path::new(&path) == reader {
            readers += usize::from(tokens(&uncommented(&text)).contains(&"ureq"));
            continue;
        }
        for what in network_reached(&text) {
            broken.push(format!("{path}: {what}"));
        }
    }
    assert_eq!(readers, 1);
    assert_eq!(broken, [""; 0]);
}

#[test]
fn a_file_that_reaches_the_network_past_the_wiring_is_found() {
    for clean in [
        "mod fs;\nmod net;\n\nuse fs::{DirReleases, FsBinary};\nuse net::GitHubReleases;",
        "None => Box::new(GitHubReleases::new()),",
        "use std::net::{SocketAddr, TcpListener};\nlet bound = std::net::TcpStream::connect(to);",
        "// ureq reads them, in crate::net.\nlet request = 1; let net = wiring.net;",
        "let releases = wiring::releases(environment.variable);",
    ] {
        assert_eq!(network_reached(clean), [""; 0], "{clean}");
    }
    for (broken, found) in [
        ("use ureq::Agent;", "names `ureq` as `ureq::Agent`"),
        (
            "let agent = ureq::Agent::new_with_defaults();",
            "names `ureq` as `ureq::Agent::new_with_defaults`",
        ),
        ("use {serde::Serialize, ureq};", "names `ureq` as `ureq`"),
        ("extern crate ureq;", "names `ureq` as `ureq`"),
        (
            "let body = ::ureq::get(url).call()?;",
            "names `ureq` as `ureq::get`",
        ),
        (
            "use crate::net::GitHubReleases;",
            "names `wiring::net` as `crate::net::GitHubReleases`",
        ),
        (
            "use crate::{fs, net};",
            "names `wiring::net` as `crate::net`",
        ),
        (
            "let releases = super::net::GitHubReleases::new();",
            "names `wiring::net` as `super::net::GitHubReleases::new`",
        ),
        (
            "use super :: super :: net :: GitHubReleases;",
            "names `wiring::net` as `super::super::net::GitHubReleases`",
        ),
        (
            "let releases = crate::net::GitHubReleases::new();",
            "names `wiring::net` as `crate::net::GitHubReleases::new`",
        ),
    ] {
        assert_eq!(network_reached(broken), [found], "{broken}");
    }
}

fn network_reader_made(text: &str) -> Vec<String> {
    let text = uncommented(text);
    let tokens = tokens(&text);
    let mut found = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        let called = tokens.get(at + 1) == Some(&"(");
        let defined_or_a_method = at >= 1 && matches!(tokens[at - 1], "fn" | ".");
        if *token == "releases" && called && !defined_or_a_method {
            found.push("calls `releases`".to_owned());
        }
        if *token == "GitHubReleases" {
            found.push("names `GitHubReleases`".to_owned());
        }
    }
    found
}

#[test]
fn the_network_reader_is_made_where_the_process_starts_and_by_no_unit_test() {
    let mut makers = Vec::new();
    for (path, text) in program_sources() {
        let file = from_root(&path);
        let (shipped, tests) = text.split_once(TEST_MODULE).unwrap_or((&text, ""));
        for (part, where_) in [(shipped, ""), (tests, " in its tests")] {
            for what in network_reader_made(part) {
                makers.push(format!("{file}{where_}: {what}"));
            }
        }
    }
    makers.sort();
    makers.dedup();
    assert_eq!(
        makers,
        [
            "crates/wiring/src/lib.rs: names `GitHubReleases`",
            "crates/wiring/src/net.rs: names `GitHubReleases`",
            "src/cli/mod.rs: calls `releases`",
        ]
    );
}

#[test]
fn a_file_that_makes_the_network_reader_is_found() {
    for clean in [
        "pub fn releases(variable: &dyn Fn(&str) -> Option<OsString>) -> Box<dyn Releases> {",
        "let releases = (environment.releases)();\nlet current = environment.version;",
        "version: release::current(),\nreleases: &UNPUBLISHED,",
        "// wiring::releases(&variable) makes a GitHubReleases.\nlet dir = host.releases();",
        "let held = release_directory(&given).expect(\"a directory\");",
    ] {
        assert_eq!(network_reader_made(clean), [""; 0], "{clean}");
    }
    for (broken, found) in [
        (
            "releases: &|| wiring::releases(&variable),",
            "calls `releases`",
        ),
        ("let held = releases(&given);", "calls `releases`"),
        (
            "let source = worklog_wiring :: releases (&|_| None);",
            "calls `releases`",
        ),
        (
            "let reader = GitHubReleases::new();",
            "names `GitHubReleases`",
        ),
        (
            "None => Box::new(net::GitHubReleases::new()),",
            "names `GitHubReleases`",
        ),
    ] {
        assert_eq!(network_reader_made(broken), [found], "{broken}");
    }
}

// A binary run without `RELEASES` set reads its releases from the network, and one run
// without `OVERRIDE` set keeps its cache under the home directory.
fn made_past_the_program(text: &str) -> Vec<String> {
    let text = uncommented(text);
    let tokens = tokens(&text);
    let starts: Vec<usize> = (0..tokens.len())
        .filter(|at| tokens[*at] == "fn" && tokens.get(at + 1).is_some_and(|name| word(name)))
        .collect();
    let mut found = Vec::new();
    for (nth, start) in starts.iter().enumerate() {
        let body = &tokens[*start..starts.get(nth + 1).copied().unwrap_or(tokens.len())];
        let name = body[1];
        let makes = body
            .windows(4)
            .any(|made| made == ["Command", "::", "new", "("])
            || body.windows(2).any(|made| made == ["cargo_bin", "("]);
        if name == "program" {
            for given in ["RELEASES", "OVERRIDE"] {
                if !body.contains(&given) {
                    found.push(format!("`program` makes a command without `{given}`"));
                }
            }
        } else if makes {
            found.push(format!("`{name}` makes a command outside `program`"));
        }
        if body
            .windows(3)
            .any(|call| call == ["env_remove", "(", "RELEASES"])
            || body.windows(2).any(|call| call == ["env_clear", "("])
        {
            found.push(format!("`{name}` takes `RELEASES` away"));
        }
    }
    found
}

#[test]
fn every_scenario_makes_its_command_where_the_releases_are_given() {
    let tests = root().join("tests");
    let mut scenarios = Vec::new();
    files(&tests, "rs", &mut scenarios);
    let layers = tests.join("layers.rs").display().to_string();
    let mut broken = Vec::new();
    for (path, text) in scenarios.iter().filter(|(path, _)| *path != layers) {
        broken.extend(
            made_past_the_program(text)
                .iter()
                .map(|what| format!("{path}: {what}")),
        );
    }
    assert_eq!(broken, [""; 0]);
    let text = fs::read_to_string(tests.join("cli").join("main.rs")).expect("the scenarios");
    assert!(text.contains("\n    fn program(&self, binary: &Path) -> Command {\n"));
    assert!(text.contains("\nconst RELEASES: &str = \"WORKLOG_RELEASES\";\n"));
    assert!(text.contains("\nconst OVERRIDE: &str = \"WORKLOG_HOME\";\n"));
}

#[test]
fn a_command_made_outside_program_or_without_its_releases_is_found() {
    for clean in [
        "fn program(&self, binary: &Path) -> Command {\n    let mut program = Command::new(binary);\n    program.env(RELEASES, dir).env(OVERRIDE, dir);\n    program\n}\n\nfn run_as(mut program: Command) -> Ran {\n    program.output()\n}\n",
        "fn run(&self, args: &[&str]) -> Ran {\n    run_as(self.program(&binary()), args)\n}\n",
        "fn under_home(&self) -> Ran {\n    let mut program = self.program(&binary());\n    program.env_remove(OVERRIDE);\n    run_as(program)\n}\n",
        "fn waited() {\n    // Command::new(binary) is program's.\n    let output = ran.output;\n}\n",
    ] {
        assert_eq!(made_past_the_program(clean), [""; 0], "{clean}");
    }
    for (broken, found) in [
        (
            "fn bare() -> Output {\n    Command::new(\"worklog\").output().unwrap()\n}\n",
            "`bare` makes a command outside `program`",
        ),
        (
            "fn built() -> Command {\n    Command::cargo_bin(\"worklog\").unwrap()\n}\n",
            "`built` makes a command outside `program`",
        ),
        (
            "impl Host {\n    fn spawned(&self) -> Child {\n        std::process::Command::new(binary).spawn().unwrap()\n    }\n}\n",
            "`spawned` makes a command outside `program`",
        ),
        (
            "fn program(binary: &Path) -> Command {\n    let mut program = Command::new(binary);\n    program.env(RELEASES, dir);\n    program\n}\n",
            "`program` makes a command without `OVERRIDE`",
        ),
        (
            "fn offline(program: &mut Command) {\n    program.env_remove(RELEASES);\n}\n",
            "`offline` takes `RELEASES` away",
        ),
        (
            "fn cleared(program: &mut Command) {\n    program.env_clear();\n}\n",
            "`cleared` takes `RELEASES` away",
        ),
    ] {
        assert_eq!(made_past_the_program(broken), [found], "{broken}");
    }
}

fn app() -> PathBuf {
    layer("app")
}

fn write_modules() -> Vec<String> {
    let mut modules = vec!["write".to_owned()];
    for entry in fs::read_dir(app().join("write")).expect("write modules") {
        let path = entry.expect("a write module").path();
        let name = module_of(&path.display().to_string());
        if name != "mod" {
            modules.push(name);
        }
    }
    modules.sort();
    modules.dedup();
    modules
}

const TEST_SUPPORT: &str = "testing";

fn module_of(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .expect("a module name")
        .to_owned()
}

#[test]
fn a_reference_is_made_by_the_lookup_and_the_topic_index_alone() {
    let mut found = Vec::new();
    sources(&app(), &mut found);
    let mut makers = Vec::new();
    for (path, text) in found {
        let module = module_of(&path);
        if module == TEST_SUPPORT {
            continue;
        }
        for _ in squeezed(outside_tests(&text)).matches("Reference::to(") {
            makers.push(module.clone());
        }
    }
    makers.sort();
    makers.dedup();
    assert_eq!(makers, ["index", "lookup"]);
}

const APPENDS: &str = "appends to the log";
const READS: &str = "reads the log";
const HANDS_ON: &str = "hands the log on";

// The log is the field `usage` of whatever holds the ports.
fn log_reached(text: &str) -> Vec<String> {
    let text = uncommented(outside_tests(text));
    let tokens = tokens(&text);
    let mut found = Vec::new();
    for at in 1..tokens.len() {
        if tokens[at] == "usage" && tokens[at - 1] == "." {
            let called = tokens.get(at + 1) == Some(&".") && tokens.get(at + 3) == Some(&"(");
            found.push(match tokens.get(at + 2) {
                Some(&"record") if called => APPENDS,
                Some(&"read" | &"size") if called => READS,
                _ => HANDS_ON,
            });
        }
        let by_path = tokens[at] == "record" && tokens[at - 1] == "::";
        let of_the_port =
            tokens[..at - 1].ends_with(&["Usage"]) || tokens[..at - 1].ends_with(&["Usage", ">"]);
        if by_path && of_the_port {
            found.push(APPENDS);
        }
    }
    found.into_iter().map(str::to_owned).collect()
}

// A module named `tests`, a file or a directory, is compiled for tests alone.
fn test_only(path: &str) -> bool {
    Path::new(&from_root(path))
        .components()
        .any(|part| part.as_os_str() == "tests")
        || module_of(path) == "tests"
}

#[test]
fn a_file_compiled_for_tests_alone_is_told_from_a_shipped_one() {
    for (file, alone) in [
        ("crates/web/src/tests/stats.rs", true),
        ("crates/app/src/tests.rs", true),
        ("crates/web/src/pages/stats.rs", false),
        ("crates/app/src/testing.rs", false),
    ] {
        let path = root().join(file).display().to_string();
        assert_eq!(test_only(&path), alone, "{file}");
    }
}

#[test]
fn one_use_case_appends_to_the_usage_log() {
    let mut reached = Vec::new();
    for (path, text) in program_sources() {
        if module_of(&path) == TEST_SUPPORT || test_only(&path) {
            continue;
        }
        let file = from_root(&path);
        for what in log_reached(&text) {
            reached.push(format!("{file}: {what}"));
        }
    }
    reached.sort();
    assert_eq!(
        reached,
        [
            format!("crates/app/src/lib.rs: {HANDS_ON}"),
            format!("crates/app/src/read/activity.rs: {READS}"),
            format!("crates/app/src/read/dream.rs: {READS}"),
            format!("crates/app/src/read/usage.rs: {READS}"),
            format!("crates/app/src/read/usage.rs: {READS}"),
            format!("crates/app/src/write/record.rs: {APPENDS}"),
            format!("crates/wiring/src/lib.rs: {HANDS_ON}"),
        ]
    );
}

#[test]
fn a_file_that_reaches_the_usage_log_is_found() {
    for clean in [
        "let counted = usage::usage(deps, machine.as_deref(), since.as_deref())?;",
        "use worklog_app::{setup, show, usage};\nlet usage = page(&world, target); usage.status",
        "recorder.record(&deps, outcome);\nlet record = read_or_skip(head)?;",
        "// deps.usage.record(&run) is the recorder's.\nlet usage = 1;",
        "pub fn usage() {}\n\n#[cfg(test)]\nmod tests {\n    fn logged() {\n        world.usage.record(&run).unwrap();\n    }\n}\n",
    ] {
        assert_eq!(log_reached(clean), [""; 0], "{clean}");
    }
    for (broken, found) in [
        ("deps.usage.record(&invocation)?;", APPENDS),
        (
            "Ok(deps\n    .usage\n    .record(&Invocation {\n        exit: 0,\n    })?)",
            APPENDS,
        ),
        ("let _ = adapters.deps() . usage . record (run);", APPENDS),
        ("Usage::record(log, &invocation)?;", APPENDS),
        ("<dyn Usage>::record(log, &invocation)?;", APPENDS),
        ("for run in deps.usage.read(&kept)? {", READS),
        ("let size = deps.usage.size()?;", READS),
        ("let log = deps.usage;", HANDS_ON),
        ("let record = deps.usage.record;", HANDS_ON),
        ("logged(self.usage, &run)", HANDS_ON),
        ("usage: &self.usage,", HANDS_ON),
    ] {
        assert_eq!(log_reached(broken), [found], "{broken}");
    }
}

fn write_dependencies_named(text: &str) -> Vec<String> {
    tokens(&uncommented(text))
        .into_iter()
        .filter(|token| *token == "Deps")
        .map(|token| format!("names `{token}`"))
        .collect()
}

fn write_reached(text: &str) -> Vec<String> {
    let writes = write_modules();
    let names: Vec<&str> = writes.iter().map(String::as_str).collect();
    modules_named(text, "crate", &names)
}

#[test]
fn a_read_takes_no_write_dependencies_and_decides_no_ending() {
    let mut found = Vec::new();
    sources(&app().join("read"), &mut found);
    assert!(!found.is_empty());
    for (path, text) in found {
        let shipped = outside_tests(&text);
        assert_eq!(write_dependencies_named(shipped), [""; 0], "{path}");
        assert_eq!(ending_read(shipped), [""; 0], "{path}");
        assert_eq!(write_reached(shipped), [""; 0], "{path}");
        assert!(
            !squeezed(shipped).contains("Record::read"),
            "{path} holds `Record::read`"
        );
    }
}

#[test]
fn a_read_that_names_a_write_use_case_is_found() {
    for clean in [
        "use crate::{Failure, ReadDeps, list};",
        "use crate::drafts::{DraftRow, drafts};",
        "// crate::save::save stores it.\nlet save = 1;",
        "let record = shown.record; let claim = row.claim;",
    ] {
        assert_eq!(write_reached(clean), [""; 0], "{clean}");
    }
    for (broken, found) in [
        (
            "use crate::{Failure, amend};",
            "names `crate::amend` as `crate::amend`",
        ),
        (
            "use crate::draft::checkout;",
            "names `crate::draft` as `crate::draft::checkout`",
        ),
        (
            "use super::{save::save};",
            "names `crate::save` as `super::save::save`",
        ),
        (
            "use crate::*;\nlet opened = fork::resolve(deps, target)?;",
            "names `crate::fork` as `fork::resolve`",
        ),
        (
            "let stored = crate::save::save(deps, target)?;",
            "names `crate::save` as `crate::save::save`",
        ),
    ] {
        assert_eq!(write_reached(broken), [found], "{broken}");
    }
}

#[test]
fn a_read_that_names_write_dependencies_is_found() {
    for clean in [
        "use crate::{ReadDeps, Failure};",
        "fn read(deps: &ReadDeps) {}",
        "// A write takes Deps.\nlet deps = read;",
        "fn read() {}\n\n#[cfg(test)]\nmod tests {\n    fn wrote(deps: &Deps) {}\n}\n",
    ] {
        assert_eq!(
            write_dependencies_named(outside_tests(clean)),
            [""; 0],
            "{clean}"
        );
    }
    for broken in [
        "fn read(deps: &Deps) { deps.drafts.write(draft)?; }",
        "use crate::{Deps as Writing, Failure};",
        "fn read(deps: &crate::Deps) { deps.host.bind(machine)?; }",
        "type Writing<'a> = crate::Deps<'a>;",
        "//! A read of the store.\n\nfn read(deps: &Deps) {}",
    ] {
        assert_eq!(
            write_dependencies_named(outside_tests(broken)),
            ["names `Deps`"],
            "{broken}"
        );
    }
}

fn word(token: &str) -> bool {
    token
        .chars()
        .next()
        .is_some_and(|c| c.is_alphanumeric() || c == '_')
}

fn use_tree<'a>(
    tokens: &[&'a str],
    mut at: usize,
    prefix: &[&'a str],
    found: &mut Vec<Vec<&'a str>>,
) -> usize {
    let mut path = prefix.to_vec();
    while at < tokens.len() {
        match tokens[at] {
            "{" => {
                at += 1;
                while at < tokens.len() && !matches!(tokens[at], "}" | ";") {
                    at = use_tree(tokens, at, &path, found);
                    if tokens.get(at) == Some(&",") {
                        at += 1;
                    }
                }
                return at + 1;
            }
            "," | "}" | ";" => break,
            "as" => at += 2,
            segment => {
                if word(segment) {
                    path.push(segment);
                }
                at += 1;
            }
        }
    }
    found.push(path);
    at
}

// An import grouped in braces names a module apart from the path before the braces.
fn paths(text: &str) -> Vec<Vec<&str>> {
    let tokens = tokens(text);
    let mut found = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        if tokens[at] == "use" {
            at = use_tree(&tokens, at + 1, &[], &mut found);
        } else if word(tokens[at]) {
            let mut path = vec![tokens[at]];
            at += 1;
            while tokens.get(at) == Some(&"::") && tokens.get(at + 1).is_some_and(|t| word(t)) {
                path.push(tokens[at + 1]);
                at += 2;
            }
            found.push(path);
        } else {
            at += 1;
        }
    }
    found
}

fn modules_named(text: &str, parent: &str, modules: &[&str]) -> Vec<String> {
    let text = uncommented(text);
    let mut named = Vec::new();
    for path in paths(&text) {
        for module in modules {
            // From a file under `src`, `super` reaches the crate's modules as `crate` does.
            let under = path.windows(2).any(|pair| {
                pair == [parent, *module] || (parent == "crate" && pair == ["super", *module])
            });
            if under || (path.len() > 1 && path[0] == *module) {
                named.push(format!(
                    "names `{parent}::{module}` as `{}`",
                    path.join("::")
                ));
            }
        }
    }
    named
}

fn crate_named_another_way(text: &str, crates: &[String]) -> Vec<String> {
    let code = uncommented(text);
    let tokens = tokens(&code);
    let mut found = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        if !crates.iter().any(|name| name == token) {
            continue;
        }
        let how = match &tokens[at + 1..] {
            ["as", ..] => Some("renames"),
            ["::", "*", ..] => Some("imports all of"),
            ["::", "{", group @ ..] => root_in_group(group),
            _ => None,
        };
        if let Some(how) = how {
            found.push(format!("{how} `{token}`"));
        }
    }
    found
}

// Directly inside the braces after a crate's name, `self` is the crate and `*` is all of it.
fn root_in_group(group: &[&str]) -> Option<&'static str> {
    let mut depth = 1;
    let mut previous = "{";
    for (at, token) in group.iter().enumerate() {
        match *token {
            "{" => depth += 1,
            "}" if depth == 1 => return None,
            "}" => depth -= 1,
            "self" if depth == 1 && group.get(at + 1) == Some(&"as") => return Some("renames"),
            "*" if depth == 1 && matches!(previous, "{" | ",") => return Some("imports all of"),
            _ => {}
        }
        previous = token;
    }
    None
}

const APP_CRATE: &str = "worklog_app";
const DOMAIN_CRATE: &str = "worklog_domain";

// An alias, a glob of its root or a new name for a crate leaves a check matching its paths
// nothing to match.
#[test]
fn a_crate_of_the_workspace_goes_by_its_package_name_alone() {
    let packages = packages();
    let workspace: Vec<&str> = packages.iter().map(package_name).collect();
    for package in &packages {
        for dependency in dependencies(package) {
            let name = dependency["name"].as_str().expect("a dependency's name");
            assert!(
                !workspace.contains(&name) || dependency["rename"].is_null(),
                "{} renames {name}",
                package_name(package)
            );
        }
    }
    let idents: Vec<String> = workspace
        .iter()
        .map(|name| name.replace('-', "_"))
        .collect();
    for matched in [APP_CRATE, DOMAIN_CRATE] {
        assert!(
            idents.iter().any(|name| name == matched),
            "no crate is named {matched}"
        );
    }
    let another_way = |text: &str| crate_named_another_way(text, &idents);
    let mut found = violations(&src(), another_way);
    found.extend(violations(&crates(), another_way));
    assert_eq!(found, [""; 0]);
}

#[test]
fn a_crate_named_another_way_is_found() {
    let app = [APP_CRATE.to_owned()];
    for clean in [
        "use worklog_app::{self, show};",
        "use worklog_app::show::{self as shown};",
        "use worklog_app::{show::{self as shown}, Failure};",
        "// use worklog_app as app;",
        "let shown = worklog_app::show::show(deps, target)?;",
        "use worklog_render::{self, ended};",
        "use worklog_app::show::*;",
        "use worklog_app::{self, show::*, Failure};",
        "let product = worklog_app::counted(rows) * 2;",
    ] {
        assert_eq!(crate_named_another_way(clean, &app), [""; 0], "{clean}");
    }
    for (broken, found) in [
        ("use worklog_app as app;", "renames `worklog_app`"),
        ("pub use ::worklog_app as app;", "renames `worklog_app`"),
        ("extern crate worklog_app as app;", "renames `worklog_app`"),
        (
            "use worklog_app::{self as app, show};",
            "renames `worklog_app`",
        ),
        (
            "use worklog_app::{\n    Failure,\n    show::{self, Shown},\n    self as app,\n};",
            "renames `worklog_app`",
        ),
        (
            "use {std::fs, worklog_app as app};",
            "renames `worklog_app`",
        ),
        ("use worklog_app::*;", "imports all of `worklog_app`"),
        ("pub use ::worklog_app::*;", "imports all of `worklog_app`"),
        (
            "use worklog_app::{Failure, *};",
            "imports all of `worklog_app`",
        ),
        (
            "use worklog_app::{self, *};",
            "imports all of `worklog_app`",
        ),
    ] {
        assert_eq!(crate_named_another_way(broken, &app), [found], "{broken}");
    }
}

fn write_use_case_named(text: &str) -> Vec<String> {
    let writes = write_modules();
    let names: Vec<&str> = writes.iter().map(String::as_str).collect();
    modules_named(text, APP_CRATE, &names)
}

fn web() -> PathBuf {
    layer("web")
}

#[test]
fn the_web_view_names_no_write_use_case_in_its_tests_either() {
    assert_eq!(violations(&web(), write_use_case_named), [""; 0]);
}

#[test]
fn a_web_file_that_names_a_write_use_case_is_found() {
    for clean in [
        "use worklog_app::show::{self, Shown};\nuse worklog_app::{Deps, Failure, check, list, search};\n",
        "use worklog_app::testing::{\n    Counting, World, entry, fact, followup, fork, head,\n};\n",
        "let heads = fork(&world, &lantern, &topic_fields(\"lantern\", \"\"));",
        "followup(&world, &[&lantern], \"open\", \"\");",
        "use worklog_app::{FollowupRow, Reference, Row, TriggerShown, counted};",
        "// worklog_app::save::save stores it.\nlet save = 1;",
        "let draft = saved.draft; let claim = row.claim;",
        "use worklog_app::usage::{self, MachineUsage};\nlet record = shown.record;",
    ] {
        assert_eq!(write_use_case_named(clean), [""; 0], "{clean}");
    }
    for (broken, found) in [
        (
            "use worklog_app::save;",
            "names `worklog_app::save` as `worklog_app::save`",
        ),
        (
            "use worklog_app::{Deps, Failure, check, draft, list};",
            "names `worklog_app::draft` as `worklog_app::draft`",
        ),
        (
            "use worklog_app::{\n    Deps,\n    show::{self, Shown},\n    followup::{\n        new_followup,\n    },\n};",
            "names `worklog_app::followup` as `worklog_app::followup::new_followup`",
        ),
        (
            "use worklog_app::followup::set_trigger as set;",
            "names `worklog_app::followup` as `worklog_app::followup::set_trigger`",
        ),
        (
            "use worklog_app::{self, amend as change};",
            "names `worklog_app::amend` as `worklog_app::amend`",
        ),
        (
            "let stored = worklog_app::save::save(deps, target)?;",
            "names `worklog_app::save` as `worklog_app::save::save`",
        ),
        (
            "let claimed = worklog_app :: claim :: claim(deps, topic, None)?;",
            "names `worklog_app::claim` as `worklog_app::claim::claim`",
        ),
        (
            "use worklog_app::*;\nlet opened = fork::resolve(deps, target)?;",
            "names `worklog_app::fork` as `fork::resolve`",
        ),
        (
            "let moved = bulk::move_to(deps, &targets, from, to)?;",
            "names `worklog_app::bulk` as `bulk::move_to`",
        ),
        (
            "setup::start(deps, name, None)?;",
            "names `worklog_app::setup` as `setup::start`",
        ),
        (
            "use worklog_app::live;",
            "names `worklog_app::live` as `worklog_app::live`",
        ),
        (
            "use worklog_app::record::record;",
            "names `worklog_app::record` as `worklog_app::record::record`",
        ),
        (
            "let path = worklog_app::upgrade::replace(releases, binary, &checked)?;",
            "names `worklog_app::upgrade` as `worklog_app::upgrade::replace`",
        ),
    ] {
        assert_eq!(write_use_case_named(broken), [found], "{broken}");
    }
}

#[test]
fn the_web_view_names_no_store_in_its_tests_but_the_one_that_fails() {
    assert_eq!(violations(&web(), store_port_named), [""; 0]);
}

fn ending_read(text: &str) -> Vec<String> {
    squeezed(text)
        .matches(".ending")
        .map(|found| format!("holds `{found}`"))
        .collect()
}

#[test]
fn the_web_view_decides_no_ending_in_its_tests_either() {
    assert_eq!(violations(&web(), ending_read), [""; 0]);
}

#[test]
fn a_file_that_reads_an_ending_is_found() {
    for clean in [
        "change: change_or_ending(&version.change, version.ended.as_deref()),",
        "if line.terminator.is_empty() {",
        "let ending = row.ended.clone();",
        "ended: head.ended.clone(),",
    ] {
        assert_eq!(ending_read(clean), [""; 0], "{clean}");
    }
    for broken in [
        "if record.ending.is_none() {",
        "let ended = shown\n    .record\n    .ending\n    .is_some();",
        "heads.iter().filter(|(_, record)| record . ending.is_none())",
    ] {
        assert_eq!(ending_read(broken), ["holds `.ending`"], "{broken}");
    }
}

const ESCAPING_OFF_IN_A_TEMPLATE: [&str; 6] = [
    "|safe",
    "|escape(",
    "|e(",
    "{%filter",
    "{%-filter",
    "{%~filter",
];

fn escaping_turned_off(text: &str) -> Vec<String> {
    let text = squeezed(text);
    let mut found = Vec::new();
    for needle in ESCAPING_OFF_IN_A_TEMPLATE {
        for (at, _) in text.match_indices(needle) {
            // After a second bar the name is what an `or` is given, not a filter.
            if !(needle.starts_with('|') && text[..at].ends_with('|')) {
                found.push(format!("holds `{needle}`"));
            }
        }
    }
    found
}

#[test]
fn no_template_prints_a_value_unescaped() {
    let templates = crates().join("web").join("templates");
    assert_eq!(
        violations_in(&templates, "html", escaping_turned_off),
        [""; 0]
    );
}

#[test]
fn a_template_that_turns_escaping_off_is_found() {
    for clean in [
        "<dd>{{ field.value }}</dd>",
        "{{ row.summary|truncate(80) }} is safe",
        "{% if page.safe || page.kept %}",
    ] {
        assert_eq!(escaping_turned_off(clean), [""; 0], "{clean}");
    }
    for broken in [
        "<dd>{{ field.value|safe }}</dd>",
        "<dd>{{ field.value | safe }}</dd>",
        "<dd>{{ field.value\n   |\n   safe }}</dd>",
        "{{ body|truncate(80)|safe }}",
    ] {
        assert_eq!(escaping_turned_off(broken), ["holds `|safe`"], "{broken}");
    }
}

#[test]
fn a_template_that_escapes_its_own_way_is_found() {
    for clean in [
        "{% if page.kept || e(page) %}",
        "{% if page.kept || safe %}",
        "{{ row.name|escape }} and {{ row.name|e }}",
        "<p>the filter is kept</p>{% for filter in filters %}{% endfor %}",
    ] {
        assert_eq!(escaping_turned_off(clean), [""; 0], "{clean}");
    }
    for (broken, found) in [
        ("{{ body|escape(\"none\") }}", "holds `|escape(`"),
        ("{{ body | e ( \"none\" ) }}", "holds `|e(`"),
        (
            "{% filter safe %}{{ body }}{% endfilter %}",
            "holds `{%filter`",
        ),
        (
            "{%- filter lower %}{{ body }}{% endfilter %}",
            "holds `{%-filter`",
        ),
        (
            "{%~ filter lower %}{{ body }}{% endfilter %}",
            "holds `{%~filter`",
        ),
        ("{{ a || b|safe }}", "holds `|safe`"),
    ] {
        assert_eq!(escaping_turned_off(broken), [found], "{broken}");
    }
}

fn unescaped_in_code(text: &str) -> Vec<String> {
    let text = uncommented(text);
    let tokens = tokens(&text);
    let mut found = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        if *token == "HtmlSafe" && tokens.get(at + 1) == Some(&"for") {
            let named = tokens.get(at + 2).copied().unwrap_or_default();
            found.push(format!("implements `HtmlSafe` for `{named}`"));
        }
    }
    for path in paths(&text) {
        if path.windows(2).any(|pair| pair == ["filters", "Safe"]) {
            found.push(format!("names `{}`", path.join("::")));
        }
    }
    let squeezed = squeezed(&text);
    for attribute in squeezed.split("#[template(").skip(1) {
        let inside = attribute.split(")]").next().unwrap_or_default();
        if inside.contains("escape=") {
            found.push("sets `escape` on a template".to_owned());
        }
    }
    found
}

#[test]
fn one_type_alone_is_printed_unescaped() {
    let markup = web().join("markdown.rs");
    assert_eq!(
        violations(&web(), unescaped_in_code),
        [format!(
            "{}: implements `HtmlSafe` for `Markup`",
            markup.display()
        )]
    );
}

#[test]
fn code_that_opens_another_way_past_escaping_is_found() {
    for clean in [
        "#[derive(Template)]\n#[template(path = \"listing.html\")]\npub struct Listing {",
        "// impl askama::filters::HtmlSafe for Link {}\nlet escape = 1;",
        "fn shown<T: HtmlSafe>(value: &T) -> String {",
        "let safe = Safe::new(); let escape = true;",
    ] {
        assert_eq!(unescaped_in_code(clean), [""; 0], "{clean}");
    }
    for (broken, found) in [
        (
            "impl askama::filters::HtmlSafe for Link {}",
            "implements `HtmlSafe` for `Link`",
        ),
        (
            "use askama::filters::HtmlSafe as Trusted;\nimpl HtmlSafe\n    for Markup\n{}",
            "implements `HtmlSafe` for `Markup`",
        ),
        (
            "let shown = askama::filters::Safe(&row.summary);",
            "names `askama::filters::Safe`",
        ),
        (
            "use askama::filters::{HtmlSafe, Safe};",
            "names `askama::filters::Safe`",
        ),
        (
            "#[template(path = \"listing.html\", escape = \"none\")]",
            "sets `escape` on a template",
        ),
        (
            "#[template(\n    source = \"{{ body }}\",\n    ext = \"txt\",\n    escape=\"none\"\n)]",
            "sets `escape` on a template",
        ),
    ] {
        assert_eq!(unescaped_in_code(broken), [found], "{broken}");
    }
}

fn render_reach(text: &str) -> Vec<String> {
    let mut found = modules_named(text, DOMAIN_CRATE, &["ports"]);
    // A use case takes the ports, so a module that cannot name them runs none.
    for token in tokens(&uncommented(text)) {
        if matches!(token, "Deps" | "ReadDeps") {
            found.push(format!("names `{token}`"));
        }
    }
    found
}

#[test]
fn what_both_renderers_share_reaches_the_domain_and_what_the_use_cases_return() {
    assert_eq!(violations(&layer("render"), render_reach), [""; 0]);
}

#[test]
fn a_shared_renderer_that_reaches_the_ports_is_found() {
    for clean in [
        "use similar::{ChangeTag, TextDiff};\nuse worklog_domain::version::Stamp;",
        "pub mod diff;\nlet app = 1; let ports = web.cli;",
        "// The web's pages link them, over the Deps of a request.",
        "use worklog_app::show::{Diff, Side};\nuse worklog_app::{FollowupRow, counted};",
    ] {
        assert_eq!(render_reach(clean), [""; 0], "{clean}");
    }
    for (broken, found) in [
        ("use worklog_app::{Deps, show};", "names `Deps`"),
        ("use worklog_app::{ReadDeps, show};", "names `ReadDeps`"),
        (
            "let shown = show::show(&worklog_app::Deps { store }, target)?;",
            "names `Deps`",
        ),
        (
            "use worklog_domain::ports::Clock;",
            "names `worklog_domain::ports` as `worklog_domain::ports::Clock`",
        ),
        (
            "use worklog_domain::{id::VersionId, ports::{Clock, Host}};",
            "names `worklog_domain::ports` as `worklog_domain::ports::Clock`",
        ),
    ] {
        let named = render_reach(broken);
        assert_eq!(named.first().map(String::as_str), Some(found), "{broken}");
    }
}

fn host_reached(text: &str) -> Vec<String> {
    modules_named(text, "std", &["fs", "env", "process"])
}

#[test]
fn the_web_view_reaches_no_file_environment_or_process_in_its_tests_either() {
    assert_eq!(violations(&web(), host_reached), [""; 0]);
}

#[test]
fn a_web_file_that_reaches_the_host_is_found() {
    for clean in [
        "use std::net::{Ipv4Addr, Ipv6Addr};\nuse std::panic::{AssertUnwindSafe, catch_unwind};",
        "use std::io::{Read, Write};\nuse std::net::TcpStream;\nuse std::time::Duration;",
        "std::thread::scope(|writers| {",
        "let process = 1; let fs = page.env;",
    ] {
        assert_eq!(host_reached(clean), [""; 0], "{clean}");
    }
    for (broken, found) in [
        (
            "let text = std::fs::read_to_string(path)?;",
            "names `std::fs` as `std::fs::read_to_string`",
        ),
        ("use std::{env, io};", "names `std::env` as `std::env`"),
        (
            "use std::process::Command;",
            "names `std::process` as `std::process::Command`",
        ),
        ("use std::fs as files;", "names `std::fs` as `std::fs`"),
    ] {
        assert_eq!(host_reached(broken), [found], "{broken}");
    }
}

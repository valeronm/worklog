use super::*;

const CURRENT: &str = env!("CARGO_PKG_VERSION");

fn release_asset() -> String {
    worklog_domain::release::asset("worklog").expect("a release for this target")
}

impl Host {
    fn releases(&self) -> PathBuf {
        self.root.join("releases")
    }

    fn publish(&self, tag: &str, bytes: &[u8], checksum_of: &[u8]) {
        let (dir, asset) = (self.releases(), release_asset());
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("latest"), format!("{tag}\n")).unwrap();
        fs::write(dir.join(&asset), bytes).unwrap();
        let digest = worklog_domain::release::sha256_hex(checksum_of);
        fs::write(
            dir.join(format!("{asset}.sha256")),
            format!("{digest}  {asset}\n"),
        )
        .unwrap();
    }

    fn install_as(&self, name: &str) -> PathBuf {
        let prefix = self.home().join(".local/bin");
        fs::create_dir_all(&prefix).unwrap();
        let installed = prefix.join(name);
        self.copy_of_the_binary(&installed);
        installed
    }

    fn install(&self) -> PathBuf {
        self.install_as("worklog")
    }

    fn upgrade(&self, installed: &Path, args: &[&str]) -> Ran {
        let mut program = self.program(installed);
        program.env(RELEASES, self.releases());
        run_as(program, &self.home(), args)
    }

    pub(super) fn copy_of_the_binary(&self, to: &Path) {
        fs::copy(binary(), to).unwrap();
        let mut version = self.program(to);
        version.arg("--version");
        loop {
            match version.output() {
                Err(busy) if busy.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                    std::thread::yield_now();
                }
                ran => break assert!(ran.expect("the copy runs").status.success()),
            }
        }
    }
}

fn beside(file: &Path) -> Vec<OsString> {
    let dir = file.parent().expect("a directory");
    let entries = fs::read_dir(dir).unwrap();
    entries.map(|entry| entry.unwrap().file_name()).collect()
}

struct Stale {
    host: Host,
    installed: PathBuf,
    skill: PathBuf,
    settings: PathBuf,
    completions: PathBuf,
}

impl Stale {
    fn new() -> Stale {
        let host = Host::set_up("desk").on_path().with_agents(&[".claude"]);
        let (skill, settings) = (host.skill_of(".claude"), host.hooks_of(".claude"));
        fs::create_dir_all(skill.parent().unwrap()).unwrap();
        fs::write(&skill, "old").unwrap();
        let stale = serde_json::json!(
            {"hooks": [{"type": "command", "command": "\"/gone/worklog\" context"}]}
        );
        let hooks = serde_json::json!({"hooks": {"SessionStart": [stale]}});
        fs::write(&settings, hooks.to_string()).unwrap();
        Stale {
            installed: host.install(),
            completions: host.fish(),
            host,
            skill,
            settings,
        }
    }

    fn upgrade(&self, args: &[&str]) -> Ran {
        self.host.upgrade(&self.installed, args)
    }

    fn hook(&self) -> String {
        self.host.session_hook(".claude")
    }

    fn fish_line(&self) -> String {
        fs::read_to_string(&self.completions).unwrap()
    }
}

#[test]
fn upgrade_has_the_release_it_put_in_place_refresh_the_host() {
    let stale = Stale::new();
    let released = stale.host.root.join("released/worklog");
    fs::create_dir_all(released.parent().unwrap()).unwrap();
    stale.host.copy_of_the_binary(&released);
    let handing_on = format!("#!/bin/sh\nexec \"{}\" \"$@\"\n", released.display());
    stale
        .host
        .publish("v9.9.9", handing_on.as_bytes(), handing_on.as_bytes());
    let checked = stale.upgrade(&["upgrade", "--check"]);
    assert_eq!(
        (checked.stdout, checked.stderr.as_str(), checked.code),
        (format!("current: {CURRENT}\nlatest: 9.9.9\n"), "", Some(0))
    );
    let checked = stale.upgrade(&["upgrade", "--check", "--json"]);
    assert_eq!((checked.stderr.as_str(), checked.code), ("", Some(0)));
    assert_eq!(
        one_value(&checked.stdout),
        Some(serde_json::json!({"current": CURRENT, "latest": "9.9.9", "newer": true}))
    );
    assert_eq!(fs::read_to_string(&stale.skill).unwrap(), "old");
    assert!(!stale.completions.exists());

    let mut program = stale.host.program(&stale.installed);
    program
        .env(RELEASES, stale.host.releases())
        .env("PATH", path_finding(&released));
    let upgraded = run_as(program, &stale.host.home(), &["upgrade"]);
    assert_eq!(
        upgraded.stderr,
        format!("worklog: upgraded {CURRENT} to 9.9.9\n")
    );
    assert_eq!(
        upgraded.stdout,
        lines(&[
            stale.installed.clone(),
            stale.skill.clone(),
            stale.settings.clone(),
            stale.completions.clone()
        ])
    );
    assert_eq!(upgraded.code, Some(0));
    assert_eq!(beside(&stale.installed), ["worklog"]);
    assert_eq!(fs::read(&stale.installed).unwrap(), handing_on.as_bytes());
    assert_ne!(fs::read_to_string(&stale.skill).unwrap(), "old");
    assert_eq!(
        stale.hook(),
        format!(
            "\"{}\" context --hook claude 2>/dev/null || true",
            released.display()
        )
    );
    assert_eq!(
        stale.fish_line(),
        format!("COMPLETE=fish \"{}\" | source\n", released.display())
    );
}

#[test]
fn upgrade_replaces_the_binary_only_with_a_newer_release_whose_checksum_matches() {
    let stale = Stale::new();
    let bytes = fs::read(binary()).unwrap();
    let path = |file: &Path| file.display().to_string();
    stale.host.publish("v9.9.9", &bytes, &bytes);
    let upgraded = stale.upgrade(&["upgrade", "--json"]);
    assert_eq!((upgraded.stderr.as_str(), upgraded.code), ("", Some(0)));
    assert_eq!(
        one_value(&upgraded.stdout),
        Some(serde_json::json!({
            "current": CURRENT,
            "latest": "9.9.9",
            "outcome": "upgraded",
            "written": [
                path(&stale.installed),
                path(&stale.skill),
                path(&stale.settings),
                path(&stale.completions),
            ],
        }))
    );
    assert_eq!(fs::read(&stale.installed).unwrap(), bytes);
    assert_eq!(
        stale.hook(),
        "\"$HOME/.local/bin/worklog\" context --hook claude 2>/dev/null || true"
    );
    assert_eq!(
        stale.fish_line(),
        "COMPLETE=fish \"$HOME/.local/bin/worklog\" | source\n"
    );

    stale.host.publish(&format!("v{CURRENT}"), b"", b"");
    fs::write(&stale.skill, "old").unwrap();
    let stayed = stale.upgrade(&["upgrade"]);
    assert_eq!(stayed.stderr, format!("worklog: already at {CURRENT}\n"));
    assert_eq!(
        (stayed.stdout, stayed.code),
        (
            lines(&[stale.skill.clone(), stale.completions.clone()]),
            Some(0)
        )
    );
    let checked = stale.upgrade(&["upgrade", "--check"]);
    assert_eq!(
        (checked.stdout, checked.stderr.as_str(), checked.code),
        (
            format!("current: {CURRENT}\nlatest: {CURRENT}\n"),
            "",
            Some(0)
        )
    );

    stale.host.publish("v9.9.9", b"tampered", b"");
    assert_refused(
        &stale.upgrade(&["upgrade"]),
        1,
        &format!(
            "worklog: {}: the checksum does not match the release\n",
            release_asset()
        ),
    );
    assert_eq!(fs::read(&stale.installed).unwrap(), bytes);
    assert_eq!(beside(&stale.installed), ["worklog"]);
}

#[test]
fn a_release_that_does_not_run_here_leaves_the_binary_and_the_host_as_they_were() {
    let stale = Stale::new();
    let bytes = fs::read(&stale.installed).unwrap();
    let unrunnable = b"\x7fELF\x02\x01\x01";
    stale.host.publish("v9.9.9", unrunnable, unrunnable);
    let stopped = stale.upgrade(&["upgrade"]);
    let why = format!(
        "worklog: {}: does not run on this machine: ",
        release_asset()
    );
    assert!(stopped.stderr.starts_with(&why), "{}", stopped.stderr);
    assert_eq!((stopped.stdout.as_str(), stopped.code), ("", Some(1)));
    assert_eq!(fs::read(&stale.installed).unwrap(), bytes);
    assert_eq!(beside(&stale.installed), ["worklog"]);
    assert_eq!(fs::read_to_string(&stale.skill).unwrap(), "old");
}

#[test]
fn an_upgrade_check_against_releases_that_do_not_read_is_refused_in_text_and_in_json() {
    let stale = Stale::new();
    let latest = stale.host.releases().join("latest");
    let asked = [
        &["upgrade", "--check"][..],
        &["upgrade", "--check", "--json"],
    ];
    let refused = |stale: &Stale| {
        for line in asked {
            let checked = stale.upgrade(line);
            assert_eq!((checked.stdout.as_str(), checked.code), ("", Some(1)));
            let said = checked
                .stderr
                .strip_prefix(&format!("worklog: {}: ", latest.display()));
            assert!(
                said.is_some_and(|why| why.ends_with('\n')),
                "{}",
                checked.stderr
            );
            assert_eq!(checked.stderr.lines().count(), 1);
        }
    };
    refused(&stale);
    fs::create_dir_all(stale.host.releases()).unwrap();
    refused(&stale);
    fs::write(&latest, "\n").unwrap();
    for line in asked {
        assert_refused(
            &stale.upgrade(line),
            1,
            "worklog: `` is not a version of the form X.Y.Z\n",
        );
    }
    assert_eq!(fs::read_to_string(&stale.skill).unwrap(), "old");
    assert_eq!(beside(&stale.installed), ["worklog"]);
}

#[test]
fn the_refresh_after_an_upgrade_is_run_by_the_file_at_the_binary_s_own_path() {
    let host = Host::new();
    let installed = host.install();
    let echoing = b"#!/bin/sh\nprintf '%s\\n' \"$0\" \"$*\"\n";
    host.publish("v9.9.9", echoing, echoing);
    let upgraded = host.upgrade(&installed, &["upgrade"]);
    assert_eq!(
        upgraded.stderr,
        format!("worklog: upgraded {CURRENT} to 9.9.9\n")
    );
    let path = installed.display();
    assert_eq!(
        (upgraded.stdout, upgraded.code),
        (format!("{path}\n{path}\nrefresh\n"), Some(0))
    );
    assert_eq!(fs::read(&installed).unwrap(), echoing);
    assert_eq!(beside(&installed), ["worklog"]);

    let installed = host.install();
    let failing = b"#!/bin/sh\n[ \"$1\" = --version ] && exit 0\necho /desk/skill\necho 'worklog: no agents here' >&2\nexit 1\n";
    host.publish("v9.9.9", failing, failing);
    let stopped = host.upgrade(&installed, &["upgrade"]);
    assert_eq!(
        stopped.stderr,
        format!(
            "worklog: upgraded {CURRENT} to 9.9.9\n\
             worklog: {path} refresh: no agents here\n"
        )
    );
    assert_eq!(
        (stopped.stdout, stopped.code),
        (format!("{path}\n/desk/skill\n"), Some(1))
    );
    assert_eq!(fs::read(&installed).unwrap(), failing);

    let installed = host.install();
    host.publish("v9.9.9", failing, failing);
    let stopped = host.upgrade(&installed, &["upgrade", "--json"]);
    assert_eq!(
        one_value(&stopped.stdout),
        Some(serde_json::json!({
            "current": CURRENT,
            "latest": "9.9.9",
            "outcome": "upgraded",
            "written": [path.to_string(), "/desk/skill"],
        }))
    );
    assert_eq!(
        (stopped.stderr, stopped.code),
        (
            format!("worklog: {path} refresh: no agents here\n"),
            Some(1)
        )
    );
}

#[test]
fn an_upgrade_whose_new_binary_cannot_write_for_fish_says_what_that_binary_wrote() {
    let stale = Stale::new();
    fs::create_dir(&stale.completions).unwrap();
    let bytes = fs::read(binary()).unwrap();
    stale.host.publish("v9.9.9", &bytes, &bytes);
    let stopped = stale.upgrade(&["upgrade"]);
    assert_eq!(
        (stopped.stdout, stopped.code),
        (
            lines(&[
                stale.installed.clone(),
                stale.skill.clone(),
                stale.settings.clone()
            ]),
            Some(1)
        )
    );
    let said: Vec<&str> = stopped.stderr.lines().collect();
    assert_eq!(said.len(), 2, "{}", stopped.stderr);
    assert_eq!(said[0], format!("worklog: upgraded {CURRENT} to 9.9.9"));
    let failed = format!(
        "worklog: {} refresh: {}: ",
        stale.installed.display(),
        stale.completions.display()
    );
    assert!(said[1].starts_with(&failed), "{}", stopped.stderr);
    assert_ne!(fs::read_to_string(&stale.skill).unwrap(), "old");
}

#[test]
fn a_binary_under_another_file_name_is_upgraded_on_a_host_with_fish() {
    let host = Host::set_up("desk").on_path().with_agents(&[".claude"]);
    let completions = host.fish();
    let skill = host.skill_of(".claude");
    fs::create_dir_all(skill.parent().unwrap()).unwrap();
    fs::write(&skill, "old").unwrap();
    let installed = host.install_as("worklog-0.3.0");
    let bytes = fs::read(binary()).unwrap();
    host.publish("v9.9.9", &bytes, &bytes);
    let upgraded = host.upgrade(&installed, &["upgrade"]);
    assert_eq!(
        upgraded.stderr,
        format!(
            "worklog: upgraded {CURRENT} to 9.9.9\n{}",
            fish_left_out(&installed)
        )
    );
    assert_eq!(
        (upgraded.stdout, upgraded.code),
        (lines(&[installed.clone(), skill.clone()]), Some(0))
    );
    assert_ne!(fs::read_to_string(&skill).unwrap(), "old");

    host.publish(&format!("v{CURRENT}"), b"", b"");
    fs::write(&skill, "old").unwrap();
    let stayed = host.upgrade(&installed, &["upgrade"]);
    assert_eq!(
        stayed.stderr,
        format!(
            "worklog: already at {CURRENT}\n{}",
            fish_left_out(&installed)
        )
    );
    assert_eq!(
        (stayed.stdout, stayed.code),
        (lines(std::slice::from_ref(&skill)), Some(0))
    );
    assert!(!completions.exists());
}

#[test]
fn a_misnamed_binary_whose_hook_is_installed_is_upgraded_and_its_refresh_refused_by_the_hook_s_rule()
 {
    let host = Host::set_up("desk").on_path().with_agents(&[".claude"]);
    let completions = host.fish();
    host.ok(&["agents", "install"]);
    let installed = host.install_as("worklog-0.3.0");
    let refusal = format!(
        "{}: the binary's file name must be worklog, or its hook is not found again\n",
        installed.display()
    );
    let bytes = fs::read(binary()).unwrap();
    host.publish(&format!("v{CURRENT}"), b"", b"");
    let before = snapshot(&host);
    let stayed = host.upgrade(&installed, &["upgrade"]);
    assert_refused(
        &stayed,
        1,
        &format!("worklog: already at {CURRENT}\nworklog: {refusal}"),
    );
    assert_eq!(snapshot(&host), before);

    host.publish("v9.9.9", &bytes, &bytes);
    let upgraded = host.upgrade(&installed, &["upgrade"]);
    assert_eq!(
        upgraded.stderr,
        format!(
            "worklog: upgraded {CURRENT} to 9.9.9\n\
             worklog: {} refresh: {refusal}",
            installed.display()
        )
    );
    assert_eq!(
        (upgraded.stdout, upgraded.code),
        (lines(std::slice::from_ref(&installed)), Some(1))
    );
    assert!(!completions.exists());
    assert_eq!(host.hooks_json(".claude"), {
        let hooks = &before
            .iter()
            .find(|(path, _)| path.ends_with("settings.json"));
        let (_, bytes) = hooks.expect("the hooks file");
        serde_json::from_slice::<Value>(bytes.as_ref().unwrap()).unwrap()
    });
}

#[test]
fn an_upgrade_and_the_refresh_it_has_the_new_binary_run_are_no_runs_the_usage_log_holds() {
    let host = Host::set_up("desk").with_agents(&[".claude"]);
    let installed = host.install();
    let found = || {
        let mut program = host.program(Path::new("worklog"));
        program.env("PATH", installed.parent().expect("a directory"));
        program.env(RELEASES, host.releases());
        program
    };
    let used = |args: &[&str]| run_as(found(), &host.home(), args);
    let logged = || -> Vec<String> {
        let logged = host.logged();
        let command = |line: &Value| line["command"].as_str().expect("a command").to_owned();
        logged.iter().map(command).collect()
    };
    host.publish(&format!("v{CURRENT}"), b"", b"");
    assert_eq!(used(&["topics"]).code, Some(0));
    assert_eq!(logged(), ["topics"]);

    assert_eq!(used(&["upgrade", "--check"]).code, Some(0));
    let stayed = used(&["upgrade"]);
    assert_eq!(
        (stayed.stderr, stayed.code),
        (format!("worklog: already at {CURRENT}\n"), Some(0))
    );
    let bytes = fs::read(binary()).unwrap();
    host.publish("v9.9.9", &bytes, &bytes);
    assert_eq!(used(&["upgrade", "--check"]).code, Some(0));
    let upgraded = used(&["upgrade"]);
    assert_eq!(
        (upgraded.stderr, upgraded.code),
        (format!("worklog: upgraded {CURRENT} to 9.9.9\n"), Some(0))
    );
    assert_eq!(upgraded.stdout, lines(std::slice::from_ref(&installed)));
    assert_eq!(logged(), ["topics"]);

    assert_eq!(used(&["facts"]).code, Some(0));
    assert_eq!(logged(), ["topics", "facts"]);
}

impl Host {
    fn run_under_home(&self, args: &[&str]) -> Ran {
        let mut program = self.program(&binary());
        program.env_remove(OVERRIDE);
        run_as(program, &self.home(), args)
    }

    fn ok_under_home(&self, args: &[&str]) -> String {
        let ran = self.run_under_home(args);
        assert_eq!(ran.stderr, "", "{args:?}");
        assert_eq!(ran.code, Some(0), "{args:?}");
        ran.stdout
    }

    fn init_under_home(&self) -> String {
        let store = self.store();
        let store = store.to_str().unwrap();
        self.ok_under_home(&["init", "desk", "--store", store, "--summary", "A machine"])
    }
}

#[test]
fn refresh_takes_the_hook_the_tool_before_the_rebuild_left_as_its_own() {
    for spelled_with_home in [true, false] {
        let host = Host::set_up("desk").on_path().with_agents(&[".claude"]);
        let home = if spelled_with_home {
            "$HOME".to_owned()
        } else {
            host.home().display().to_string()
        };
        let command = format!("\"{home}/.local/bin/worklog\" context 2>/dev/null || true");
        let theirs = serde_json::json!({"hooks": [{"type": "command", "command": "date"}]});
        let left = serde_json::json!({"hooks": [{"type": "command", "command": command}]});
        let before = serde_json::json!({"hooks": {"SessionStart": [theirs, left]}});
        fs::write(host.hooks_of(".claude"), before.to_string()).unwrap();

        let printed = host.ok(&["refresh"]);
        assert_eq!(printed, lines(&[host.hooks_of(".claude")]), "{command}");
        let ours =
            serde_json::json!({"hooks": [{"type": "command", "command": hook_command(".claude")}]});
        assert_eq!(
            host.hooks_json(".claude")["hooks"]["SessionStart"],
            serde_json::json!([theirs, ours]),
            "{command}"
        );
        assert_eq!(host.ok(&["refresh"]), "", "{command}");
    }
}

#[test]
fn refresh_writes_its_skill_over_the_one_the_tool_before_the_rebuild_left() {
    let host = Host::set_up("desk").on_path().with_agents(&[".codex"]);
    let left = host.home().join(".codex/skills/worklog/SKILL.md");
    fs::create_dir_all(left.parent().unwrap()).unwrap();
    fs::write(&left, "---\nname: worklog\ndescription: Lamp notes\n---\n").unwrap();
    assert_eq!(left, host.skill_of(".codex"));

    let printed = host.ok(&["refresh"]);
    assert_eq!(
        printed,
        lines(&[
            host.skill_of(".codex"),
            host.rule_of_codex(),
            host.config_of_codex()
        ])
    );
    assert_eq!(
        fs::read_to_string(&left).unwrap(),
        include_str!("../../skill/SKILL.md")
    );
    assert_eq!(host.ok(&["refresh"]), "");
}

#[test]
fn a_host_holding_the_config_of_the_tool_before_the_rebuild_is_not_set_up_until_init() {
    let host = Host::new();
    let left = host.home().join(".config/worklog/config");
    fs::create_dir_all(left.parent().unwrap()).unwrap();
    let text = "machine: desk\nstore: /home/desk/store\n";
    fs::write(&left, text).unwrap();

    for line in [
        &["topics"][..],
        &["new", "topic", "lantern"],
        &["serve", "--bind", "127.0.0.1:0"],
    ] {
        assert_refused(&host.run_under_home(line), 1, NOT_SET_UP);
    }
    let opened = host.run_under_home(&["context"]);
    assert_eq!(
        (opened.stdout.as_str(), opened.stderr.as_str(), opened.code),
        ("", NOT_SET_UP, Some(0))
    );

    assert_eq!(host.init_under_home(), "desk created\n");
    assert_eq!(fs::read_to_string(&left).unwrap(), text);
    assert!(left.with_file_name("config.toml").is_file());
    let listed = host.ok_under_home(&["topics"]);
    assert!(listed.ends_with("  desk  A machine\n"), "{listed}");
}

#[test]
fn the_drafts_the_tool_before_the_rebuild_left_are_passed_over_and_kept_beside_new_ones() {
    let host = Host::new();
    let drafts = host.home().join(".local/state/worklog/drafts");
    let left = [
        (
            "fact/lantern/relay.md",
            "---\nsummary: Pin four\n---\nThe relay is on pin four.\n",
        ),
        (
            "fact/lantern/relay.parents",
            "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9\n",
        ),
        (
            "entry/2026-09/2026-09-04-lamp.md",
            "---\nsummary: Rewired the lamp\ntags: [lantern]\n---\nDone.\n",
        ),
        ("entry/2026-09/2026-09-04-lamp.parents", ""),
    ];
    for (file, text) in left {
        fs::create_dir_all(drafts.join(file).parent().unwrap()).unwrap();
        fs::write(drafts.join(file), text).unwrap();
    }
    host.init_under_home();
    assert_eq!(host.ok_under_home(&["drafts"]), "");

    let printed = host.ok_under_home(&["new", "topic", "lantern"]);
    let opened = PathBuf::from(printed.strip_suffix('\n').expect("one line"));
    assert_eq!(opened.parent(), Some(drafts.as_path()), "{printed}");
    let text = fs::read_to_string(&opened).unwrap();
    fs::write(
        &opened,
        text.replacen("summary = \"\"", "summary = \"A thing\"", 1),
    )
    .unwrap();
    let listed = host.ok_under_home(&["drafts"]);
    assert_eq!(listed.lines().count(), 1, "{listed}");
    assert!(listed.contains("lantern"), "{listed}");
    assert_stored(&host.ok_under_home(&["save", "lantern"]), "lantern");
    assert_eq!(host.ok_under_home(&["drafts"]), "");
    for (file, text) in left {
        assert_eq!(fs::read_to_string(drafts.join(file)).unwrap(), text);
    }
}

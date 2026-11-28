use super::*;

impl Host {
    pub(super) fn with_agents(self, homes: &[&str]) -> Host {
        for home in homes {
            fs::create_dir_all(self.home().join(home)).unwrap();
        }
        self
    }

    pub(super) fn skill_of(&self, home: &str) -> PathBuf {
        self.home().join(home).join("skills/worklog/SKILL.md")
    }

    pub(super) fn hooks_of(&self, home: &str) -> PathBuf {
        let file = if home == ".claude" {
            "settings.json"
        } else {
            "hooks.json"
        };
        self.home().join(home).join(file)
    }

    pub(super) fn rule_of_codex(&self) -> PathBuf {
        self.home().join(".codex/rules/worklog.rules")
    }

    pub(super) fn config_of_codex(&self) -> PathBuf {
        self.home().join(".codex/config.toml")
    }

    fn drafts(&self) -> PathBuf {
        self.root.join("next/drafts")
    }

    pub(super) fn hooks_json(&self, home: &str) -> Value {
        serde_json::from_str(&fs::read_to_string(self.hooks_of(home)).unwrap()).unwrap()
    }

    fn assert_placed(&self, home: &str) {
        let skill = fs::read_to_string(self.skill_of(home)).unwrap();
        assert!(skill.contains("name: worklog"), "{skill}");
        assert_eq!(self.session_hook(home), hook_command(home));
    }

    pub(super) fn session_hook(&self, home: &str) -> String {
        let hooks = self.hooks_json(home);
        let command = if home == ".gemini/config" {
            &hooks["worklog"]["SessionStart"][0]["command"]
        } else {
            &hooks["hooks"]["SessionStart"][0]["hooks"][0]["command"]
        };
        command.as_str().expect("a command").to_owned()
    }

    pub(super) fn placed(&self, homes: &[&str]) -> Vec<PathBuf> {
        (homes.iter())
            .flat_map(|home| {
                let codex = *home == ".codex";
                let rule = codex.then(|| self.rule_of_codex());
                let config = codex.then(|| self.config_of_codex());
                [
                    Some(self.skill_of(home)),
                    rule,
                    config,
                    Some(self.hooks_of(home)),
                ]
            })
            .flatten()
            .collect()
    }
}

pub(super) fn hook_command(home: &str) -> String {
    let word = match home {
        ".codex" => "codex",
        ".gemini/config" => "antigravity",
        _ => "claude",
    };
    format!(
        "\"{}\" context --hook {word} 2>/dev/null || true",
        binary().display()
    )
}

pub(super) fn lines(paths: &[PathBuf]) -> String {
    let mut text = String::new();
    for path in paths {
        text.push_str(&path.display().to_string());
        text.push('\n');
    }
    text
}

const INIT: [&str; 5] = ["init", "desk", "--store", "kept", "--summary"];

pub(super) fn init_line(extra: &[&'static str]) -> Vec<&'static str> {
    [&INIT[..], &["A machine"], extra].concat()
}

pub(super) type Snapshot = BTreeMap<PathBuf, Option<Vec<u8>>>;

fn tree(root: &Path, dir: &Path, found: &mut Snapshot) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let relative = path.strip_prefix(root).unwrap().to_path_buf();
        if path.is_dir() {
            found.insert(relative, None);
            tree(root, &path, found);
        } else {
            found.insert(relative, Some(fs::read(&path).unwrap()));
        }
    }
}

pub(super) fn snapshot(host: &Host) -> Snapshot {
    let mut found = Snapshot::new();
    tree(&host.root, &host.root, &mut found);
    found
}

// A read of a store writes the host's cache, and with it the directory that holds it.
pub(super) fn snapshot_without_cache(host: &Host) -> Snapshot {
    let mut found = snapshot(host);
    found.retain(|path, _| path != Path::new("next") && !path.starts_with("next/cache"));
    found
}

#[test]
fn init_with_agents_installs_for_every_agent_present_and_prints_the_paths() {
    let all = [".claude", ".codex", ".gemini/config"];
    let host = Host::new().on_path().with_agents(&all);
    let printed = host.ok(&init_line(&["--agents"]));
    let paths = host.placed(&all);
    assert_eq!(printed, format!("desk created\n{}", lines(&paths)));
    for home in all {
        host.assert_placed(home);
    }
}

#[test]
fn join_with_agents_installs_for_the_agent_present_and_prints_the_paths() {
    let desk = Host::set_up("desk").on_path();
    let phone = Host::new().on_path().with_agents(&[".claude"]);
    let store = desk.store();
    let printed = phone.ok(&[
        "join",
        "desk",
        "--store",
        store.to_str().unwrap(),
        "--agents",
    ]);
    let paths = phone.placed(&[".claude"]);
    assert_eq!(printed, format!("desk joined\n{}", lines(&paths)));
    phone.assert_placed(".claude");
}

#[test]
fn init_json_carries_the_paths_it_wrote_and_none_without_the_flag() {
    let plain = Host::new().on_path().with_agents(&[".claude"]);
    let bound = plain.json(&init_line(&[]));
    assert_eq!(bound["written"], serde_json::json!([]), "{bound}");
    assert!(!plain.skill_of(".claude").exists());
    assert!(!plain.hooks_of(".claude").exists());

    let host = Host::new().on_path().with_agents(&[".claude", ".codex"]);
    let bound = host.json(&init_line(&["--agents"]));
    let paths: Vec<String> = (host.placed(&[".claude", ".codex"]).iter())
        .map(|path| path.display().to_string())
        .collect();
    assert_eq!(bound["written"], serde_json::json!(paths), "{bound}");
    assert_eq!(bound["label"], "desk", "{bound}");
}

#[test]
fn init_with_agents_and_no_agent_home_is_refused_before_anything_is_written() {
    let host = Host::new().on_path();
    let before = snapshot(&host);
    let ran = host.run(&init_line(&["--agents"]));
    assert_refused(
        &ran,
        1,
        "worklog: no Claude Code, Codex or Antigravity home on this machine\n",
    );
    assert_eq!(snapshot(&host), before);
    assert!(!host.root.join("next").exists());
    assert!(!host.home().join("kept").exists());
    assert_refused(&host.run(&["topics"]), 1, NOT_SET_UP);
}

#[test]
fn agents_install_reaches_the_agents_present_and_notes_a_hook_already_there() {
    let host = Host::new().on_path().with_agents(&[".codex"]);
    assert_refused(&host.run(&["topics"]), 1, NOT_SET_UP);
    let first = host.ok(&["agents", "install"]);
    assert_eq!(first, lines(&host.placed(&[".codex"])));
    assert!(
        fs::read_to_string(host.rule_of_codex())
            .unwrap()
            .contains("pattern = [\"worklog\"]")
    );
    assert_eq!(
        fs::read_to_string(host.config_of_codex()).unwrap(),
        format!(
            "[sandbox_workspace_write]\nwritable_roots = [\"{}\"]\n",
            host.drafts().display()
        )
    );
    assert!(host.drafts().is_dir());
    assert!(!host.home().join(".claude").exists());
    let hooks = fs::read(host.hooks_of(".codex")).unwrap();

    let again = host.run(&["agents", "install"]);
    assert_eq!(
        again.stdout,
        lines(&[host.skill_of(".codex"), host.rule_of_codex()])
    );
    assert_eq!(
        again.stderr,
        format!(
            "worklog: {}: a SessionStart hook already runs worklog context\n",
            host.hooks_of(".codex").display()
        )
    );
    assert_eq!(again.code, Some(0));
    assert_eq!(fs::read(host.hooks_of(".codex")).unwrap(), hooks);
    assert_eq!(host.ok(&["agents", "refresh"]), "");
}

#[test]
fn only_the_binary_path_finds_sets_the_agents_up_or_takes_them_back() {
    let host = Host::set_up("desk")
        .on_path()
        .with_agents(&[".claude", ".codex"]);
    let elsewhere = |args: &[&str]| {
        let mut program = host.program(&binary());
        program.env("PATH", &host.root);
        run_as(program, &host.home(), args)
    };
    let not_found = format!(
        "worklog: {}: not the worklog that PATH finds, which is the one an agent runs",
        binary().display()
    );
    let before = snapshot(&host);
    assert_refused(
        &elsewhere(&["agents", "install"]),
        1,
        &format!("{not_found}\n"),
    );
    assert_eq!(snapshot(&host), before);

    host.ok(&["agents", "install"]);
    fs::create_dir_all(host.home().join(".config/fish/completions")).unwrap();
    let before = snapshot(&host);
    for args in [&["refresh"][..], &["agents", "refresh"]] {
        let ran = elsewhere(args);
        assert_eq!(
            (ran.stdout.as_str(), ran.stderr.as_str(), ran.code),
            (
                "",
                format!("{not_found}; nothing is refreshed\n").as_str(),
                Some(0)
            ),
            "{args:?}"
        );
        assert_eq!(snapshot(&host), before, "{args:?}");
    }
    host.ok(&["new", "topic", "atlas"]);
    let before = snapshot(&host);
    for args in [&["uninstall"][..], &["agents", "uninstall"]] {
        assert_refused(&elsewhere(args), 1, &format!("{not_found}\n"));
        assert_eq!(snapshot(&host), before, "{args:?}");
    }
}

#[test]
fn agents_install_with_no_agent_home_is_refused() {
    let host = Host::new().on_path();
    let ran = host.run(&["agents", "install"]);
    assert_refused(
        &ran,
        1,
        "worklog: no Claude Code, Codex or Antigravity home on this machine\n",
    );
    assert!(!host.home().join(".claude").exists());
}

#[test]
fn agents_refresh_writes_nothing_where_there_is_nothing_to_bring_up() {
    let host = Host::new();
    let before = snapshot(&host);
    let ran = host.run(&["agents", "refresh"]);
    assert_eq!((ran.stdout.as_str(), ran.stderr.as_str()), ("", ""));
    assert_eq!(ran.code, Some(0));
    assert_eq!(snapshot(&host), before);
    assert!(!host.home().join(".claude").exists());
    assert!(!host.home().join(".codex").exists());

    let host = Host::new().with_agents(&[".claude", ".codex"]);
    let before = snapshot(&host);
    assert_eq!(host.ok(&["agents", "refresh"]), "");
    assert_eq!(snapshot(&host), before);
}

#[test]
fn agents_refresh_rewrites_a_stale_skill_rule_and_hook_and_nothing_else() {
    let host = Host::new().on_path().with_agents(&[".claude", ".codex"]);
    fs::create_dir_all(host.skill_of(".claude").parent().unwrap()).unwrap();
    fs::write(host.skill_of(".claude"), "old").unwrap();
    let theirs = serde_json::json!({"hooks": [{"type": "command", "command": "date"}]});
    let stale = serde_json::json!(
        {"hooks": [{"type": "command", "command": "\"/gone/worklog\" context"}]}
    );
    let before = serde_json::json!({"hooks": {"SessionStart": [theirs, stale]}});
    fs::write(host.hooks_of(".codex"), before.to_string()).unwrap();

    let printed = host.ok(&["agents", "refresh"]);
    assert_eq!(
        printed,
        lines(&[
            host.skill_of(".claude"),
            host.rule_of_codex(),
            host.config_of_codex(),
            host.hooks_of(".codex")
        ])
    );
    assert_ne!(fs::read_to_string(host.skill_of(".claude")).unwrap(), "old");
    fs::write(host.rule_of_codex(), "old").unwrap();
    assert_eq!(
        host.ok(&["agents", "refresh"]),
        lines(&[host.rule_of_codex()])
    );
    assert_ne!(fs::read_to_string(host.rule_of_codex()).unwrap(), "old");
    assert!(!host.hooks_of(".claude").exists());
    assert!(!host.skill_of(".codex").exists());
    let after = host.hooks_json(".codex");
    let groups = after["hooks"]["SessionStart"].as_array().unwrap();
    assert_eq!(groups[0], theirs);
    assert_eq!(groups[1]["hooks"][0]["command"], hook_command(".codex"));
    assert_eq!(host.ok(&["agents", "refresh"]), "");
}

#[test]
fn agents_uninstall_takes_back_only_what_install_placed() {
    let host = Host::new().on_path().with_agents(&[".claude", ".codex"]);
    let other_skill = host.home().join(".claude/skills/other/SKILL.md");
    fs::create_dir_all(other_skill.parent().unwrap()).unwrap();
    fs::write(&other_skill, "desk").unwrap();
    let theirs = serde_json::json!({"hooks": [{"type": "command", "command": "date"}]});
    let before = serde_json::json!(
        {"model": "atlas", "hooks": {"SessionStart": [theirs], "Stop": []}}
    );
    fs::write(host.hooks_of(".claude"), before.to_string()).unwrap();
    host.ok(&["agents", "install"]);

    let printed = host.ok(&["agents", "uninstall"]);
    let skills = |home: &str| host.skill_of(home).parent().unwrap().to_path_buf();
    assert_eq!(
        printed,
        lines(&[
            skills(".claude"),
            host.hooks_of(".claude"),
            skills(".codex"),
            host.rule_of_codex(),
            host.config_of_codex(),
            host.hooks_of(".codex"),
        ])
    );
    assert!(!host.rule_of_codex().exists());
    assert_eq!(fs::read_to_string(host.config_of_codex()).unwrap(), "");
    assert_eq!(fs::read_to_string(&other_skill).unwrap(), "desk");
    assert!(!skills(".claude").exists());
    assert_eq!(host.hooks_json(".claude"), before);
    assert_eq!(host.ok(&["agents", "uninstall"]), "");
}

#[test]
fn uninstall_takes_back_what_setup_wrote_and_leaves_the_store_and_the_binary() {
    let host = Host::set_up("desk")
        .on_path()
        .with_agents(&[".claude", ".codex"]);
    host.ok(&["agents", "install"]);
    let fish = host.fish();
    host.ok(&["refresh"]);
    let next = host.root.join("next");
    fs::create_dir_all(next.join("cache")).unwrap();
    fs::write(next.join("cache/0123456789abcdef.store"), "").unwrap();
    let mut stored = Vec::new();
    version_files(&host.store(), &mut stored);
    host.ok(&["new", "topic", "atlas"]);
    let before = snapshot(&host);
    assert_refused(
        &host.run(&["uninstall"]),
        1,
        &format!(
            "worklog: {}: holds open drafts, which `worklog drafts` lists; save or discard each \
             first\n",
            host.drafts().display()
        ),
    );
    assert_eq!(snapshot(&host), before);

    host.ok(&["discard", "atlas"]);
    let ran = host.run(&["uninstall"]);
    let skills = |home: &str| host.skill_of(home).parent().unwrap().to_path_buf();
    assert_eq!(
        ran.stdout,
        lines(&[
            skills(".claude"),
            host.hooks_of(".claude"),
            skills(".codex"),
            host.rule_of_codex(),
            host.config_of_codex(),
            host.hooks_of(".codex"),
            fish.clone(),
            next.join("config.toml"),
            host.drafts(),
            next.join("cache"),
            next.clone(),
        ])
    );
    let stays = format!(
        "worklog: {}: this binary stays; delete it to finish\n",
        binary().display()
    );
    assert_eq!((ran.stderr.as_str(), ran.code), (stays.as_str(), Some(0)));
    assert!(!fish.exists() && !next.exists() && !skills(".claude").exists());
    let mut kept = Vec::new();
    version_files(&host.store(), &mut kept);
    assert_eq!(kept, stored);
    assert_refused(&host.run(&["topics"]), 1, NOT_SET_UP);

    let again = host.run(&["uninstall"]);
    assert_eq!(
        (again.stdout.as_str(), again.stderr.as_str(), again.code),
        ("", stays.as_str(), Some(0))
    );
}

#[test]
fn uninstall_names_the_drafts_folder_where_this_machine_can_no_longer_list_its_drafts() {
    let host = Host::set_up("desk").on_path();
    host.ok(&["new", "topic", "atlas"]);
    let config = host.root.join("next/config.toml");
    let moved = host.root.join("moved");
    fs::rename(host.store(), &moved).unwrap();
    let before = snapshot(&host);
    assert_refused(
        &host.run(&["uninstall"]),
        1,
        &format!(
            "worklog: {}: holds open drafts, and `worklog drafts` refuses: {}: this machine's \
             store is not a directory; {} names it\n",
            host.drafts().display(),
            host.store().display(),
            config.display()
        ),
    );
    assert_eq!(snapshot(&host), before);

    fs::rename(&moved, host.store()).unwrap();
    fs::remove_file(&config).unwrap();
    let before = snapshot(&host);
    assert_refused(
        &host.run(&["uninstall"]),
        1,
        &format!(
            "worklog: {}: holds open drafts, and `worklog drafts` refuses: this machine is not \
             set up; run `worklog init`\n",
            host.drafts().display()
        ),
    );
    assert_eq!(snapshot(&host), before);
}

#[test]
fn uninstall_leaves_a_directory_that_is_not_empty_in_place() {
    let host = Host::set_up("desk").on_path();
    let kept = host.drafts().join("kept");
    fs::create_dir_all(&kept).unwrap();
    let ran = host.run(&["uninstall"]);
    assert_eq!(ran.stdout, lines(&[host.root.join("next/config.toml")]));
    let left = |dir: &Path| {
        format!(
            "worklog: {}: left in place, since it is not empty\n",
            dir.display()
        )
    };
    assert_eq!(
        ran.stderr,
        format!(
            "{}{}worklog: {}: this binary stays; delete it to finish\n",
            left(&host.drafts()),
            left(&host.root.join("next")),
            binary().display()
        )
    );
    assert_eq!(ran.code, Some(0));
    assert!(kept.is_dir());
}

#[test]
fn agents_install_json_prints_the_written_object() {
    let host = Host::new().on_path().with_agents(&[".claude"]);
    let printed = host.json(&["agents", "install"]);
    let paths =
        [host.skill_of(".claude"), host.hooks_of(".claude")].map(|p| p.display().to_string());
    assert_eq!(printed, serde_json::json!({"written": paths}));
    assert_eq!(
        host.json(&["agents", "uninstall"])["written"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        host.json(&["agents", "uninstall"]),
        serde_json::json!({"written": []})
    );
}

#[test]
fn init_with_agents_over_a_hooks_file_it_cannot_edit_writes_nothing_at_all() {
    let host = Host::new().on_path().with_agents(&[".claude", ".codex"]);
    fs::write(host.hooks_of(".codex"), "{ not json").unwrap();
    let before = snapshot(&host);
    let ran = host.run(&init_line(&["--agents"]));
    assert_eq!((ran.stdout.as_str(), ran.code), ("", Some(1)));
    assert!(
        ran.stderr.starts_with(&format!(
            "worklog: {}: not readable as JSON",
            host.hooks_of(".codex").display()
        )),
        "{}",
        ran.stderr
    );
    assert_eq!(snapshot(&host), before);
    assert!(!host.root.join("next").exists());
    assert!(!host.home().join("kept").exists());
    assert_refused(&host.run(&["topics"]), 1, NOT_SET_UP);
}

#[test]
fn agents_install_writes_nothing_for_the_first_agent_when_the_second_cannot_be_edited() {
    let host = Host::new().on_path().with_agents(&[".claude", ".codex"]);
    fs::write(host.hooks_of(".codex"), "{\"hooks\": 1}").unwrap();
    let before = snapshot(&host);
    let refused = format!(
        "worklog: {}: `hooks` is not an object\n",
        host.hooks_of(".codex").display()
    );
    assert_refused(&host.run(&["agents", "install"]), 1, &refused);
    assert_eq!(snapshot(&host), before);
}

#[test]
fn agents_refresh_and_uninstall_over_a_hooks_file_that_is_not_json_change_nothing() {
    let host = Host::new().on_path().with_agents(&[".claude", ".codex"]);
    fs::create_dir_all(host.skill_of(".claude").parent().unwrap()).unwrap();
    fs::write(host.skill_of(".claude"), "old").unwrap();
    fs::write(host.hooks_of(".codex"), "{ not json").unwrap();
    let before = snapshot(&host);
    for action in ["refresh", "uninstall"] {
        let ran = host.run(&["agents", action]);
        assert_eq!((ran.stdout.as_str(), ran.code), ("", Some(1)), "{action}");
        assert!(ran.stderr.contains("not readable as JSON"), "{action}");
        assert_eq!(snapshot(&host), before, "{action}");
    }
}

#[test]
fn a_codex_config_keeps_what_it_held_through_an_install_and_an_uninstall() {
    let host = Host::new().on_path().with_agents(&[".codex"]);
    let theirs = "# mine\nmodel = \"atlas\"\n\n[sandbox_workspace_write]\n\
                  writable_roots = [\"/lantern\"]\n";
    fs::write(host.config_of_codex(), theirs).unwrap();
    host.ok(&["agents", "install"]);
    assert_eq!(
        fs::read_to_string(host.config_of_codex()).unwrap(),
        format!(
            "# mine\nmodel = \"atlas\"\n\n[sandbox_workspace_write]\n\
             writable_roots = [\"/lantern\", \"{}\"]\n",
            host.drafts().display()
        )
    );
    host.ok(&["agents", "uninstall"]);
    assert_eq!(fs::read_to_string(host.config_of_codex()).unwrap(), theirs);
}

#[test]
fn a_codex_config_of_another_shape_is_refused_and_nothing_is_written() {
    let host = Host::new().on_path().with_agents(&[".claude", ".codex"]);
    fs::write(host.config_of_codex(), "sandbox_workspace_write = 4\n").unwrap();
    let refused = format!(
        "worklog: {}: `sandbox_workspace_write` is not a table\n",
        host.config_of_codex().display()
    );
    let before = snapshot(&host);
    assert_refused(&host.run(&["agents", "install"]), 1, &refused);
    assert_eq!(snapshot(&host), before);

    let skill = host.skill_of(".codex");
    fs::create_dir_all(skill.parent().unwrap()).unwrap();
    fs::write(&skill, "old").unwrap();
    let before = snapshot(&host);
    for action in ["refresh", "uninstall"] {
        assert_refused(&host.run(&["agents", action]), 1, &refused);
        assert_eq!(snapshot(&host), before, "{action}");
    }
}

#[test]
fn agents_refresh_under_another_file_name_is_refused_only_over_a_hook() {
    let host = Host::new().on_path().with_agents(&[".claude", ".codex"]);
    let renamed = host.root.join("worklog-0.3.0");
    host.copy_of_the_binary(&renamed);
    let refresh = || run_as(host.program(&renamed), &host.home(), &["agents", "refresh"]);
    let before = snapshot(&host);
    let ran = refresh();
    assert_eq!((ran.stdout.as_str(), ran.stderr.as_str()), ("", ""));
    assert_eq!(ran.code, Some(0));
    assert_eq!(snapshot(&host), before);

    host.ok(&["agents", "install"]);
    let before = snapshot(&host);
    assert_refused(
        &refresh(),
        1,
        &format!(
            "worklog: {}: the binary's file name must be worklog, or its hook is not \
             found again\n",
            renamed.display()
        ),
    );
    assert_eq!(snapshot(&host), before);
}

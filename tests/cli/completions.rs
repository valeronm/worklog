use super::*;

impl Host {
    pub(super) fn fish(&self) -> PathBuf {
        let dir = self.home().join(".config/fish/completions");
        fs::create_dir_all(&dir).unwrap();
        dir.join("worklog.fish")
    }
}

fn fish_line() -> String {
    format!("COMPLETE=fish \"{}\" | source\n", binary().display())
}

#[test]
fn completions_prints_the_line_a_shell_takes_them_from_this_binary_with() {
    let host = Host::new();
    assert_eq!(host.ok(&["completions", "fish"]), fish_line());
    for shell in ["bash", "zsh"] {
        assert_eq!(
            host.ok(&["completions", shell]),
            format!("source <(COMPLETE={shell} \"{}\")\n", binary().display())
        );
    }
    for line in [
        &["completions", "fish", "--json"][..],
        &["completions", "elvish"],
        &["completions"],
    ] {
        let ran = host.run(line);
        assert_eq!((ran.stdout.as_str(), ran.code), ("", Some(2)), "{line:?}");
    }
    assert!(!host.root.join("next").exists());
}

#[test]
fn a_refresh_that_succeeds_notes_a_host_it_cannot_be_used_on_yet() {
    assert_refused(&Host::new().run(&["refresh"]), 0, NOT_SET_UP);

    let failing = Host::new().with_agents(&[".codex"]);
    let skill = failing.skill_of(".codex");
    fs::create_dir_all(skill.parent().unwrap()).unwrap();
    fs::write(&skill, "old").unwrap();
    let config = failing.config_of_codex();
    fs::write(&config, "sandbox_workspace_write = 4\n").unwrap();
    let refused = format!(
        "worklog: {}: `sandbox_workspace_write` is not a table\n",
        config.display()
    );
    assert_refused(&failing.run(&["refresh"]), 1, &refused);

    let host = Host::set_up("desk");
    fs::rename(host.store(), host.root.join("moved")).unwrap();
    let gone = format!(
        "worklog: {}: this machine's store is not a directory; {} names it\n",
        host.store().display(),
        host.root.join("next/config.toml").display()
    );
    assert_refused(&host.run(&["refresh"]), 0, &gone);
}

#[test]
fn refresh_writes_the_completions_where_fish_reads_them_and_only_where_fish_is() {
    let host = Host::set_up("desk").on_path().with_agents(&[".claude"]);
    assert_eq!(host.ok(&["refresh"]), "");
    assert!(!host.home().join(".config").exists());

    fs::create_dir_all(host.home().join(".config/fish")).unwrap();
    fs::write(host.home().join(".config/fish/completions"), "").unwrap();
    assert_eq!(host.ok(&["refresh"]), "");
    fs::remove_file(host.home().join(".config/fish/completions")).unwrap();

    let completions = host.fish();
    fs::create_dir_all(host.skill_of(".claude").parent().unwrap()).unwrap();
    fs::write(host.skill_of(".claude"), "old").unwrap();
    assert_eq!(
        host.ok(&["refresh"]),
        lines(&[host.skill_of(".claude"), completions.clone()])
    );
    assert_eq!(fs::read_to_string(&completions).unwrap(), fish_line());
    assert_eq!(
        host.ok(&["completions", "fish"]),
        fs::read_to_string(&completions).unwrap()
    );

    fs::write(&completions, "old").unwrap();
    let again = host.json(&["refresh"]);
    let path = completions.display().to_string();
    assert_eq!(again, serde_json::json!({"written": [path]}));
    assert_eq!(fs::read_to_string(&completions).unwrap(), fish_line());
    assert_eq!(host.ok(&["refresh"]), lines(&[completions]));
}

#[test]
fn agents_refresh_leaves_the_completions_as_they_are() {
    let host = Host::new().on_path().with_agents(&[".claude"]);
    let completions = host.fish();
    fs::create_dir_all(host.skill_of(".claude").parent().unwrap()).unwrap();
    fs::write(host.skill_of(".claude"), "old").unwrap();
    assert_eq!(
        host.ok(&["agents", "refresh"]),
        lines(&[host.skill_of(".claude")])
    );
    assert!(!completions.exists());
    fs::write(&completions, "old").unwrap();
    assert_eq!(host.ok(&["agents", "refresh"]), "");
    assert_eq!(fs::read_to_string(&completions).unwrap(), "old");
}

#[test]
fn refresh_follows_the_config_directory_the_environment_gives_fish() {
    let host = Host::set_up("desk").on_path();
    let under_home = host.fish();
    let given = host.root.join("config");
    fs::create_dir_all(given.join("fish/completions")).unwrap();
    let mut program = host.program(&binary());
    program.env("XDG_CONFIG_HOME", &given);
    let ran = run_as(program, &host.home(), &["refresh"]);
    let written = given.join("fish/completions/worklog.fish");
    assert_eq!(
        (ran.stdout, ran.stderr, ran.code),
        (
            lines(std::slice::from_ref(&written)),
            String::new(),
            Some(0)
        )
    );
    assert_eq!(fs::read_to_string(written).unwrap(), fish_line());
    assert!(!under_home.exists());

    fs::create_dir_all(host.home().join("config/fish/completions")).unwrap();
    let mut program = host.program(&binary());
    program.env("XDG_CONFIG_HOME", "config");
    let ran = run_as(program, &host.home(), &["refresh"]);
    assert_eq!(
        (ran.stdout, ran.stderr, ran.code),
        (
            lines(std::slice::from_ref(&under_home)),
            String::new(),
            Some(0)
        )
    );
    let relative = host.home().join("config/fish/completions");
    assert_eq!(fs::read_dir(relative).unwrap().count(), 0);
}

pub(super) fn fish_left_out(renamed: &Path) -> String {
    format!(
        "worklog: {}: fish's completions are not written, since the binary's file name is \
         not worklog\n",
        renamed.display()
    )
}

#[test]
fn refresh_under_another_file_name_writes_for_the_agents_and_no_completions() {
    let host = Host::set_up("desk").on_path().with_agents(&[".claude"]);
    let completions = host.fish();
    let renamed = host.root.join("worklog-0.3.0");
    host.copy_of_the_binary(&renamed);
    let run = |line: &[&str]| run_as(host.program(&renamed), &host.home(), line);
    let before = snapshot(&host);
    let ran = run(&["refresh"]);
    assert_eq!(
        (ran.stdout.as_str(), ran.stderr, ran.code),
        ("", fish_left_out(&renamed), Some(0))
    );
    assert_refused(
        &run(&["completions", "fish"]),
        1,
        &format!(
            "worklog: {}: the binary's file name must be worklog, or its \
             completions are registered for another command\n",
            renamed.display()
        ),
    );
    assert_eq!(snapshot(&host), before);

    fs::create_dir_all(host.skill_of(".claude").parent().unwrap()).unwrap();
    fs::write(host.skill_of(".claude"), "old").unwrap();
    let ran = run(&["refresh"]);
    assert_eq!(
        (ran.stdout, ran.stderr, ran.code),
        (
            lines(&[host.skill_of(".claude")]),
            fish_left_out(&renamed),
            Some(0)
        )
    );
    assert_ne!(fs::read_to_string(host.skill_of(".claude")).unwrap(), "old");
    let again = run(&["refresh", "--json"]);
    assert_eq!(
        one_value(&again.stdout),
        Some(serde_json::json!({"written": []}))
    );
    assert_eq!(
        (again.stderr, again.code),
        (fish_left_out(&renamed), Some(0))
    );
    assert!(!completions.exists());
}

#[test]
fn install_and_uninstall_leave_the_fish_completions_as_they_are() {
    let host = Host::new().on_path().with_agents(&[".claude"]);
    let completions = host.fish();
    let placed = host.placed(&[".claude"]);
    assert_eq!(host.ok(&["agents", "install"]), lines(&placed));
    assert!(!completions.exists());
    host.ok(&["agents", "uninstall"]);
    assert_eq!(
        host.ok(&init_line(&["--agents"])),
        format!("desk created\n{}", lines(&placed))
    );
    assert!(!completions.exists());

    assert_eq!(
        host.ok(&["refresh"]),
        lines(std::slice::from_ref(&completions))
    );
    let skills = host.skill_of(".claude").parent().unwrap().to_path_buf();
    assert_eq!(
        host.ok(&["agents", "uninstall"]),
        lines(&[skills, host.hooks_of(".claude")])
    );
    assert_eq!(fs::read_to_string(&completions).unwrap(), fish_line());
}

impl Host {
    fn asking(&self, mut program: Command, words: &[&str]) -> Ran {
        program.env("COMPLETE", "fish");
        run_as(program, &self.home(), words)
    }

    fn completing(&self, program: Command, words: &[&str]) -> Ran {
        self.asking(program, &[&["--", "worklog"], words].concat())
    }

    fn offered(&self, words: &[&str]) -> String {
        let ran = self.completing(self.found(), words);
        assert_eq!(ran.stderr, "", "{words:?}");
        assert_eq!(ran.code, Some(0), "{words:?}");
        ran.stdout
    }

    fn completed(&self, words: &[&str]) -> String {
        let offered = self.offered(words);
        let values = offered.split_inclusive('\n');
        values.filter(|line| !line.starts_with('-')).collect()
    }

    fn forked_by(&self, line: &[&str]) {
        let other = Host::new();
        copy_tree(&self.store(), &other.store());
        let store = other.store();
        other.ok(&["join", "desk", "--store", store.to_str().unwrap()]);
        self.ok(line);
        other.ok(line);
        copy_tree(&other.store(), &self.store());
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Source {
    Topics,
    Machines,
    Facts,
    Entries,
    Followups,
    Documents,
    Writable,
    Renamable,
    Movable,
    TopicsAndEntries,
    Forked,
    Ended,
    Drafts,
    Reasons,
    Triggers,
}

const SOURCED: [(&str, &[&str], Source); 41] = [
    (
        "new followup topics",
        &["new", "followup", "--topics", ""],
        Source::Topics,
    ),
    (
        "new followup touching",
        &["new", "followup", "--topics", "lantern", "--touching", ""],
        Source::Topics,
    ),
    (
        "new followup entry",
        &["new", "followup", "--topics", "lantern", "--entry", ""],
        Source::Entries,
    ),
    (
        "new followup about",
        &["new", "followup", "--topics", "lantern", "--about", ""],
        Source::Documents,
    ),
    (
        "new proposal topics",
        &["new", "proposal", "--topics", ""],
        Source::Topics,
    ),
    (
        "new proposal about",
        &["new", "proposal", "--topics", "lantern", "--about", ""],
        Source::Documents,
    ),
    ("checkout target", &["checkout", ""], Source::Writable),
    ("save target", &["save", ""], Source::Drafts),
    ("discard target", &["discard", ""], Source::Drafts),
    ("resolve target", &["resolve", ""], Source::Forked),
    ("rename target", &["rename", ""], Source::Renamable),
    ("move from", &["move", ""], Source::Topics),
    ("move to", &["move", "lantern", ""], Source::Topics),
    (
        "move targets",
        &["move", "lantern", "atlas", ""],
        Source::Movable,
    ),
    ("verify fact", &["verify", ""], Source::Facts),
    ("end target", &["end", ""], Source::Writable),
    ("end reason", &["end", "lantern", ""], Source::Reasons),
    (
        "end by",
        &["end", "lantern", "retired", "--by", ""],
        Source::Documents,
    ),
    ("reopen target", &["reopen", ""], Source::Ended),
    ("done followup", &["done", ""], Source::Followups),
    ("drop followup", &["drop", ""], Source::Followups),
    ("trigger followup", &["trigger", ""], Source::Followups),
    ("trigger when", &["trigger", "0a1b", ""], Source::Triggers),
    ("claim topic", &["claim", ""], Source::Topics),
    ("unclaim topic", &["unclaim", ""], Source::Topics),
    ("show targets", &["show", ""], Source::Documents),
    ("history target", &["history", ""], Source::Documents),
    ("diff target", &["diff", ""], Source::Drafts),
    ("log machine", &["log", "--machine", ""], Source::Machines),
    (
        "search topic",
        &["search", "relay", "--topic", ""],
        Source::Topics,
    ),
    ("activity topic", &["activity", ""], Source::Topics),
    ("dream unit", &["dream", "hygiene", ""], Source::Topics),
    (
        "usage machine",
        &["usage", "--machine", ""],
        Source::Machines,
    ),
    ("topics topic", &["topics", ""], Source::Topics),
    ("facts topic", &["facts", ""], Source::Topics),
    ("ideas topic", &["ideas", ""], Source::Topics),
    ("entries topic", &["entries", ""], Source::Topics),
    (
        "followups about",
        &["followups", ""],
        Source::TopicsAndEntries,
    ),
    ("proposals topic", &["proposals", ""], Source::Topics),
    ("where topic", &["where", ""], Source::Topics),
    (
        "where machine",
        &["where", "--machine", ""],
        Source::Machines,
    ),
];

const REASONS: &str = "retired\ttopic\nmerged\ttopic, entry\nfalse\tfact\nmoved\tfact\n\
                       superseded\tfact\nbuilt\tidea\nabandoned\tidea\nremoved\tentry, claim\n\
                       done\tfollowup\ndropped\tfollowup\naccepted\tproposal\nrejected\tproposal\n";

#[test]
fn each_argument_is_completed_from_the_list_its_command_takes_and_a_tab_writes_nothing() {
    let host = Host::stocked();
    let open = host.followup("Order a fuse");
    let wiring = host.entry("wiring");
    host.ok(&["end", "lantern/fuse", "false", "It blew"]);
    host.forked_by(&["verify", "lantern/relay"]);
    host.fact("fact", "lantern/cord");
    host.forked_by(&["end", "lantern/cord", "false", "It frayed"]);
    host.ok(&["new", "topic", "phone"]);

    let topics = "atlas\tA thing\ndesk\tA machine\nlantern\tA thing\n";
    let unforked = "lantern/dimmer\tPin four\n";
    let facts = format!("lantern/relay\tPin four\n{unforked}");
    let entries = format!("{wiring}\tPin four\n");
    let followups = format!("{open}\tOrder a fuse\n");
    let listed = |source: Source| match source {
        Source::Topics => topics.to_owned(),
        Source::Machines => "desk\tA machine\n".to_owned(),
        Source::Facts => unforked.to_owned(),
        Source::Entries => entries.clone(),
        Source::Followups => followups.clone(),
        Source::Documents => format!("{topics}{facts}{entries}{followups}"),
        Source::Writable => format!("{topics}{unforked}{entries}{followups}"),
        Source::Renamable => format!("{topics}{unforked}{entries}"),
        Source::Movable => format!("{unforked}{entries}{followups}"),
        Source::TopicsAndEntries => format!("{topics}{entries}"),
        Source::Forked => "lantern/cord\tPin four\nlantern/relay\tPin four\n".to_owned(),
        Source::Ended => "lantern/fuse\tPin four\n".to_owned(),
        Source::Drafts => "phone\ttopic\n".to_owned(),
        Source::Reasons => REASONS.to_owned(),
        Source::Triggers => "touching\tthen a topic\n".to_owned(),
    };
    let mut sources: Vec<Source> = SOURCED.iter().map(|(_, _, source)| *source).collect();
    sources.sort_unstable();
    sources.dedup();
    assert_eq!(sources.len(), 15);
    let mut lists: Vec<String> = sources.iter().map(|source| listed(*source)).collect();
    lists.sort();
    lists.dedup();
    assert_eq!(lists.len(), 15, "two lists read the same on this host");

    let before = snapshot(&host);
    for (argument, words, source) in SOURCED {
        assert_eq!(host.completed(words), listed(source), "{argument}");
    }
    assert_eq!(snapshot(&host), before);
    assert_eq!(host.usage_files(), [""; 0]);
}

#[test]
fn show_and_history_offer_an_ended_document_where_no_live_one_matches_what_was_typed() {
    let host = Host::stocked();
    host.ok(&["end", "lantern/fuse", "false", "It blew"]);
    host.fact("fact", "lantern/fuselink");

    let commands = ["show", "history"];
    for command in commands {
        assert!(
            !host.completed(&[command, ""]).contains("lantern/fuse\t"),
            "{command}"
        );
        assert_eq!(
            host.completed(&[command, "lantern/fuse"]),
            "lantern/fuselink\tPin four\n",
            "{command}"
        );
    }
    host.ok(&["end", "lantern/fuselink", "false", "It blew"]);
    for command in commands {
        assert_eq!(
            host.completed(&[command, "lantern/fuse"]),
            "lantern/fuse\tPin four\nlantern/fuselink\tPin four\n",
            "{command}"
        );
    }
    let ordered = host.followup("Order a fuse");
    host.ok(&["done", &ordered]);
    assert_eq!(host.completed(&["show", &ordered]), "");
}

#[test]
fn a_checkout_prints_its_path_and_shows_the_draft_on_stderr() {
    let host = Host::stocked();
    let ran = host.run(&["checkout", "lantern"]);
    assert_eq!(ran.code, Some(0), "{}", ran.stderr);
    let path = ran.stdout.strip_suffix('\n').expect("one line");
    let text = fs::read_to_string(path).expect("the draft");
    assert!(text.contains("summary = "), "{text}");
    assert_eq!(ran.stderr, format!("worklog: the draft holds:\n{text}"));
}

#[test]
fn a_draft_that_does_not_read_is_counted_listed_and_discarded() {
    let host = Host::stocked();
    let path = host.drafted(&["checkout", "lantern"], &[]);
    fs::write(path, "name: lantern\n").unwrap();

    assert!(host.ok(&["context"]).contains("1 draft left open"));
    host.ok(&["new", "topic", "phone"]);
    let listed = host.ok(&["drafts"]);
    assert!(listed.contains("does not read"), "{listed}");
    assert!(listed.contains("no opening fence"), "{listed}");
    host.ok(&["discard", &host.id("lantern")]);
    assert!(!host.ok(&["drafts"]).contains("does not read"));
}

#[test]
fn a_shell_completes_a_prefix_a_comma_list_and_directories_but_never_files() {
    let host = Host::stocked();
    fs::write(host.home().join("projects.txt"), "").unwrap();
    let before = snapshot(&host);

    assert_eq!(host.completed(&["facts", "la"]), "lantern\tA thing\n");
    assert_eq!(
        host.completed(&["new", "followup", "--topics", "atlas,la"]),
        "atlas,lantern\tA thing\n"
    );
    assert!(!host.completed(&["show", ""]).contains("projects"));
    assert_eq!(host.completed(&["context", "pro"]), "projects/\n");
    assert_eq!(host.completed(&["claim", "lantern", "pro"]), "projects/\n");
    for words in [
        &["search", "pro"][..],
        &["new", "topic", "pro"],
        &["rename", "lantern", "pro"],
    ] {
        assert_eq!(host.completed(words), "", "{words:?}");
    }
    assert_eq!(host.completed(&["completions", ""]), "fish\nbash\nzsh\n");

    let flags = |words: &[&str]| -> Vec<String> {
        let offered = host.offered(words);
        let flag = |line: &str| line.split('\t').next().unwrap_or_default().to_owned();
        offered.lines().map(flag).collect()
    };
    assert_eq!(flags(&["serve", "--"]), ["--bind", "--host", "--help"]);
    assert_eq!(flags(&["completions", "--"]), ["--help"]);
    assert_eq!(flags(&["forks", "--"]), ["--json", "--help"]);
    assert_eq!(snapshot(&host), before);
}

#[test]
fn a_forked_document_and_one_with_a_file_that_does_not_read_are_each_offered_once() {
    let host = Host::stocked();
    host.forked_by(&["verify", "lantern/relay"]);
    assert_eq!(host.ok(&["forks"]).lines().count(), 3);
    host.ok(&["rename", "lantern/fuse", "breaker"]);
    let listed = host.ok(&["history", "lantern/breaker"]);
    let first = listed.lines().nth(1).expect("two versions")[..12].to_owned();
    host.settled();
    host.damaged(&first);
    let whole = host.ok(&["history", "atlas"]);
    host.damaged(&whole[..12]);

    let before = snapshot(&host);
    assert_eq!(
        host.completed(&["show", ""]),
        "desk\tA machine\nlantern\tA thing\n\
         lantern/breaker\tPin four\nlantern/relay\tPin four\nlantern/dimmer\tPin four\n"
    );
    assert_eq!(
        host.completed(&["facts", ""]),
        "desk\tA machine\nlantern\tA thing\n"
    );
    assert_eq!(
        host.completed(&["resolve", ""]),
        "lantern/relay\tPin four\n"
    );
    assert_eq!(snapshot(&host), before);
}

#[test]
fn a_shell_asking_on_a_host_with_no_store_is_offered_nothing_and_told_nothing() {
    let host = Host::new();
    let before = snapshot(&host);
    assert_eq!(host.completed(&["facts", ""]), "");
    assert_eq!(host.completed(&["show", ""]), "");
    assert_eq!(host.completed(&["reopen", ""]), "");
    assert_eq!(host.completed(&["resolve", ""]), "");
    assert_eq!(snapshot(&host), before);
    let stocked = Host::stocked();
    fs::remove_dir_all(stocked.store()).unwrap();
    assert_eq!(stocked.completed(&["facts", ""]), "");
    fs::write(stocked.root.join("next/config.toml"), "store = 4\n").unwrap();
    let before = snapshot(&stocked);
    assert_eq!(stocked.completed(&["save", ""]), "");
    assert_eq!(snapshot(&stocked), before);
}

#[test]
fn a_shell_asking_for_candidates_is_no_run_the_usage_log_holds() {
    let host = Host::stocked();
    let asked = host.completing(host.found(), &["facts", "la"]);
    assert_eq!(
        (asked.stdout.as_str(), asked.stderr.as_str(), asked.code),
        ("lantern\tA thing\n", "", Some(0))
    );
    let script = host.asking(host.found(), &[]);
    assert_eq!((script.stderr.as_str(), script.code), ("", Some(0)));
    assert!(script.stdout.contains("worklog"), "{}", script.stdout);
    host.used_ok(&["completions", "fish"]);
    assert_eq!(host.usage_files(), [""; 0]);

    let listed = host.used_ok(&["topics"]);
    for unset in ["", "0"] {
        let mut program = host.found();
        program.env("COMPLETE", unset);
        let ran = run_as(program, &host.home(), &["topics"]);
        assert_eq!(
            (ran.stdout.as_str(), ran.stderr.as_str(), ran.code),
            (listed.as_str(), "", Some(0)),
            "{unset:?}"
        );
    }
    assert_eq!(commands(&host.logged()).len(), 3);
}

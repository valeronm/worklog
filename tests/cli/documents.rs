use super::*;

#[test]
fn a_draft_is_opened_listed_stored_and_discarded() {
    let host = Host::set_up("desk");
    let draft = host.drafted(
        &["new", "topic", "lantern"],
        &[("summary = \"\"", "summary = \"A lamp\"")],
    );
    assert_eq!(
        host.ok(&["drafts"]),
        format!("lantern  no session  just now  {}\n", draft.display())
    );
    assert_stored(&host.ok(&["save", "lantern"]), "lantern");
    assert_eq!(host.ok(&["drafts"]), "");
    assert!(!draft.exists());

    let reopened = host.drafted(&["checkout", "lantern"], &[]);
    assert_eq!(reopened, draft);
    assert_eq!(host.ok(&["discard", "lantern"]), "");
    assert_eq!(host.ok(&["drafts"]), "");
}

#[test]
fn a_listed_draft_is_this_session_s_only_in_the_session_that_opened_it() {
    let host = Host::set_up("desk");
    let (agent, variable) = SESSIONS[0];
    let in_session = |args: &[&str]| {
        let mut program = host.program(&binary());
        program.env(variable, "7f3a91c0-55e2");
        let ran = run_as(program, &host.home(), args);
        assert_eq!((ran.stderr.as_str(), ran.code), ("", Some(0)), "{args:?}");
        ran.stdout
    };
    let opened = in_session(&["new", "topic", "lantern"]);
    let path = opened.strip_suffix('\n').expect("one line");
    assert_eq!(
        in_session(&["drafts"]),
        format!("lantern  this session  just now  {path}\n")
    );
    assert_eq!(
        host.ok(&["drafts"]),
        format!("lantern  {agent} 7f3a91c0  just now  {path}\n")
    );
    let listed = host.json(&["drafts"]);
    let expected =
        serde_json::json!({"type": "other_session", "agent": agent, "session": "7f3a91c0-55e2"});
    assert_eq!(listed[0]["opener"], expected, "{listed}");
}

#[test]
fn each_kind_of_new_document_is_stored_from_its_draft() {
    let host = Host::set_up("desk");
    host.topic("lantern");
    let summary = ("summary = \"\"", "summary = \"Pin four\"");
    let confirmed = ("confirmed = ", "confirmed = 2026-01-05 # ");

    host.drafted(&["new", "fact", "lantern/relay"], &[summary, confirmed]);
    assert_stored(&host.ok(&["save", "lantern/relay"]), "lantern/relay");
    host.drafted(&["new", "idea", "lantern/dimmer"], &[summary, confirmed]);
    assert_stored(&host.ok(&["save", "lantern/dimmer"]), "lantern/dimmer");
    let entry = ["new", "entry", "wiring", "--date", "2026-10-09"];
    host.drafted(
        &entry,
        &[summary, ("topics = []", "topics = [\"lantern\"]")],
    );
    assert_stored(
        &host.ok(&["save", "2026-10-09-wiring"]),
        "2026-10-09-wiring",
    );
    let open = host.drafted(
        &[
            "new",
            "followup",
            "--topics",
            "lantern",
            "--touching",
            "lantern",
        ],
        &[summary],
    );
    let id = open.file_stem().unwrap().to_str().unwrap();
    assert_stored(&host.ok(&["save", id]), &id[..8]);

    assert_eq!(
        host.ok(&["facts", "lantern"]),
        format!(
            "2026-01-05  {}",
            host.row("lantern/relay", "lantern/relay  Pin four")
        )
    );
    assert_eq!(
        host.ok(&["ideas"]),
        format!(
            "2026-01-05  {}",
            host.row("lantern/dimmer", "lantern/dimmer  Pin four")
        )
    );
    assert_eq!(
        host.ok(&["entries"]),
        format!(
            "2026-10-09  {}",
            host.row("2026-10-09-wiring", "2026-10-09-wiring  Pin four")
        )
    );
    assert_eq!(
        host.ok(&["followups"]),
        format!("touching lantern  {}  Pin four\n", &id[..8])
    );
}

#[test]
fn a_document_is_renamed_moved_verified_ended_and_reopened() {
    let host = Host::set_up("desk");
    host.topic("lantern");
    host.topic("atlas");
    host.drafted(
        &["new", "fact", "lantern/relay"],
        &[
            ("summary = \"\"", "summary = \"Pin four\""),
            ("confirmed = ", "confirmed = 2026-01-05 # "),
        ],
    );
    host.ok(&["save", "lantern/relay"]);
    host.drafted(
        &["new", "fact", "lantern/fuse"],
        &[("summary = \"\"", "summary = \"Two amps\"")],
    );
    host.ok(&["save", "lantern/fuse"]);

    assert_stored(&host.ok(&["verify", "lantern/relay"]), "lantern/relay");
    assert_stored(
        &host.ok(&["rename", "lantern/relay", "relay-pin"]),
        "lantern/relay-pin",
    );
    let moved = host.ok(&["move", "lantern", "atlas", "lantern/relay", "lantern/fuse"]);
    let lines: Vec<&str> = moved.split_inclusive('\n').collect();
    assert_eq!(lines.len(), 2, "{moved}");
    assert_stored(lines[0], "atlas/relay-pin");
    assert_stored(lines[1], "atlas/fuse");

    let ended = host.ok(&[
        "end",
        "atlas/fuse",
        "superseded",
        "The relay holds it",
        "--by",
        "atlas/relay-pin",
    ]);
    assert_stored(&ended, "atlas/fuse");
    let relay = host.row("atlas/relay-pin", "atlas/relay-pin  Pin four");
    assert_eq!(undated(&host.ok(&["facts"])), relay);
    assert_stored(&host.ok(&["reopen", "atlas/fuse"]), "atlas/fuse");
    assert_eq!(
        undated(&host.ok(&["facts"])),
        host.row("atlas/fuse", "atlas/fuse  Two amps") + &relay
    );
}

#[test]
fn a_followup_is_stored_at_once_triggered_done_and_dropped() {
    let host = Host::set_up("desk");
    host.topic("lantern");
    let first = host.followup("Check the driver");
    let second = host.followup("Order a fuse");

    assert_stored(
        &host.ok(&["trigger", &first, "2026-11-01", "The part arrives"]),
        &first,
    );
    assert_stored(
        &host.ok(&["trigger", &second, "touching", "lantern"]),
        &second,
    );
    assert_stored(&host.ok(&["done", &first, "Driver holds"]), &first);
    assert_stored(&host.ok(&["drop", &second, "No longer wanted"]), &second);
    assert_eq!(host.ok(&["followups"]), "");

    let dated = host.ok(&[
        "new",
        "followup",
        "--topics",
        "lantern",
        "--summary",
        "Look at the lens",
        "--look-again",
        "2999-11-01",
        "--why",
        "The lens ships",
    ]);
    let (id, _) = halves(&dated);
    assert_eq!(
        host.ok(&["followups", "lantern"]),
        format!("by 2999-11-01  {id}  Look at the lens\n")
    );
}

#[test]
fn a_proposal_is_stored_at_once_listed_and_ended_without_a_note() {
    let host = Host::set_up("desk");
    host.topic("lantern");
    let stored = host.ok(&[
        "new",
        "proposal",
        "--topics",
        "lantern",
        "--job",
        "hygiene",
        "--summary",
        "End the relay fact",
    ]);
    let (id, _) = halves(&stored);
    let listed = host.ok(&["proposals"]);
    assert!(listed.starts_with("hygiene  "), "{listed}");
    assert_eq!(listed.lines().count(), 1, "{listed}");

    assert_stored(&host.ok(&["end", id, "accepted"]), id);
    assert_eq!(host.ok(&["proposals"]), "");
}

#[test]
fn a_followup_stored_at_once_takes_a_body_only_beside_a_summary() {
    let host = Host::set_up("desk");
    host.topic("lantern");
    let id = host.followup_with(
        "Check the driver",
        &["--body", "It runs hot; see [[lantern]]."],
    );
    let shown = host.ok(&["show", &id]);
    assert!(
        shown.ends_with("+++\n\nIt runs hot; see [[lantern]].\n"),
        "{shown}"
    );

    let bare = host.run(&[
        "new",
        "followup",
        "--topics",
        "lantern",
        "--body",
        "The rest.",
    ]);
    assert_eq!(bare.stdout, "");
    assert_eq!(bare.code, Some(2), "{}", bare.stderr);
}

#[test]
fn a_followup_draft_notes_the_id_it_is_saved_by() {
    let host = Host::set_up("desk");
    host.topic("lantern");
    let line = ["new", "followup", "--topics", "lantern"];
    let ran = host.run(&[&line[..], &["--touching", "lantern"]].concat());
    assert_eq!(ran.code, Some(0), "{}", ran.stderr);
    let id = (ran.stderr.strip_prefix("worklog: the draft is saved by "))
        .and_then(|rest| rest.strip_suffix('\n'))
        .unwrap_or_else(|| panic!("a note of the id: {:?}", ran.stderr));
    assert!(is_hex(id, 8), "{id}");
    let path = ran.stdout.strip_suffix('\n').expect("one line");
    let text = fs::read_to_string(path).expect("the draft");
    fs::write(path, text.replacen(SUMMARY.0, SUMMARY.1, 1)).unwrap();
    assert_stored(&host.ok(&["save", id]), id);
}

#[test]
fn a_followup_stored_at_once_reads_its_body_from_a_file_or_the_input() {
    let host = Host::set_up("desk");
    host.topic("lantern");
    let plan = "1. Fit the lens.\n2. Wire the relay; see [[lantern]].\n";
    let typed = host.followup_with("Check the driver", &["--body", plan]);
    let body = host.ok(&["show", &typed, "--body"]);
    assert!(body.contains("2. Wire the relay"), "{body}");

    fs::write(host.home().join("plan.md"), plan).unwrap();
    let filed = host.followup_with("Check the lens", &["--body-file", "plan.md"]);
    assert_eq!(host.ok(&["show", &filed, "--body"]), body);

    let line = [
        "new",
        "followup",
        "--topics",
        "lantern",
        "--touching",
        "lantern",
        "--summary",
    ];
    let piped = [&line[..], &["Check the wick", "--body-file", "-"]].concat();
    let ran = fed(host.program(&binary()), &host.home(), &piped, plan);
    assert_eq!((ran.stderr.as_str(), ran.code), ("", Some(0)));
    let (id, _) = halves(&ran.stdout);
    assert_eq!(host.ok(&["show", id, "--body"]), body);

    let open = host.ok(&["followups", "lantern"]);
    let missing = [&line[..], &["Check the fuse", "--body-file", "missing.md"]].concat();
    let ran = host.run(&missing);
    assert_eq!((ran.stdout.as_str(), ran.code), ("", Some(1)));
    assert!(ran.stderr.contains("missing.md"), "{}", ran.stderr);
    assert_eq!(host.ok(&["followups", "lantern"]), open);
}

#[test]
fn a_followup_whose_summary_is_past_the_limit_is_refused_and_kept_as_a_draft() {
    let host = Host::set_up("desk");
    host.topic("lantern");
    let long = format!("{}bc", "a".repeat(100));
    let line = ["new", "followup", "--topics", "lantern"];
    let rest = ["--touching", "lantern", "--summary", &long];
    let ran = host.run(&[&line[..], &rest, &["--body", "Fit the lens."]].concat());
    assert_eq!(ran.code, Some(1), "{}", ran.stderr);
    let path = ran.stdout.strip_suffix('\n').expect("one line");
    let id = Path::new(path).file_stem().unwrap().to_str().unwrap();
    assert_eq!(
        ran.stderr,
        format!(
            "worklog: the draft is saved by {}\n\
             worklog: new followup: `summary` is 102 characters long; at most 100 are stored, \
             and `bc` is past them; nothing is stored, and a draft holds what was given\n",
            &id[..8]
        )
    );
    assert_eq!(host.ok(&["followups"]), "");

    let text = fs::read_to_string(path).expect("the draft");
    fs::write(path, text.replacen(&long, "Check the lens", 1)).unwrap();
    assert_stored(&host.ok(&["save", id]), &id[..8]);
    assert_eq!(host.ok(&["show", id, "--body"]), "\nFit the lens.\n");

    let drafted = host.run(&[&line[..], &rest, &["--json"]].concat());
    assert_eq!(drafted.code, Some(1), "{}", drafted.stderr);
    assert!(one_value(&drafted.stdout).is_some(), "{}", drafted.stdout);
    assert!(
        drafted
            .stderr
            .starts_with("worklog: new followup: `summary` is 102")
    );
}

#[test]
fn a_store_that_is_gone_is_refused_and_not_read_as_empty() {
    let host = Host::set_up("desk");
    let moved = host.root.join("moved");
    fs::rename(host.store(), &moved).unwrap();
    let gone = format!(
        "worklog: {}: this machine's store is not a directory; {} names it\n",
        host.store().display(),
        host.root.join("next/config.toml").display()
    );
    let elsewhere = host.root.join("elsewhere");
    let chosen = elsewhere.to_str().unwrap();
    for args in [
        &["topics"][..],
        &["new", "topic", "lantern"],
        &["context"],
        &["init", "desk", "--store", chosen],
        &["join", "desk", "--store", chosen],
    ] {
        assert_refused(&host.run(args), 1, &gone);
    }
    assert!(!host.store().exists());
    assert!(!elsewhere.exists());

    fs::rename(&moved, host.store()).unwrap();
    assert_eq!(host.ok(&["topics"]), host.row("desk", "desk  A machine"));
}

#[test]
fn a_fork_is_resolved_through_a_draft() {
    let desk = Host::set_up("desk");
    desk.topic("lantern");
    let phone = Host::new();
    copy_tree(&desk.store(), &phone.store());
    assert_eq!(
        phone.ok(&["join", "desk", "--store", phone.store().to_str().unwrap()]),
        "desk joined\n"
    );

    desk.ok(&["rename", "lantern", "lamp"]);
    phone.ok(&["rename", "lantern", "torch"]);
    copy_tree(&phone.store(), &desk.store());
    let id = desk.id("lamp");
    let forked = desk.ok(&["forks"]);
    let lines: Vec<&str> = forked.lines().collect();
    assert_eq!(lines.len(), 3, "{forked}");
    let shown = lines[0]
        .strip_prefix(&format!("{id}  "))
        .and_then(|rest| rest.strip_suffix("  A thing  forked"))
        .unwrap_or_else(|| panic!("one forked topic: {forked:?}"));
    assert!(["lamp", "torch"].contains(&shown), "{shown}");
    for head in &lines[1..] {
        let fields: Vec<&str> = head.split("  ").collect();
        assert_eq!(fields.len(), 5, "{head:?}");
        assert_eq!((fields[0], fields[1], fields[4]), ("", "", "desk"));
        assert!(is_hex(fields[2], 12), "{head:?}");
    }

    let both = desk.run(&["show", "lamp"]);
    assert_eq!(
        both.stderr,
        format!("worklog: {shown}: forked: resolve it\n")
    );
    assert_eq!(both.stdout.matches("==== ").count(), 2, "{}", both.stdout);
    assert!(both.stdout.contains("name = \"lamp\""), "{}", both.stdout);
    assert!(both.stdout.contains("name = \"torch\""), "{}", both.stdout);
    assert_eq!(both.code, Some(0));

    desk.drafted(&["resolve", "lamp"], &[]);
    assert_stored(&desk.ok(&["save", "torch"]), shown);
    assert_eq!(desk.ok(&["forks"]), "");
    assert_eq!(
        desk.ok(&["topics"]),
        desk.row("desk", "desk  A machine") + &format!("{id}  {shown}  A thing\n")
    );
    assert!(!desk.ok(&["show", "lamp"]).contains("===="));
}

#[test]
fn show_prints_a_body_alone_when_asked() {
    let host = Host::stocked();
    host.drafted(
        &["checkout", "lantern/fuse"],
        &[("**Why:** ", "**Why:** It blew, see [[lantern/relay]].")],
    );
    host.ok(&["save", "lantern/fuse"]);

    let body = host.ok(&["show", "lantern/fuse", "--body"]);
    assert!(body.contains("**Why:** It blew, see"), "{body}");
    assert!(!body.contains("+++"), "{body}");
    let shown = host.json(&["show", "lantern/fuse"]);
    assert_eq!(shown["heads"][0]["body"], body.as_str(), "{shown}");

    assert!(
        host.ok(&["show", "lantern/relay"])
            .contains("==== linked from")
    );
    assert!(
        !host
            .ok(&["show", "lantern/relay", "--body"])
            .contains("====")
    );
    let asked_twice = host.run(&["show", "lantern", "--body", "--json"]);
    assert_eq!(asked_twice.code, Some(2), "{}", asked_twice.stderr);

    host.ok(&["end", "lantern/fuse", "false", "It never held."]);
    let ended = host.run(&["show", "lantern/fuse", "--body"]);
    assert_eq!(ended.stdout, body);
    assert_eq!(ended.stderr, "worklog: lantern/fuse: ended false\n");
    assert_eq!(ended.code, Some(0));
}

#[test]
fn an_ending_notes_the_live_documents_that_link_what_it_ended() {
    let host = Host::stocked();
    host.drafted(
        &["checkout", "lantern/relay"],
        &[("**Why:** ", "**Why:** It feeds [[lantern/fuse]].")],
    );
    host.ok(&["save", "lantern/relay"]);
    host.drafted(
        &["new", "entry", "wiring", "--date", "2026-10-09"],
        &[
            SUMMARY,
            ("topics = []", "topics = [\"lantern\"]"),
            ("## What\n", "## What\n\nFitted [[lantern/fuse]].\n"),
        ],
    );
    host.ok(&["save", "2026-10-09-wiring"]);
    let ordered = host.followup_with("Order a fuse", &["--about", "lantern/fuse"]);

    let ended = host.run(&["end", "lantern/fuse", "false", "It blew"]);
    assert_stored(&ended.stdout, "lantern/fuse");
    assert_eq!(ended.code, Some(0));
    let (head, rows) = ended.stderr.split_once('\n').expect("several lines");
    assert_eq!(head, "worklog: lantern/fuse is still linked from:");
    let mut rows: Vec<&str> = rows.lines().collect();
    rows.sort_unstable();
    let relay = host.row("lantern/relay", "lantern/relay  Pin four  link");
    let followup = format!("{ordered}  Order a fuse  about");
    let mut linking = [relay.trim_end(), followup.as_str()];
    linking.sort_unstable();
    assert_eq!(rows, linking);

    let done = host.run(&["done", &ordered, "It arrived"]);
    assert_stored(&done.stdout, &ordered);
    assert_eq!(done.stderr, "");
}

#[test]
fn a_save_notes_each_new_link_that_is_stale_and_stores_the_version() {
    let host = Host::stocked();
    host.drafted(
        &["checkout", "lantern/fuse"],
        &[(
            "**Why:** ",
            "**Why:** See [[lantern/relay]] and [[lantern/spare]].",
        )],
    );
    let saved = host.run(&["save", "lantern/fuse"]);
    assert_stored(&saved.stdout, "lantern/fuse");
    assert_eq!(
        saved.stderr,
        "worklog: lantern/fuse: link lantern/spare: resolves to nothing\n"
    );
    assert_eq!(saved.code, Some(0));

    host.drafted(
        &["checkout", "lantern/fuse"],
        &[("**How to apply:** ", "**How to apply:** Swap it.")],
    );
    assert_stored(&host.ok(&["save", "lantern/fuse"]), "lantern/fuse");

    let ended = host.run(&["end", "lantern/relay", "false", "It never held."]);
    assert_eq!(ended.code, Some(0), "{}", ended.stderr);
    host.drafted(
        &["checkout", "lantern/dimmer"],
        &[("**Why:** ", "**Why:** After [[lantern/relay]].")],
    );
    let saved = host.json(&["save", "lantern/dimmer"]);
    let stale = &saved["stale_links"];
    assert_eq!(stale[0]["text"], "lantern/relay", "{saved}");
    assert_eq!(stale[0]["target"]["ended"], "false", "{saved}");
    assert_eq!(stale[0]["what"], "is ended", "{saved}");

    let stored = host.run(&[
        "new",
        "followup",
        "--topics",
        "lantern",
        "--touching",
        "lantern",
        "--summary",
        "Check the driver",
        "--body",
        "See [[atlas/spare]].",
    ]);
    assert_eq!(stored.code, Some(0), "{}", stored.stderr);
    let (id, _) = halves(&stored.stdout);
    assert_eq!(
        stored.stderr,
        format!("worklog: {id}: link atlas/spare: resolves to nothing\n")
    );
}

#[test]
fn a_refusal_is_on_stderr_alone_with_exit_one() {
    let host = Host::set_up("desk");
    assert_refused(
        &host.run(&["save", "lantern"]),
        1,
        "worklog: lantern: no draft\n",
    );
    assert_refused(
        &host.run(&["show", "lantern"]),
        1,
        "worklog: lantern: names no document\n",
    );
}

#[test]
fn a_usage_error_exits_two() {
    let host = Host::set_up("desk");
    let named = host.run(&["new", "topic", "Not_A_Name"]);
    assert_eq!(named.stdout, "");
    assert!(named.stderr.starts_with("worklog: "), "{}", named.stderr);
    assert_eq!(named.code, Some(2));

    for args in [
        &["new", "entry", "wiring", "--date", "tomorrow"][..],
        &["polish"],
        &["rename", "desk"],
        &["entries", "-n", "many"],
        &[],
    ] {
        let ran = host.run(args);
        assert_eq!(ran.stdout, "", "{args:?}");
        assert_ne!(ran.stderr, "", "{args:?}");
        assert_eq!(ran.code, Some(2), "{args:?}");
    }
}

#[test]
fn a_bad_trigger_date_is_a_usage_error() {
    let host = Host::set_up("desk");
    host.topic("lantern");
    let id = host.followup("Check the driver");
    let ran = host.run(&["trigger", &id, "someday", "The part arrives"]);
    assert_refused(&ran, 2, "worklog: `someday` is not a date (YYYY-MM-DD)\n");
}

#[test]
fn help_and_the_version_go_to_stdout_with_exit_zero() {
    let host = Host::new();
    let help = host.ok(&["--help"]);
    assert!(help.contains("Usage: worklog"), "{help}");
    for command in ["init", "new", "checkout", "trigger", "context", "check"] {
        assert!(
            help.contains(&format!("\n  {command} ")),
            "{command}: {help}"
        );
    }
    assert!(host.ok(&["--version"]).starts_with("worklog "));
    assert!(host.ok(&["new", "--help"]).contains("followup"));
}

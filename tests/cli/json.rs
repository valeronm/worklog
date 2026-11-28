use super::*;

#[test]
fn json_is_accepted_on_either_side_of_the_command() {
    let host = Host::set_up("desk");
    assert_eq!(host.run(&["--json", "topics"]).code, Some(0));
    assert_eq!(host.run(&["topics", "--json"]).code, Some(0));

    let before = host.ok(&["--json", "topics"]);
    assert_eq!(host.ok(&["topics", "--json"]), before);
    let listed = one_value(&before).unwrap_or_else(|| panic!("one value: {before:?}"));
    assert_eq!(listed[0]["row"]["label"], "desk", "{before}");
    assert_eq!(listed.as_array().map(Vec::len), Some(1), "{before}");
    assert_ne!(host.ok(&["topics"]), before);
}

#[test]
fn a_command_that_opens_lists_or_drops_a_draft_prints_one_json_value() {
    let host = Host::new();
    let store = host.store();
    let bound = host.json(&[
        "init",
        "desk",
        "--store",
        store.to_str().unwrap(),
        "--summary",
        "A machine",
    ]);
    assert_eq!(bound["label"], "desk", "{bound}");
    assert_eq!(bound["created"], true, "{bound}");
    assert_eq!(bound["written"], serde_json::json!([]), "{bound}");
    assert!(is_hex(bound["document"].as_str().unwrap(), 32), "{bound}");

    let opened = host.json(&["new", "topic", "lantern"]);
    let keys: Vec<&String> = opened.as_object().expect("an object").keys().collect();
    assert_eq!(keys, ["document", "path"], "{opened}");
    fill(&opened, &[SUMMARY]);
    let drafts = host.json(&["drafts"]);
    assert_eq!(drafts[0]["path"], opened["path"], "{drafts}");
    assert_eq!(drafts[0]["label"], "lantern", "{drafts}");
    assert!(host.json(&["diff", "lantern"])["after"].is_string());
    let saved = host.json(&["save", "lantern"]);
    assert_written(&saved, "lantern");
    assert_eq!(saved["document"], opened["document"]);
    assert_eq!(host.json(&["drafts"]), Value::Array(Vec::new()));

    let checked_out = host.json(&["checkout", "lantern"]);
    let mut expected = opened.clone();
    expected["text"] = fs::read_to_string(opened["path"].as_str().unwrap())
        .unwrap()
        .into();
    assert_eq!(checked_out, expected);
    assert_eq!(host.json(&["discard", "lantern"]), Value::Null);

    fill(&host.json(&["new", "fact", "lantern/relay"]), &[SUMMARY]);
    assert_written(&host.json(&["save", "lantern/relay"]), "lantern/relay");
    fill(&host.json(&["new", "idea", "lantern/dimmer"]), &[SUMMARY]);
    assert_written(&host.json(&["save", "lantern/dimmer"]), "lantern/dimmer");
    let entry = host.json(&["new", "entry", "wiring", "--date", "2026-10-09"]);
    fill(
        &entry,
        &[SUMMARY, ("topics = []", "topics = [\"lantern\"]")],
    );
    assert_written(
        &host.json(&["save", "2026-10-09-wiring"]),
        "2026-10-09-wiring",
    );

    let drafted = host.json(&[
        "new",
        "followup",
        "--topics",
        "lantern",
        "--touching",
        "lantern",
    ]);
    let keys: Vec<&String> = drafted.as_object().expect("an object").keys().collect();
    assert_eq!(keys, ["document", "path"], "{drafted}");
    fill(&drafted, &[SUMMARY]);
    let id = &drafted["document"].as_str().unwrap()[..8];
    assert_written(&host.json(&["save", id]), id);
    let stored = host.json(&[
        "new",
        "followup",
        "--topics",
        "lantern",
        "--summary",
        "Check the driver",
        "--touching",
        "lantern",
    ]);
    let label = stored["label"].as_str().expect("a label").to_owned();
    assert!(is_hex(&label, 8), "{stored}");
    assert_written(&stored, &label);
}

#[test]
fn a_move_run_again_leaves_and_notes_what_is_already_under_the_topic() {
    let host = Host::stocked();
    let line = ["move", "lantern", "atlas", "lantern/relay", "lantern/fuse"];
    assert_stored(&host.ok(&line[..4]), "atlas/relay");

    let again = host.run(&line);
    assert_eq!(again.code, Some(0), "{}", again.stderr);
    assert_stored(&again.stdout, "atlas/fuse");
    assert_eq!(again.stderr, "worklog: already under atlas: atlas/relay\n");

    let third = host.json(&line);
    assert_eq!(third["moved"].as_array().map(Vec::len), Some(0), "{third}");
    let already: Vec<&str> = (third["already"].as_array().expect("a list").iter())
        .map(|document| document["label"].as_str().expect("a label"))
        .collect();
    assert_eq!(already, ["atlas/relay", "atlas/fuse"]);
}

#[test]
fn a_command_that_changes_a_document_prints_its_stored_version_as_json() {
    let host = Host::stocked();
    let (first, second) = (host.followup("Check the driver"), host.followup("s"));

    assert_written(&host.json(&["verify", "lantern/relay"]), "lantern/relay");
    assert_written(
        &host.json(&["rename", "lantern/relay", "relay-pin"]),
        "lantern/relay-pin",
    );
    let moved = host.json(&[
        "move",
        "lantern",
        "atlas",
        "lantern/relay-pin",
        "lantern/fuse",
    ]);
    assert_eq!(moved["moved"].as_array().map(Vec::len), Some(2), "{moved}");
    assert_written(&moved["moved"][0], "atlas/relay-pin");
    assert_written(&moved["moved"][1], "atlas/fuse");
    assert_ended(
        &host.json(&["end", "atlas/fuse", "false", "It was three amps"]),
        "atlas/fuse",
    );
    assert_written(&host.json(&["reopen", "atlas/fuse"]), "atlas/fuse");
    assert_written(
        &host.json(&["trigger", &first, "2026-11-01", "The part arrives"]),
        &first,
    );
    assert_written(
        &host.json(&["trigger", &second, "touching", "lantern"]),
        &second,
    );
    assert_ended(&host.json(&["done", &first]), &first);
    assert_ended(&host.json(&["drop", &second, "No longer wanted"]), &second);

    let project = host.home().join("projects/lantern");
    let claim = "lantern at ~/projects/lantern";
    assert_written(&host.json_in(&project, &["claim", "lantern"]), claim);
    assert_written(&host.json_in(&project, &["unclaim", "lantern"]), claim);
    let anywhere = host.json(&["claim", "lantern", "--anywhere"]);
    assert_written(&anywhere, "lantern anywhere");
}

#[test]
fn a_command_that_reads_the_store_prints_one_json_value() {
    let host = Host::stocked();
    let followup = host.followup("Check the driver");
    let project = host.home().join("projects/lantern");
    host.ok_in(&project, &["claim", "lantern"]);

    let placed = host.json(&["where"]);
    assert_eq!(placed[0]["directory"], "~/projects/lantern", "{placed}");
    assert_eq!(host.json(&["where", "atlas"]), Value::Array(Vec::new()));
    let context = host.json_in(&project, &["context"]);
    assert_eq!(context["topics"][0]["via"]["type"], "claim", "{context}");
    assert_eq!(context["topics"][1]["via"]["type"], "machine", "{context}");

    let shown = host.json(&["show", "lantern"]);
    assert_eq!(shown["type"], "document", "{shown}");
    let version = shown["heads"][0]["version"].as_str().unwrap();
    assert_eq!(host.json(&["show", version])["type"], "version");
    assert_eq!(host.json(&["diff", version])["label"], "lantern");
    let history = host.json(&["history", "lantern/relay"]);
    assert_eq!(history["versions"].as_array().map(Vec::len), Some(1));
    for (args, count) in [(&["log", "2"][..], 2), (&["log", "--machine", "desk"], 8)] {
        let log = host.json(args);
        let versions = log["versions"].as_array().map(Vec::len);
        assert_eq!(versions, Some(count), "{args:?}");
    }
    for (args, count) in [
        (&["search", "pin"][..], 3),
        (
            &["search", "^pin", "--regex", "--topic", "atlas", "--ended"],
            0,
        ),
        (&["topics"], 3),
        (&["topics", "--ended"], 3),
        (&["facts"], 2),
        (&["facts", "atlas"], 0),
        (&["ideas"], 1),
        (&["entries"], 0),
        (&["entries", "-n", "1"], 0),
        (&["followups"], 1),
        (&["followups", "atlas"], 0),
        (&["forks"], 0),
    ] {
        let listed = host.json(args);
        assert_eq!(listed.as_array().map(Vec::len), Some(count), "{args:?}");
    }

    let clean = host.json(&["check"]);
    assert_eq!(clean["problems"], Value::Array(Vec::new()), "{clean}");
    let stored = host.ok(&["history", &followup]);
    host.damaged(&stored[..12]);
    let ran = host.run(&["check", "--json"]);
    assert_eq!((ran.stderr.as_str(), ran.code), ("", Some(1)));
    let found = one_value(&ran.stdout).unwrap_or_else(|| panic!("one value: {}", ran.stdout));
    assert_eq!(found["problems"].as_array().map(Vec::len), Some(1));
}

#[test]
fn a_fork_is_listed_and_resolved_under_json() {
    let desk = Host::set_up("desk");
    desk.topic("lantern");
    let phone = Host::new();
    copy_tree(&desk.store(), &phone.store());
    phone.ok(&["join", "desk", "--store", phone.store().to_str().unwrap()]);
    desk.ok(&["rename", "lantern", "lamp"]);
    phone.ok(&["rename", "lantern", "torch"]);
    copy_tree(&phone.store(), &desk.store());

    let forks = desk.json(&["forks"]);
    assert_eq!(forks.as_array().map(Vec::len), Some(1), "{forks}");
    assert_eq!(forks[0]["row"]["forked"], true, "{forks}");
    assert_eq!(forks[0]["heads"].as_array().map(Vec::len), Some(2));
    let opened = desk.json(&["resolve", "lamp"]);
    assert_eq!(opened["document"], forks[0]["document"], "{opened}");
    let text = fs::read_to_string(opened["path"].as_str().unwrap()).unwrap();
    assert_eq!(opened["text"], text.as_str(), "{opened}");
}

#[test]
fn a_failure_under_json_is_text_on_stderr_and_nothing_on_stdout() {
    let bare = Host::new();
    assert_refused(&bare.run(&["topics", "--json"]), 1, NOT_SET_UP);

    let host = Host::set_up("desk");
    assert_refused(
        &host.run(&["--json", "save", "lantern"]),
        1,
        "worklog: lantern: no draft\n",
    );
    assert_refused(
        &host.run(&["show", "lantern", "--json"]),
        1,
        "worklog: lantern: names no document\n",
    );
    assert_refused(
        &host.run(&["new", "entry", "wiring", "--date", "soon", "--json"]),
        2,
        "worklog: `soon` is not a date (YYYY-MM-DD)\n",
    );
    let unknown = host.run(&["--json", "polish"]);
    assert_eq!((unknown.stdout.as_str(), unknown.code), ("", Some(2)));
}

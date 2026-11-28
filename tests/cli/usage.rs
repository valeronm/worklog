use super::*;

impl Host {
    fn used(&self, args: &[&str]) -> Ran {
        run_as(self.found(), &self.home(), args)
    }

    pub(super) fn used_ok(&self, args: &[&str]) -> String {
        let ran = self.used(args);
        assert_eq!(ran.stderr, "", "{args:?}");
        assert_eq!(ran.code, Some(0), "{args:?}");
        ran.stdout
    }

    pub(super) fn usage_files(&self) -> Vec<String> {
        let Ok(files) = fs::read_dir(self.store().join("usage")) else {
            return Vec::new();
        };
        let name = |file: std::io::Result<fs::DirEntry>| {
            file.unwrap().file_name().into_string().expect("a name")
        };
        let mut names: Vec<String> = files.map(name).collect();
        names.sort();
        names
    }

    fn usage_machines(&self) -> Vec<String> {
        let files = self.usage_files().into_iter();
        let mut machines: Vec<String> = files.map(|file| file[..32].to_owned()).collect();
        machines.dedup();
        machines
    }

    pub(super) fn logged(&self) -> Vec<Value> {
        let files = self.usage_files();
        let machines = self.usage_machines();
        assert_eq!(machines.len(), 1, "one machine's files: {files:?}");
        let mut logged = Vec::new();
        for file in &files {
            let text = fs::read_to_string(self.store().join("usage").join(file)).unwrap();
            assert!(text.ends_with('\n'), "{text}");
            let lines = text.lines();
            logged.extend(lines.map(|line| serde_json::from_str(line).expect("a line that reads")));
        }
        logged
    }

    fn machine(&self, name: &str) -> String {
        let shown = self.json(&["show", name]);
        shown["document"].as_str().expect("a document").to_owned()
    }
}

pub(super) fn commands(logged: &[Value]) -> Vec<(&str, i64, Vec<&str>)> {
    (logged.iter())
        .map(|line| {
            let arguments = line["arguments"].as_array().expect("the arguments");
            (
                line["command"].as_str().expect("a command"),
                line["exit"].as_i64().expect("an exit code"),
                (arguments.iter().filter_map(Value::as_str)).collect(),
            )
        })
        .collect()
}

#[test]
fn a_run_is_logged_only_into_a_store_that_holds_the_machine_s_topic() {
    let host = Host::set_up("desk");
    let kept = host.root.join("kept");
    fs::rename(host.store(), &kept).unwrap();
    fs::create_dir(host.store()).unwrap();
    assert_eq!(host.used_ok(&["topics"]), "");
    assert_eq!(host.used(&["facts", "--no-such-flag"]).code, Some(2));
    assert_refused(
        &host.used(&["show", "lantern"]),
        1,
        "worklog: lantern: names no document\n",
    );
    assert_eq!(fs::read_dir(host.store()).unwrap().count(), 0);

    fs::remove_dir(host.store()).unwrap();
    fs::rename(&kept, host.store()).unwrap();
    let listed = host.used_ok(&["topics"]);
    assert!(listed.ends_with("  desk  A machine\n"), "{listed}");
    assert_eq!(commands(&host.logged()), [("topics", 0, vec![])]);
}

#[test]
fn every_run_is_logged_under_the_machine_that_ran_it() {
    let host = Host::stocked();
    let desk = host.machine("desk");
    assert_eq!(host.usage_files(), [""; 0]);
    host.used_ok(&["facts", "lantern"]);
    host.used_ok(&["facts", "lantern"]);
    let refused = host.used(&["show", "lantern/nothing"]);
    assert_eq!((refused.stdout.as_str(), refused.code), ("", Some(1)));
    assert_eq!(
        host.used_ok(&["usage"]),
        "desk — 3 runs, 1 refused\n    no agent 3 runs\n      2 facts\n      1 show   1 refused\n"
    );

    let logged = host.logged();
    let keys: Vec<&String> = logged[2].as_object().expect("an object").keys().collect();
    assert_eq!(
        keys,
        [
            "written",
            "machine",
            "version",
            "agent",
            "session",
            "command",
            "exit",
            "refusal",
            "hits",
            "directory",
            "arguments"
        ]
    );
    let refusal = logged[2]["refusal"].as_str().expect("what the run said");
    assert_eq!(refused.stderr, format!("worklog: {refusal}\n"));
    let written = logged[2]["written"].as_str().expect("a stamp");
    let its_file = format!("{desk}-{}.jsonl", &written[.."2026-10".len()]);
    let held = fs::read_to_string(host.store().join("usage").join(&its_file)).unwrap();
    assert!(held.contains(written), "{its_file}: {held}");
    let expected = serde_json::json!({
        "written": written,
        "machine": desk,
        "version": env!("CARGO_PKG_VERSION"),
        "agent": null,
        "session": null,
        "command": "show",
        "exit": 1,
        "refusal": refusal,
        "hits": null,
        "directory": "~",
        "arguments": ["lantern/nothing"],
    });
    assert_eq!(logged[2], expected);
    assert_eq!(logged[0]["refusal"], Value::Null);

    host.used_ok(&["--json", "topics"]);
    host.used_ok(&["topics", "--json"]);
    run_as(
        host.found(),
        &host.home().join("projects/lantern"),
        &["topics"],
    );
    let logged = host.logged();
    assert_eq!(
        commands(&logged)[4..],
        [
            ("topics", 0, vec!["--json"]),
            ("topics", 0, vec!["--json"]),
            ("topics", 0, vec![])
        ]
    );
    assert_eq!(logged[6]["directory"], "~/projects/lantern");

    for line in [
        &["usage", "--machine", "atlas"][..],
        &["usage", "--since", "2099-01-01"],
    ] {
        let none = host.used(line);
        assert_eq!(none.stderr, "worklog: nothing logged\n", "{line:?}");
        assert_eq!((none.stdout.as_str(), none.code), ("", Some(0)), "{line:?}");
    }
    assert_eq!(
        host.used_ok(&["usage", "--since", "2099-01-01", "--json"]),
        "[]\n"
    );
    let unknown = host.used(&["usage", "--machine", "torch"]);
    assert_refused(&unknown, 1, "worklog: torch: names no document\n");
    let undated = host.used(&["usage", "--since", "soon"]);
    assert_refused(&undated, 2, "worklog: `soon` is not a date (YYYY-MM-DD)\n");
    let counted = one_value(&host.used_ok(&["usage", "--machine", "desk", "--json"]));
    let counted = counted.expect("one value");
    assert_eq!(
        counted[0]["machine"],
        serde_json::json!({"document": desk, "label": "desk", "ended": null})
    );
    assert_eq!(
        counted[0]["commands"][0],
        serde_json::json!({
            "command": "usage",
            "run_count": 6,
            "refusals": [
                {"text": "`soon` is not a date (YYYY-MM-DD)", "count": 1},
                {"text": "torch: names no document", "count": 1},
            ],
        })
    );
}

#[test]
fn a_search_is_logged_with_how_many_documents_it_matched() {
    let host = Host::stocked();
    host.used_ok(&["search", "relay"]);
    host.used_ok(&["search", "relay", "--json"]);
    assert_eq!(host.used_ok(&["search", "no-such-word-anywhere"]), "");
    host.used_ok(&["facts", "lantern"]);
    let logged = host.logged();
    let hits: Vec<(&str, &Value)> = (logged.iter())
        .map(|line| (line["command"].as_str().expect("a command"), &line["hits"]))
        .collect();
    let (one, none) = (Value::from(1), Value::from(0));
    assert_eq!(
        hits,
        [
            ("search", &one),
            ("search", &one),
            ("search", &none),
            ("facts", &Value::Null)
        ]
    );
}

#[test]
fn a_command_line_the_parser_refuses_is_logged_under_the_command_it_named() {
    let host = Host::stocked();
    let lines = [
        &["facts", "--no-such-flag"][..],
        &["new", "entry"],
        &["no-such-command"],
        &["serve", "--json"],
        &["init", "--no-such-flag"],
        &["agents"],
        &["refresh"],
        &["--help"],
        &["--version"],
        &["help", "facts"],
    ];
    let ran: Vec<Ran> = lines.iter().map(|line| host.used(line)).collect();
    let logged = host.logged();
    assert_eq!(
        commands(&logged),
        [
            ("facts", 2, vec!["--no-such-flag"]),
            ("new entry", 2, vec![]),
            ("", 2, vec!["no-such-command"]),
            ("serve", 2, vec!["--json"]),
        ]
    );
    let refusal = logged[0]["refusal"].as_str().expect("what the parser said");
    assert!(refusal.contains("--no-such-flag"), "{refusal}");
    assert!(!refusal.starts_with("error"), "{refusal}");
    assert_eq!(
        ran[0].stderr.lines().next(),
        Some(&*format!("error: {refusal}"))
    );
    assert_eq!(
        host.used_ok(&["usage"]),
        "desk — 3 runs, 3 refused\n    no agent 3 runs\n      1 facts      1 refused\n\
         \x20     1 new entry  1 refused\n      1 serve      1 refused\n"
    );
}

fn within(agent: &str, id: &str) -> (Value, Value) {
    (Value::from(agent), Value::from(id))
}

impl Host {
    fn sessions(&self) -> Vec<(Value, Value)> {
        let session = |line: Value| (line["agent"].clone(), line["session"].clone());
        self.logged().into_iter().map(session).collect()
    }
}

#[test]
fn a_run_inside_an_agent_s_session_is_logged_with_its_id_and_the_first_agent_s_when_nested() {
    let host = Host::stocked();
    let home = host.home();
    for (variable, id) in [
        (SESSIONS[0].1, "s-0"),
        (SESSIONS[1].1, "s-1"),
        (SESSIONS[2].1, "s-2"),
    ] {
        let mut program = host.found();
        program.env(variable, id);
        assert_eq!(run_as(program, &home, &["facts"]).code, Some(0));
    }
    let mut nested = host.found();
    for (_, variable) in SESSIONS {
        nested.env(variable, "s-nested");
    }
    assert_eq!(run_as(nested, &home, &["facts"]).code, Some(0));
    host.used_ok(&["facts"]);
    let expected = [
        within(SESSIONS[0].0, "s-0"),
        within(SESSIONS[1].0, "s-1"),
        within(SESSIONS[2].0, "s-2"),
        within(SESSIONS[0].0, "s-nested"),
        (Value::Null, Value::Null),
    ];
    assert_eq!(host.sessions(), expected);
}

#[test]
fn a_context_an_agent_s_hook_runs_is_logged_in_the_session_its_input_holds() {
    let host = Host::stocked();
    let home = host.home();
    let plain = host.used_ok(&["context"]);
    let hooked = |input: &str, args: &[&str], outer: bool| {
        let mut program = host.found();
        if outer {
            program.env(SESSIONS[0].1, "s-outer");
        }
        let ran = fed(program, &home, args, input);
        assert_eq!((ran.stdout.as_str(), ran.code), (plain.as_str(), Some(0)));
    };
    let given = r#"{"session_id": "s-9", "cwd": "/home/desk", "source": "startup"}"#;
    let codex = ["context", "--hook", "codex"];
    hooked(given, &codex, false);
    hooked(given, &codex, true);
    hooked("not json", &codex, false);
    hooked(given, &["context", "--hook", "lantern"], false);
    hooked(given, &["context"], false);
    hooked(given, &["context"], true);

    let none = (Value::Null, Value::Null);
    let expected = [
        none.clone(),
        within(SESSIONS[1].0, "s-9"),
        within(SESSIONS[1].0, "s-9"),
        none.clone(),
        none.clone(),
        none,
        within(SESSIONS[0].0, "s-outer"),
    ];
    assert_eq!(host.sessions(), expected);
}

#[test]
fn an_antigravity_session_hook_uses_the_workspace_from_its_input_and_wraps_stdout() {
    let host = Host::stocked();
    let project = host.home().join("projects/lantern");
    let config_dir = host.home().join(".gemini/config");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&config_dir).unwrap();
    host.ok(&["claim", "lantern", project.to_str().unwrap()]);

    let plain = host.ok(&["context", project.to_str().unwrap()]);
    assert!(plain.contains("lantern"), "{plain}");

    let given = serde_json::json!({
        "conversationId": "c-9",
        "cwd": project.to_str().unwrap(),
        "workspacePaths": [project.to_str().unwrap()]
    })
    .to_string();
    let ran = fed(
        host.found(),
        &config_dir,
        &["context", "--hook", "antigravity"],
        &given,
    );
    assert_eq!((ran.stderr.as_str(), ran.code), ("", Some(0)));
    let payload: Value = serde_json::from_str(&ran.stdout).unwrap();
    assert_eq!(
        payload,
        serde_json::json!({
            "injectSteps": [{
                "systemMessage": {
                    "systemMessage": plain
                }
            }]
        })
    );
    assert_eq!(host.sessions(), [within("Antigravity", "c-9")]);

    let unbound = Host::new().on_path();
    let ran = fed(
        unbound.found(),
        &unbound.home(),
        &["context", "--hook", "antigravity"],
        &given,
    );
    assert_eq!((ran.stdout.as_str(), ran.code), ("{}\n", Some(0)));
    assert_eq!(ran.stderr, NOT_SET_UP);
}

#[test]
fn a_hook_whose_input_is_never_closed_still_opens_its_session() {
    let host = Host::stocked();
    let plain = host.ok(&["context"]);
    let line = ["context", "--hook", "codex"];
    let mut held_open = host.spawned_on(Stdio::piped(), &line);
    let input = held_open.0.stdin.take().expect("a piped stdin");
    let ran = Host::ended(held_open, &line);
    drop(input);
    assert_eq!(
        (ran.stdout, ran.stderr, ran.code),
        (plain, String::new(), Some(0))
    );
}

#[test]
fn a_binary_the_path_does_not_find_logs_nothing() {
    let host = Host::stocked();
    let elsewhere = host.root.join("bench");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(elsewhere.join("worklog"), "").unwrap();
    let mut shadowed = host.program(&binary());
    let finding = host.finding_as_worklog(&binary());
    let behind = std::iter::once(elsewhere.clone()).chain(std::env::split_paths(&finding));
    shadowed.env("PATH", std::env::join_paths(behind).unwrap());
    let mut unfound = host.program(&binary());
    unfound.env("PATH", &elsewhere);
    for program in [shadowed, unfound] {
        let off = run_as(program, &host.home(), &["facts", "lantern"]);
        assert_eq!((off.stderr.as_str(), off.code), ("", Some(0)));
    }
    assert_eq!(host.usage_files(), [""; 0]);
    host.used_ok(&["facts", "lantern"]);
    assert_eq!(
        host.used_ok(&["usage"]),
        "desk — 1 run\n    no agent 1 run\n      1 facts\n"
    );
}

#[test]
fn a_host_that_is_not_set_up_logs_nothing_and_neither_does_setting_one_up() {
    let host = Host::new();
    assert_refused(&host.used(&["topics"]), 1, NOT_SET_UP);
    let opened = host.used(&["context"]);
    assert_eq!((opened.stderr.as_str(), opened.code), (NOT_SET_UP, Some(0)));
    assert_eq!(host.used(&["facts", "--no-such-flag"]).code, Some(2));
    let logs = |host: &Host| {
        let held = snapshot(host);
        let logs = held
            .iter()
            .filter(|(path, _)| path.starts_with("store/usage"));
        logs.count()
    };
    assert_eq!(logs(&host), 0);

    let store = host.store();
    let line = ["init", "desk", "--store", store.to_str().unwrap()];
    let made = host.used_ok(&[&line[..], &["--summary", "A machine"]].concat());
    assert_eq!(made, "desk created\n");
    assert_ne!(host.used(&line).code, Some(0));
    host.used(&["refresh"]);
    assert_eq!(logs(&host), 0);
    host.used_ok(&["topics"]);
    assert_eq!(commands(&host.logged()), [("topics", 0, vec![])]);
}

#[test]
fn a_store_holding_its_usage_log_alone_is_one_a_host_can_be_bound_to() {
    let host = Host::stocked();
    host.used_ok(&["topics"]);
    let other = Host::new();
    copy_tree(&host.store().join("usage"), &other.store().join("usage"));
    assert_eq!(other.init("phone", &other.store()), "phone created\n");
    other.used_ok(&["topics"]);
    assert_eq!(other.usage_files().len(), 2);
    let counted = other.used_ok(&["usage"]);
    let unheld = host.machine("desk");
    let of_unheld = format!("{unheld} — 1 run\n    no agent 1 run\n      1 topics\n");
    assert_eq!(
        counted,
        format!("{of_unheld}\nphone — 1 run\n    no agent 1 run\n      1 topics\n")
    );
    assert_eq!(other.used_ok(&["usage", "--machine", &unheld]), of_unheld);
    let machines = other.json(&["usage"]);
    assert_eq!(
        machines[0]["machine"],
        serde_json::json!({"document": unheld, "label": unheld, "ended": null})
    );
    assert_eq!(
        [&machines[0]["topic"], &machines[1]["topic"]],
        [&Value::Null, &Value::from("phone")]
    );
    let logged_nowhere = unheld.replace(|digit: char| digit != '0', "0");
    assert_refused(
        &other.used(&["usage", "--machine", &logged_nowhere]),
        1,
        &format!("worklog: {logged_nowhere}: names no document\n"),
    );

    let usage = other.store().join("usage");
    for file in other.usage_files() {
        let conflict = file.replace(".jsonl", ".sync-conflict-20261012-101010-ABCDEFG.jsonl");
        fs::copy(usage.join(&file), usage.join(conflict)).unwrap();
        fs::copy(
            usage.join(&file),
            usage.join(format!("desk-{}", &file[33..])),
        )
        .unwrap();
    }
    let again = other.used_ok(&["usage"]);
    assert!(again.starts_with(&of_unheld), "{again}");
    let by_id = other.used_ok(&["usage", "--machine", &other.machine("phone")[..8]]);
    assert!(by_id.starts_with("phone — "), "{by_id}");
}

#[test]
fn a_log_that_cannot_be_written_or_read_leaves_every_command_as_it_was() {
    let host = Host::stocked();
    let listed = host.ok(&["topics"]);
    fs::write(host.store().join("usage"), "").unwrap();
    let ran = host.used(&["topics"]);
    assert_eq!(ran.stderr, "");
    assert_eq!((ran.stdout, ran.code), (listed, Some(0)));
    let unparsed = host.used(&["facts", "--no-such-flag"]);
    assert_eq!(unparsed.code, Some(2));
    assert!(
        unparsed.stderr.starts_with("error: "),
        "{}",
        unparsed.stderr
    );
    let none = host.used(&["usage"]);
    assert_eq!(none.stderr, "worklog: nothing logged\n");
    assert_eq!((none.stdout.as_str(), none.code), ("", Some(0)));
    assert_eq!(fs::read(host.store().join("usage")).unwrap(), b"");
}

#[test]
fn a_renamed_machine_topic_keeps_its_file_and_is_printed_by_its_new_name() {
    let host = Host::stocked();
    host.used_ok(&["facts"]);
    host.used_ok(&["rename", "desk", "bench"]);
    host.used_ok(&["facts"]);
    let bench = host.machine("bench");
    assert_eq!(host.usage_machines(), [bench.as_str()]);
    let counted = "bench — 3 runs\n    no agent 3 runs\n      2 facts\n      1 rename\n";
    assert_eq!(host.used_ok(&["usage"]), counted);
    let by_the_old_name = host.used_ok(&["usage", "--machine", "desk"]);
    assert!(
        by_the_old_name.starts_with("bench — 4 runs\n"),
        "{by_the_old_name}"
    );

    let phone = host.sharing("phone");
    phone.used_ok(&["topics"]);
    let machines = host.usage_machines();
    assert!(
        machines.len() == 2 && machines.contains(&bench),
        "{machines:?}"
    );
    assert_eq!(
        phone.used_ok(&["usage", "--machine", "phone"]),
        "phone — 1 run\n    no agent 1 run\n      1 topics\n"
    );
}

#[test]
fn serve_is_logged_once_before_its_first_request() {
    let host = Host::stocked().on_path();
    let mut serving = host.serve(&[]);
    let bound = ("serve", 0, vec!["--bind", "127.0.0.1:0"]);
    assert_eq!(commands(&host.logged()), std::slice::from_ref(&bound));
    assert!(serving.page("/").contains(">lantern</a>"));
    assert!(serving.page("/facts").contains("lantern/relay"));
    serving.running();
    assert_eq!(commands(&host.logged()), std::slice::from_ref(&bound));

    let busy = host.run(&["serve", "--bind", &serving.address]);
    assert_eq!(busy.code, Some(1));
    let logged = host.logged();
    assert_eq!(
        commands(&logged),
        [bound, ("serve", 1, vec!["--bind", &serving.address])]
    );
    let refusal = logged[1]["refusal"]
        .as_str()
        .expect("why it did not listen");
    assert_eq!(busy.stderr, format!("worklog: {refusal}\n"));
}

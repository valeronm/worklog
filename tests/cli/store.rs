use super::*;

const ONE_UNREAD: &str = "worklog: 1 document does not read, so it may be missing here; \
                          run `worklog check`\n";

#[test]
fn two_homes_on_one_store_are_two_machines_that_see_each_other() {
    let desk = Host::set_up("desk");
    let phone = desk.sharing("phone");

    desk.topic("lantern");
    phone.topic("atlas");

    let listed = [
        desk.row("atlas", "atlas  A thing"),
        desk.row("desk", "desk  A machine"),
        desk.row("lantern", "lantern  A thing"),
        desk.row("phone", "phone  A machine"),
    ]
    .concat();
    assert_eq!(desk.ok(&["topics"]), listed);
    assert_eq!(phone.ok(&["topics"]), listed);

    assert_stored(&phone.ok(&["rename", "lantern", "lamp"]), "lamp");
    assert!(desk.ok(&["show", "lantern"]).contains("name = \"lamp\""));

    let by_desk = desk.ok(&["log", "--machine", "desk"]);
    let by_phone = desk.ok(&["log", "--machine", "phone"]);
    assert_eq!(by_desk.lines().count(), 2, "{by_desk}");
    assert_eq!(by_phone.lines().count(), 3, "{by_phone}");
    assert!(by_desk.lines().all(|line| line.contains("  desk  ")));
    assert!(by_phone.lines().all(|line| line.contains("  phone  ")));
}

#[test]
fn check_exits_one_on_a_problem_and_zero_without() {
    let host = Host::set_up("desk");
    assert_eq!(host.ok(&["check"]), "0 problems, 0 notices, 0 forks\n");

    let files = host.version_files();
    assert_eq!(files.len(), 1);
    host.damaged(files[0].file_stem().unwrap().to_str().unwrap());

    let ran = host.run(&["check"]);
    assert_eq!(ran.stderr, "");
    assert_eq!(ran.code, Some(1));
    let lines: Vec<&str> = ran.stdout.lines().collect();
    assert!(lines.len() >= 2, "{}", ran.stdout);
    assert!(lines.last().unwrap().ends_with(" 0 notices, 0 forks"));
    assert!(!lines.last().unwrap().starts_with("0 problems"));
}

#[test]
fn a_link_written_before_its_target_resolves_once_the_target_is_stored() {
    let host = Host::set_up("desk");
    host.topic("lantern");
    let draft = host.drafted(
        &["new", "topic", "phone"],
        &[("summary = \"\"", "summary = \"A thing\"")],
    );
    let mut text = fs::read_to_string(&draft).unwrap();
    text.push_str("See [[lantern/relay-pin]] and [[atlas]].\n");
    fs::write(&draft, text).unwrap();
    let saved = host.run(&["save", "phone"]);
    assert_eq!(saved.code, Some(0), "{}", saved.stderr);
    assert_eq!(
        saved.stderr,
        "worklog: phone: link atlas: resolves to nothing\n\
         worklog: phone: link lantern/relay-pin: resolves to nothing\n"
    );

    let targets = |host: &Host| -> Vec<Value> {
        let shown = host.json(&["show", "phone"]);
        let links = shown["heads"][0]["links"].as_array().expect("links");
        links.iter().map(|link| link["target"].clone()).collect()
    };
    assert_eq!(targets(&host), [Value::Null, Value::Null]);
    let before = host.ok(&["check"]);
    assert!(
        before.contains("link atlas: resolves to nothing")
            && before.contains("link lantern/relay-pin: resolves to nothing")
            && before.ends_with("0 problems, 2 notices, 0 forks\n"),
        "{before}"
    );

    host.fact("fact", "lantern/relay-pin");
    host.topic("atlas");
    let labels: Vec<Value> = (targets(&host).iter())
        .map(|target| target["label"].clone())
        .collect();
    assert_eq!(labels, ["atlas", "lantern/relay-pin"]);
    let after = host.ok(&["check"]);
    assert!(!after.contains("resolves to nothing"), "{after}");
    assert_eq!(after, "0 problems, 0 notices, 0 forks\n");
}

#[test]
fn a_link_to_a_document_that_ended_is_shown_as_ended_in_json_and_on_the_page() {
    let host = Host::stocked();
    let draft = host.drafted(
        &["new", "topic", "phone"],
        &[("summary = \"\"", "summary = \"A thing\"")],
    );
    let mut text = fs::read_to_string(&draft).unwrap();
    text.push_str("See [[lantern/fuse]] and [[lantern/relay]].\n");
    fs::write(&draft, text).unwrap();
    host.ok(&["save", "phone"]);

    let links = |host: &Host| -> Vec<(Value, Value)> {
        let shown = host.json(&["show", "phone"]);
        let links = shown["heads"][0]["links"].as_array().expect("links");
        (links.iter())
            .map(|link| {
                let target = &link["target"];
                (target["label"].clone(), target["ended"].clone())
            })
            .collect()
    };
    let live = [
        (Value::from("lantern/fuse"), Value::Null),
        (Value::from("lantern/relay"), Value::Null),
    ];
    assert_eq!(links(&host), live);
    let before = host.ok(&["show", "phone"]);

    let ended = host.run(&["end", "lantern/fuse", "superseded", "The relay holds it"]);
    assert_eq!(ended.code, Some(0), "{}", ended.stderr);
    assert_eq!(
        links(&host),
        [
            (Value::from("lantern/fuse"), Value::from("superseded")),
            live[1].clone(),
        ]
    );
    assert_eq!(host.ok(&["show", "phone"]), before);

    let id = |target: &str| {
        let shown = host.json(&["show", target]);
        shown["document"].as_str().expect("a document").to_owned()
    };
    let (fuse, relay) = (id("lantern/fuse"), id("lantern/relay"));
    let mut serving = host.serve(&[]);
    let page = serving.page("/doc/phone");
    let body = format!(
        "<p>See <a class=\"ended\" href=\"/doc/{fuse}\" title=\"ended superseded\">\
         lantern/fuse</a> and <a href=\"/doc/{relay}\">lantern/relay</a>.</p>"
    );
    assert!(page.contains(&body), "{page}");
    let target = serving.page(&format!("/doc/{fuse}"));
    assert!(target.contains("<h1>lantern/fuse</h1>"), "{target}");
    serving.running();
}

#[test]
fn the_topics_of_a_topic_are_its_parts_with_what_is_filed_on_each() {
    let host = Host::stocked();
    let part = |name: &str| {
        let edges = "summary = \"A part\"\npart_of = [\"lantern\"]";
        host.drafted(&["new", "topic", name], &[("summary = \"\"", edges)]);
        host.ok(&["save", name]);
    };
    part("phone");
    part("compass");
    host.fact("fact", "phone/dial");
    host.fact("idea", "phone/strap");
    host.ok(&["end", "compass", "retired", "Never built"]);

    let phone = host.row("phone", "phone  A part  part of lantern  (1 fact, 1 idea)");
    assert_eq!(host.ok(&["topics", "lantern"]), phone);
    let both = host.run(&["topics", "lantern", "--ended"]);
    assert_eq!((both.stdout.as_str(), both.code), ("", Some(2)));
    assert!(both.stderr.contains("--ended"), "{}", both.stderr);
    assert_eq!(host.ok(&["topics", "phone"]), "");
    let listed = host.ok(&["topics"]);
    assert!(listed.contains(&phone), "{listed}");
    assert!(
        listed.contains(&host.row("lantern", "lantern  A thing  (2 facts, 1 idea)")),
        "{listed}"
    );

    let parts = host.json(&["topics", "lantern"]);
    assert_eq!(labels(&parts), ["phone"]);
    let lantern = &host.json(&["show", "lantern"])["document"];
    assert_eq!(
        parts[0]["part_of"],
        serde_json::json!([{"document": lantern, "label": "lantern", "ended": null}])
    );
    assert_eq!(
        (
            &parts[0]["fact_count"],
            &parts[0]["idea_count"],
            &parts[0]["open_count"]
        ),
        (
            &serde_json::json!(1),
            &serde_json::json!(1),
            &serde_json::json!(0)
        )
    );

    assert_refused(
        &host.run(&["topics", "nowhere"]),
        1,
        "worklog: nowhere: names no document\n",
    );
    assert_refused(
        &host.run(&["topics", "lantern/relay"]),
        1,
        "worklog: lantern/relay: is not a topic\n",
    );
}

#[test]
fn a_listing_is_a_line_a_document_from_its_short_id() {
    let host = Host::stocked();
    let fact = |address: &str| {
        let rest = format!("{address}  Pin four");
        format!("2026-01-05  {}", host.row(address, &rest))
    };
    let (dimmer, fuse, relay) = (
        fact("lantern/dimmer"),
        fact("lantern/fuse"),
        fact("lantern/relay"),
    );

    assert_eq!(
        host.ok(&["topics"]),
        [
            host.row("atlas", "atlas  A thing"),
            host.row("desk", "desk  A machine"),
            host.row("lantern", "lantern  A thing  (2 facts, 1 idea)"),
        ]
        .concat()
    );
    assert_eq!(host.ok(&["facts"]), format!("{fuse}{relay}"));
    assert_eq!(host.ok(&["facts", "atlas"]), "");
    assert_eq!(host.ok(&["ideas", "lantern"]), dimmer);

    host.ok(&["end", "lantern/fuse", "false", "It was three amps"]);
    assert_eq!(host.ok(&["facts"]), relay);
    let ended = host.ok(&["facts", "--ended"]);
    let line = ended.lines().next().expect("the ended fact");
    assert!(
        line.ends_with("  lantern/fuse  Pin four  ended false"),
        "{ended}"
    );

    host.drafted(
        &["new", "entry", "wiring", "--date", "2026-10-09"],
        &[SUMMARY, ("topics = []", "topics = [\"lantern\"]")],
    );
    host.ok(&["save", "2026-10-09-wiring"]);
    let wired = format!(
        "2026-10-09  {}",
        host.row("2026-10-09-wiring", "2026-10-09-wiring  Pin four")
    );
    assert_eq!(host.ok(&["entries", "lantern"]), wired);
    assert_eq!(host.ok(&["entries", "atlas"]), "");

    let waiting = host.followup("Order a fuse");
    let open = host.followup("Check the driver");
    host.ok(&["trigger", &waiting, "touching", "lantern"]);
    let late = host.followup("Fit the lens");
    host.ok(&["trigger", &late, "2020-01-05", "The lens shipped"]);
    let later = host.followup("Paint the case");
    host.ok(&["trigger", &later, "2999-01-05", "The paint dries"]);
    assert_eq!(
        host.ok(&["followups"]),
        format!(
            "due 2020-01-05  {late}  Fit the lens\n\
             by 2999-01-05  {later}  Paint the case\n\
             by 2999-12-31  {open}  Check the driver\n\
             touching lantern  {waiting}  Order a fuse\n"
        )
    );

    let project = host.home().join("projects/lantern");
    let here = host.ok_in(&project, &["claim", "lantern"]);
    assert_stored(&here, "lantern at ~/projects/lantern");
    let anywhere = host.ok(&["claim", "atlas", "--anywhere"]);
    assert_stored(&anywhere, "atlas anywhere");
    assert_eq!(
        host.ok(&["where"]),
        format!(
            "atlas  (anywhere)  {}\nlantern  ~/projects/lantern  {}\n",
            host.claim_of("atlas"),
            host.claim_of("lantern")
        )
    );

    assert_eq!(
        host.ok(&["search", "relay"]),
        host.row("lantern/relay", "lantern/relay  Pin four")
    );
    let found = host.ok(&["search", "four", "--topic", "lantern"]);
    let hits: Vec<&str> = found.lines().collect();
    assert_eq!(hits.len(), 6, "{found}");
    assert!(hits[0].ends_with("  lantern/dimmer  Pin four"), "{found}");
    assert_eq!(hits[1], "    Pin four", "{found}");
    assert!(
        hits[4].ends_with("  2026-10-09-wiring  Pin four"),
        "{found}"
    );
    let brief = host.ok(&["search", "four", "--topic", "lantern", "--brief"]);
    let rows: Vec<&str> = brief.lines().collect();
    assert_eq!(rows.len(), 3, "{brief}");
    assert!(rows[0].ends_with("  lantern/dimmer  Pin four"), "{brief}");
    assert!(
        rows[2].ends_with("  2026-10-09-wiring  Pin four"),
        "{brief}"
    );
    let capped = host.run(&["search", "four", "--topic", "lantern", "--brief", "-n", "1"]);
    assert_eq!(capped.stdout, format!("{}\n{}\n", rows[0], rows[2]));
    assert_eq!(capped.stderr, "worklog: left out: 1 fact\n");
    assert_eq!(capped.code, Some(0));
    assert_eq!(host.ok(&["search", "no-such-word"]), "");
}

#[test]
fn show_prints_several_documents_in_the_order_given_and_refuses_each_it_cannot() {
    let host = Host::stocked();
    let relay = host.ok(&["show", "lantern/relay"]);
    let fuse = host.ok(&["show", "lantern/fuse"]);
    assert_eq!(
        host.ok(&["show", "lantern/fuse", "lantern/relay"]),
        format!("======== lantern/fuse\n{fuse}======== lantern/relay\n{relay}")
    );
    let body = host.ok(&["show", "lantern/relay", "--body"]);
    assert_eq!(
        host.ok(&["show", "lantern/relay", "lantern/relay", "--body"]),
        format!("======== lantern/relay\n{body}======== lantern/relay\n{body}")
    );
    let one = |target| host.json(&["show", target]);
    assert_eq!(
        host.json(&["show", "lantern/fuse", "lantern/relay"]),
        Value::Array(vec![one("lantern/fuse"), one("lantern/relay")])
    );

    let spare = host.run(&["show", "lantern/spare"]);
    let wick = host.run(&["show", "lantern/wick"]);
    assert_eq!((spare.stdout.as_str(), spare.code), ("", Some(1)));
    let partly = host.run(&["show", "lantern/spare", "lantern/relay", "lantern/wick"]);
    assert_eq!(partly.stdout, format!("======== lantern/relay\n{relay}"));
    assert_eq!(partly.stderr, format!("{}{}", spare.stderr, wick.stderr));
    assert_eq!(partly.code, Some(1));
    let json = [&["show", "lantern/spare", "lantern/relay"][..], &["--json"]].concat();
    let partly = host.run(&json);
    assert_eq!(
        one_value(&partly.stdout),
        Some(Value::Array(vec![one("lantern/relay")]))
    );
    assert_eq!(partly.stderr, spare.stderr);
    assert_eq!(partly.code, Some(1));

    let unnamed = host.run(&["show", ""]);
    assert_eq!(unnamed.code, Some(2), "{}", unnamed.stderr);
    for targets in [["", "lantern/spare"], ["lantern/spare", ""]] {
        let mixed = host.run(&[&["show", "lantern/relay"][..], &targets].concat());
        assert_eq!(mixed.stdout, format!("======== lantern/relay\n{relay}"));
        assert_eq!(mixed.stderr, format!("{}{}", spare.stderr, unnamed.stderr));
        assert_eq!(mixed.code, Some(2), "{targets:?}");
    }
}

#[test]
fn facts_ideas_and_followups_are_listed_newest_first_with_the_day_each_was_created() {
    let host = Host::stocked();
    let listed = host.json(&["facts", "lantern"]);
    let created = listed[0]["created"].as_str().expect("a day").to_owned();
    assert_eq!(created.len(), "2026-10-09".len(), "{listed}");

    let fuse = host.row("lantern/fuse", "lantern/fuse  Pin four");
    let relay = host.row("lantern/relay", "lantern/relay  Pin four");
    assert_eq!(
        host.ok(&["facts", "lantern", "--newest"]),
        format!("{created}  {fuse}{created}  {relay}")
    );
    let newest = host.run(&["facts", "--newest", "-n", "1"]);
    assert_eq!(newest.stdout, format!("{created}  {fuse}"));
    assert_eq!(newest.stderr, "worklog: left out: 1 fact\n");
    assert_eq!(newest.code, Some(0));
    let none = host.run(&["ideas", "-n", "0"]);
    assert_eq!(none.stdout, "");
    assert_eq!(none.stderr, "worklog: left out: 1 idea\n");

    host.followup("Order a fuse");
    let plain = host.ok(&["followups"]);
    assert_eq!(
        host.ok(&["followups", "--newest", "-n", "1"]),
        format!("{created}  {plain}")
    );
    let cut = host.run(&["followups", "-n", "0"]);
    assert_eq!(cut.stderr, "worklog: left out: 1 followup\n");
}

#[test]
fn a_document_is_read_as_its_text_its_versions_and_their_difference() {
    let host = Host::stocked();
    let live = host.ok(&["show", "lantern/relay"]);
    assert!(live.starts_with("+++\n"), "{live}");
    assert!(live.contains("summary = \"Pin four\""), "{live}");

    host.ok(&["rename", "lantern/relay", "relay-pin"]);
    let history = host.ok(&["history", "lantern/relay-pin"]);
    let versions: Vec<Vec<&str>> = history
        .lines()
        .map(|line| line.split("  ").collect())
        .collect();
    assert_eq!(versions.len(), 2, "{history}");
    assert_eq!(versions[0][2..], ["desk", "rename", "head"], "{history}");
    assert_eq!(versions[1][2..], ["desk", "new"], "{history}");
    let (renamed, saved) = (versions[0][0], versions[1][0]);
    assert!(is_hex(renamed, 12) && is_hex(saved, 12), "{history}");
    assert_eq!(versions[0][1].len(), "2026-10-09T18:22:41.118+01:00".len());

    let old = host.ok(&["show", saved]);
    let named = format!("==== {}\n", history.lines().nth(1).unwrap());
    assert!(old.starts_with(&(named + "+++\n")), "{old}");
    assert!(old.contains("name = \"relay\""), "{old}");

    let changed = host.ok(&["diff", renamed]);
    assert!(
        changed.starts_with(&format!("--- {saved}\n+++ lantern/relay-pin\n@@ ")),
        "{changed}"
    );
    assert!(
        changed.contains("\n-name = \"relay\"\n+name = \"relay-pin\"\n"),
        "{changed}"
    );
    assert_eq!(host.ok(&["diff", saved, renamed]), changed);

    let logged = host.ok(&["log"]);
    let of_relay: Vec<&str> = logged
        .lines()
        .filter(|line| line.contains("  lantern/relay-pin  "))
        .collect();
    assert_eq!(
        of_relay,
        [
            format!(
                "{}  desk  {renamed}  lantern/relay-pin  rename",
                versions[0][1]
            ),
            format!("{}  desk  {saved}  lantern/relay-pin  new", versions[1][1]),
        ],
        "{logged}"
    );
    assert_eq!(logged.lines().next(), Some(of_relay[0]), "{logged}");
    assert_eq!(host.ok(&["log", "1"]), format!("{}\n", of_relay[0]));
    let first = host.ok(&["diff", saved]);
    assert!(
        first.starts_with("--- nothing\n+++ lantern/relay-pin\n@@ -0,0 +1,"),
        "{first}"
    );

    host.drafted(&["checkout", "lantern/relay-pin"], &[]);
    assert_eq!(
        host.ok(&["diff", "lantern/relay-pin"]),
        format!("--- {renamed}\n+++ lantern/relay-pin\nno changes\n")
    );
    host.ok(&["discard", "lantern/relay-pin"]);

    host.ok(&["end", "lantern/relay-pin", "false", "It was pin five"]);
    let ended = host.ok(&["show", "lantern/relay-pin"]);
    let heading = ended.lines().next().expect("a line naming the version");
    assert!(heading.starts_with("==== "), "{ended}");
    assert!(heading.ends_with("  desk  ended false"), "{ended}");
    let last = host.ok(&["log", "1"]);
    assert!(
        last.ends_with("  lantern/relay-pin  ended false\n"),
        "{last}"
    );
}

#[test]
fn a_file_that_does_not_read_is_a_note_on_stderr_beside_the_document() {
    let host = Host::set_up("desk");
    host.topic("lantern");
    host.ok(&["rename", "lantern", "lamp"]);
    let listed = host.ok(&["history", "lamp"]);
    let first = listed.lines().nth(1).expect("two versions")[..12].to_owned();
    host.damaged(&first);

    let shown = host.run(&["show", "lamp"]);
    assert!(shown.stdout.starts_with("+++\n"), "{}", shown.stdout);
    let note = format!("worklog: lamp: version {first} does not read: ");
    assert!(shown.stderr.starts_with(&note), "{}", shown.stderr);
    assert_eq!(shown.stderr.lines().count(), 1, "{}", shown.stderr);
    assert_eq!(shown.code, Some(0));

    let history = host.run(&["history", "lamp"]);
    assert_eq!(history.stdout.lines().count(), 1, "{}", history.stdout);
    assert_eq!(history.stderr, shown.stderr);
    assert_eq!(history.code, Some(0));
    assert_eq!(
        host.ok(&["show", "lamp", "--json"]).lines().next(),
        Some("{")
    );
}

fn taken_since(host: &Host, before: &[PathBuf]) -> Vec<(PathBuf, Vec<u8>)> {
    (host.version_files().into_iter())
        .filter(|file| !before.contains(file))
        .map(|file| {
            let bytes = fs::read(&file).unwrap();
            fs::remove_file(&file).unwrap();
            (file, bytes)
        })
        .collect()
}

fn labels_in(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::Array(items) => items.iter().for_each(|item| labels_in(item, found)),
        Value::Object(fields) => {
            let reference = fields.len() == 3
                && ["document", "label", "ended"]
                    .iter()
                    .all(|key| fields.contains_key(*key));
            if reference {
                return;
            }
            for (key, held) in fields {
                match held.as_str() {
                    Some(label) if key == "label" => found.push(label.to_owned()),
                    _ => labels_in(held, found),
                }
            }
        }
        _ => {}
    }
}

fn labels(value: &Value) -> Vec<String> {
    let mut found = Vec::new();
    labels_in(value, &mut found);
    found
}

fn column(listed: &str, at: usize) -> Vec<String> {
    listed
        .lines()
        .filter(|line| !line.starts_with(' '))
        .map(|line| line.split("  ").nth(at).expect("a label").to_owned())
        .collect()
}

#[test]
fn a_new_host_is_stocked_and_its_session_opens_on_what_is_due_until_that_is_done() {
    let host = Host::set_up("desk");
    host.topic("lantern");
    host.fact("fact", "lantern/relay");
    let project = host.home().join("projects/lantern");

    assert!(!host.ok_in(&project, &["context"]).contains("relay"));
    host.ok_in(&project, &["claim", "lantern"]);
    let stocked = host.ok_in(&project, &["context"]);
    assert!(stocked.contains("relay"), "{stocked}");
    assert!(!stocked.contains("due 2000-01-01"), "{stocked}");
    assert!(!host.ok(&["context"]).contains("relay"));

    let entry = host.entry("wiring");
    assert_eq!(column(&host.ok(&["entries", "lantern"]), 2), [&*entry]);
    let fuse = host.due("Order a fuse", &["--entry", &entry]);
    let line = format!("due 2000-01-01  {fuse}  Order a fuse\n");
    assert_eq!(host.ok(&["followups", &entry]), line);

    let due = host.ok_in(&project, &["context"]);
    assert!(due.contains(&line), "{due}");
    assert!(due.find(&line) < due.find("relay"), "{due}");

    assert_stored(&host.ok(&["done", &fuse, "It arrived"]), &fuse);
    let cleared = host.ok_in(&project, &["context"]);
    assert!(!cleared.contains("Order a fuse"), "{cleared}");
    assert!(!cleared.contains("due 2000-01-01"), "{cleared}");
    assert!(cleared.contains("relay"), "{cleared}");
    assert_eq!(host.ok(&["followups"]), "");
    let ended = host.ok(&["followups", "--ended"]);
    assert!(ended.contains("Order a fuse"), "{ended}");
}

#[test]
fn two_machines_fork_a_document_and_resolving_it_keeps_the_names_of_both_heads() {
    let desk = Host::set_up("desk");
    desk.topic("lantern");
    let phone = desk.sharing("phone");
    let id = desk.id("lantern");
    let synced = desk.version_files();

    assert_stored(&desk.ok(&["rename", "lantern", "lamp"]), "lamp");
    let late = taken_since(&desk, &synced);
    assert_eq!(late.len(), 1);
    assert_stored(&phone.ok(&["rename", "lantern", "torch"]), "torch");
    for (file, bytes) in &late {
        fs::write(file, bytes).unwrap();
    }

    let forked = phone.ok(&["forks"]);
    assert_eq!(desk.ok(&["forks"]), forked);
    let lines: Vec<&str> = forked.lines().collect();
    assert_eq!(lines.len(), 3, "{forked}");
    assert!(lines[0].starts_with(&format!("{id}  ")), "{forked}");
    assert!(lines[0].ends_with("  A thing  forked"), "{forked}");
    let mut writers: Vec<&str> = lines[1..]
        .iter()
        .map(|head| head.rsplit("  ").next().unwrap())
        .collect();
    writers.sort_unstable();
    assert_eq!(writers, ["desk", "phone"], "{forked}");
    for host in [&desk, &phone] {
        assert_eq!(host.ok(&["check"]), "0 problems, 0 notices, 1 fork\n");
    }

    phone.drafted(&["resolve", &id], &[]);
    let stored = phone.ok(&["save", &id]);
    let kept = halves(&stored).0;
    assert!(["lamp", "torch"].contains(&kept), "{stored}");

    for host in [&desk, &phone] {
        assert_eq!(host.ok(&["forks"]), "");
        assert_eq!(host.ok(&["check"]), "0 problems, 0 notices, 0 forks\n");
        for name in ["lantern", "lamp", "torch"] {
            assert_eq!(host.id(name), id, "{name}");
            let shown = host.ok(&["show", name]);
            assert!(shown.contains(&format!("name = \"{kept}\"")), "{shown}");
            assert!(!shown.contains("===="), "{shown}");
        }
        let mut topics = column(&host.ok(&["topics"]), 1);
        topics.sort_unstable();
        let mut expected = ["desk", kept, "phone"];
        expected.sort_unstable();
        assert_eq!(topics, expected);
    }
}

#[test]
fn a_renamed_fact_keeps_its_old_name_and_its_topic_ends_once_the_fact_is_filed_elsewhere() {
    let host = Host::set_up("desk");
    host.topic("lantern");
    host.topic("atlas");
    host.fact("fact", "lantern/relay");
    let id = host.id("lantern/relay");

    assert_stored(
        &host.ok(&["rename", "lantern/relay", "relay-pin"]),
        "lantern/relay-pin",
    );
    for name in ["lantern/relay", "lantern/relay-pin"] {
        assert_eq!(host.id(name), id, "{name}");
        let shown = host.ok(&["show", name]);
        assert!(shown.contains("name = \"relay-pin\""), "{shown}");
    }
    assert_eq!(
        column(&host.ok(&["facts", "lantern"]), 2),
        ["lantern/relay-pin"]
    );

    let ending = ["end", "lantern", "retired", "Folded into the atlas"];
    assert_refused(
        &host.run(&ending),
        1,
        "worklog: lantern: still has 1 fact\n",
    );
    assert_eq!(
        column(&host.ok(&["topics"]), 1),
        ["atlas", "desk", "lantern"]
    );

    assert_stored(
        &host.ok(&["move", "lantern", "atlas", "lantern/relay"]),
        "atlas/relay-pin",
    );
    assert_eq!(host.id("atlas/relay-pin"), id);
    assert_eq!(host.ok(&["facts", "lantern"]), "");
    assert_eq!(
        column(&host.ok(&["facts", "atlas"]), 2),
        ["atlas/relay-pin"]
    );

    assert_stored(&host.ok(&ending), "lantern");
    assert_eq!(column(&host.ok(&["topics"]), 1), ["atlas", "desk"]);
    let ended = host.ok(&["topics", "--ended"]);
    let retired = ended.lines().nth(2).expect("the ended topic");
    assert!(
        retired.ends_with("  lantern  A thing  ended retired"),
        "{ended}"
    );
    assert_eq!(column(&host.ok(&["facts"]), 2), ["atlas/relay-pin"]);
}

#[test]
fn a_damaged_file_is_named_by_check_and_the_rest_of_the_store_still_reads() {
    let host = Host::stocked();
    host.settled();
    let topics = host.ok(&["topics"]);
    let relay = host.ok(&["show", "lantern/relay"]);
    let facts = host.ok(&["facts"]);
    assert_eq!(
        column(&facts, 2),
        ["lantern/fuse", "lantern/relay"],
        "{facts}"
    );
    let history = host.ok(&["history", "lantern/fuse"]);
    let version = &history[..12];
    assert!(is_hex(version, 12), "{history}");
    assert_eq!(host.ok(&["check"]), "0 problems, 0 notices, 0 forks\n");

    host.damaged(version);

    let checked = host.run(&["check"]);
    assert_eq!((checked.stderr.as_str(), checked.code), ("", Some(1)));
    let lines: Vec<&str> = checked.stdout.lines().collect();
    assert_eq!(lines.len(), 2, "{}", checked.stdout);
    assert!(lines[0].contains(&format!(": {version}: ")), "{}", lines[0]);
    assert_eq!(lines[1], "1 problem, 0 notices, 0 forks");

    let noted = |args: &[&str]| {
        let ran = host.run(args);
        assert_eq!(
            (ran.stderr.as_str(), ran.code),
            (ONE_UNREAD, Some(0)),
            "{args:?}"
        );
        ran.stdout
    };
    assert_eq!(
        noted(&["topics"]),
        topics.replace("(2 facts, 1 idea)", "(1 fact, 1 idea)")
    );
    assert_eq!(noted(&["show", "lantern/relay"]), relay);
    let left = noted(&["facts"]);
    assert_eq!(column(&left, 2), ["lantern/relay"], "{left}");
    assert_eq!(noted(&["facts", "lantern"]), left);
    assert_eq!(column(&noted(&["ideas"]), 2), ["lantern/dimmer"]);
}

#[test]
fn a_file_that_fails_to_open_costs_its_document_alone_and_check_names_it() {
    let host = Host::stocked();
    let facts = host.ok(&["facts"]);
    let found = host.ok(&["search", "four"]);
    let history = host.ok(&["history", "lantern/fuse"]);
    let lost = "0".repeat(64);
    let looped = (host.file_of(&history[..12])).with_file_name(format!("b3-{lost}.md"));
    std::os::unix::fs::symlink(&looped, &looped).unwrap();
    let why = "Too many levels of symbolic links";

    assert_eq!(host.ok(&["facts"]), facts);
    assert_eq!(host.ok(&["search", "four"]), found);
    host.ok(&["context"]);
    host.fact("fact", "lantern/switch");

    let checked = host.run(&["check"]);
    assert_eq!((checked.stderr.as_str(), checked.code), ("", Some(1)));
    let lines: Vec<&str> = checked.stdout.lines().collect();
    assert_eq!(lines.len(), 2, "{}", checked.stdout);
    let named = format!("lantern/fuse: {}: {why}", &lost[..12]);
    assert!(lines[0].contains(&named), "{}", lines[0]);
    assert_eq!(lines[1], "1 problem, 0 notices, 0 forks");

    let shown = host.run(&["show", "lantern/fuse"]);
    assert_eq!(shown.code, Some(0));
    let noted = format!("version {} does not read: {why}", &lost[..12]);
    assert!(shown.stderr.contains(&noted), "{}", shown.stderr);
    let renamed = host.run(&["rename", "lantern/fuse", "breaker"]);
    assert_eq!(renamed.code, Some(1));
    assert!(renamed.stderr.contains("cannot read"), "{}", renamed.stderr);
    let whys = &host.json(&["show", "lantern/fuse"])["unreadable"][0]["why"];
    assert_eq!(whys["type"], "io");
}

#[test]
fn a_directory_that_fails_to_list_costs_its_document_alone_and_check_names_it() {
    use std::os::unix::fs::PermissionsExt as _;

    let host = Host::stocked();
    let id = host.id("lantern/fuse");
    let history = host.ok(&["history", "lantern/fuse"]);
    let directory = host.file_of(&history[..12]).parent().unwrap().to_owned();
    let mode = |mode| fs::set_permissions(&directory, fs::Permissions::from_mode(mode)).unwrap();
    mode(0o000);
    // Root lists a directory whatever its mode.
    if fs::read_dir(&directory).is_ok() {
        return;
    }
    let ran: Vec<Ran> = [
        &["facts"][..],
        &["search", "four"],
        &["context"],
        &["rename", "lantern/relay", "relay-pin"],
        &["check"],
        &["show", &id[..8]],
        &["show", &id[..8], "--json"],
        &["rename", &id[..8], "breaker"],
    ]
    .iter()
    .map(|args| host.run(args))
    .collect();
    mode(0o755);
    let [facts, found, context, saved, checked, shown, json, renamed] = &ran[..] else {
        unreachable!()
    };

    let why = "its directory does not list: Permission denied";
    for went_on in [facts, found, context, saved] {
        assert_eq!(went_on.code, Some(0), "{}", went_on.stderr);
    }
    assert_eq!(column(&facts.stdout, 2), ["lantern/relay"]);
    assert_eq!((checked.stderr.as_str(), checked.code), ("", Some(1)));
    let lines: Vec<&str> = checked.stdout.lines().collect();
    assert_eq!(lines.len(), 2, "{}", checked.stdout);
    let named = format!("{}: {why}", &id[..8]);
    assert!(lines[0].contains(&named), "{}", lines[0]);
    assert_eq!(shown.code, Some(0));
    assert!(shown.stderr.contains(&named), "{}", shown.stderr);
    let json: Value = serde_json::from_str(&json.stdout).unwrap();
    assert_eq!(json["unreadable"][0]["version"], Value::Null);
    assert_eq!(json["unreadable"][0]["why"]["type"], "io");
    assert_eq!(renamed.code, Some(1));
    assert!(renamed.stderr.contains(&named), "{}", renamed.stderr);

    assert_eq!(
        column(&host.ok(&["facts"]), 2),
        ["lantern/fuse", "lantern/relay-pin"]
    );
    assert_eq!(host.ok(&["check"]), "0 problems, 0 notices, 0 forks\n");
}

#[test]
fn a_document_that_does_not_read_is_noted_wherever_it_may_be_missing() {
    let host = Host::stocked();
    let project = host.root.join("project");
    fs::create_dir(&project).unwrap();
    let history = host.ok(&["history", "atlas"]);
    let only = host.file_of(&history[..12]);
    fs::remove_file(&only).unwrap();
    std::os::unix::fs::symlink(&only, &only).unwrap();

    for listing in [
        &["topics"][..],
        &["facts"],
        &["search", "four"],
        &["topics", "--json"],
    ] {
        let ran = host.run(listing);
        assert_eq!(
            (ran.stderr.as_str(), ran.code),
            (ONE_UNREAD, Some(0)),
            "{listing:?}"
        );
    }
    let shown = host.run(&["show", "atlas"]);
    assert_eq!(shown.code, Some(1));
    assert_eq!(
        shown.stderr,
        format!("{ONE_UNREAD}worklog: atlas: names no document\n")
    );
    let opened = host.run_in(&project, &["context"]);
    assert_eq!((opened.stderr.as_str(), opened.code), ("", Some(0)));
    let first = opened.stdout.lines().next().unwrap();
    assert_eq!(
        format!("worklog: {first}\n"),
        ONE_UNREAD,
        "{}",
        opened.stdout
    );
    assert_eq!(host.json_in(&project, &["context"])["unread_count"], 1);

    let made = host.run(&["new", "topic", "atlas", "--json"]);
    assert_eq!((made.stderr.as_str(), made.code), (ONE_UNREAD, Some(0)));
    let opened = one_value(&made.stdout).expect("one value");
    fill(&opened, &[("summary = \"\"", "summary = \"A thing\"")]);
    let saved = host.run(&["save", "atlas"]);
    assert_eq!(saved.code, Some(0), "{}", saved.stderr);
    assert!(saved.stderr.contains(ONE_UNREAD), "{}", saved.stderr);

    let checked = host.run(&["check"]);
    assert_eq!((checked.stderr.as_str(), checked.code), ("", Some(1)));
    let quiet = Host::stocked().run(&["topics"]);
    assert_eq!(quiet.stderr, "");
}

#[test]
fn a_listing_trusts_an_unchanged_directory_and_check_reads_its_files() {
    let host = Host::stocked();
    let facts = host.ok(&["facts"]);
    let history = host.ok(&["history", "lantern/fuse"]);
    let version = &history[..12];
    host.settled();
    assert_eq!(host.ok(&["facts"]), facts);

    fs::write(host.file_of(version), "not a version\n").unwrap();
    assert_eq!(host.ok(&["facts"]), facts);
    let checked = host.run(&["check"]);
    assert_eq!((checked.stderr.as_str(), checked.code), ("", Some(1)));
    assert!(
        checked.stdout.contains(&format!(": {version}: ")),
        "{}",
        checked.stdout
    );
}

#[test]
fn the_check_page_reads_every_file_whatever_the_cache_holds() {
    let host = Host::stocked();
    let history = host.ok(&["history", "lantern/fuse"]);
    let version = &history[..12];
    host.settled();
    let facts = host.ok(&["facts"]);
    fs::write(host.file_of(version), "not a version\n").unwrap();
    assert_eq!(host.ok(&["facts"]), facts);

    let served = host.serve(&[]);
    let checked = served.page("/check");
    assert!(checked.contains(version), "{checked}");
}

#[test]
fn json_carries_the_labels_the_text_of_the_same_command_prints() {
    let text = Host::stocked();
    let json = Host::stocked();
    assert_eq!(text.id("lantern/relay"), json.id("lantern/relay"));

    for (args, at, count) in [
        (&["topics"][..], 1, 3),
        (&["facts", "lantern"], 2, 2),
        (&["search", "four"], 1, 3),
    ] {
        let printed = column(&text.ok(args), at);
        assert_eq!(printed.len(), count, "{args:?}");
        assert_eq!(labels(&json.json(args)), printed, "{args:?}");
        assert_eq!(labels(&text.json(args)), printed, "{args:?}");
    }

    for (args, count) in [
        (&["rename", "lantern/relay", "relay-pin"][..], 1),
        (
            &[
                "move",
                "lantern",
                "atlas",
                "lantern/relay-pin",
                "lantern/fuse",
            ],
            2,
        ),
    ] {
        let stored = text.ok(args);
        let printed: Vec<&str> = stored
            .split_inclusive('\n')
            .map(|line| halves(line).0)
            .collect();
        assert_eq!(printed.len(), count, "{args:?}");
        assert_eq!(labels(&json.json(args)), printed, "{args:?}");
    }
    assert_eq!(
        labels(&json.json(&["facts"])),
        column(&text.ok(&["facts"]), 2)
    );
}

#[test]
fn each_command_reads_what_the_one_before_it_wrote_on_either_machine() {
    let desk = Host::set_up("desk");
    desk.topic("lantern");
    let phone = desk.sharing("phone");

    desk.fact("fact", "lantern/relay");
    assert_stored(&phone.ok(&["verify", "lantern/relay"]), "lantern/relay");
    assert_stored(
        &desk.ok(&["rename", "lantern/relay", "relay-pin"]),
        "lantern/relay-pin",
    );
    phone.drafted(
        &["checkout", "lantern/relay-pin"],
        &[("Pin four", "Pin five")],
    );
    assert_stored(&phone.ok(&["save", "lantern/relay"]), "lantern/relay-pin");

    let history = desk.json(&["history", "lantern/relay-pin"]);
    assert_eq!(phone.json(&["history", "lantern/relay"]), history);
    let versions = history["versions"].as_array().expect("the versions");
    assert_eq!(versions.len(), 4, "{history}");
    let mut written = Vec::new();
    let mut parents: &[Value] = &[];
    for _ in versions {
        let next = versions
            .iter()
            .find(|version| version["parents"].as_array().map(Vec::as_slice) == Some(parents))
            .unwrap_or_else(|| panic!("a version after {parents:?}: {history}"));
        written.push(next["machine"]["label"].as_str().expect("a machine"));
        parents = std::slice::from_ref(&next["version"]);
        assert_eq!(next["head"], written.len() == versions.len(), "{history}");
    }
    assert_eq!(written, ["desk", "phone", "desk", "phone"], "{history}");

    for host in [&desk, &phone] {
        assert_eq!(host.ok(&["forks"]), "");
        assert_eq!(host.ok(&["check"]), "0 problems, 0 notices, 0 forks\n");
        let facts = host.ok(&["facts"]);
        assert!(
            facts.ends_with("  lantern/relay-pin  Pin five\n"),
            "{facts}"
        );
        assert_eq!(facts.lines().count(), 1, "{facts}");
    }
}

use super::*;

#[test]
fn a_claim_with_no_directory_takes_the_working_directory() {
    let host = Host::set_up("desk");
    host.topic("lantern");
    let project = host.home().join("projects/lantern");

    let claimed = host.ok_in(&project, &["claim", "lantern"]);
    assert_stored(&claimed, "lantern at ~/projects/lantern");
    let id = host.claim_of("lantern");
    assert_eq!(
        host.ok(&["where"]),
        format!("lantern  ~/projects/lantern  {id}\n")
    );
    assert_eq!(
        host.ok_in(&project, &["context"]),
        opened(&[LANTERN_HERE, DESK])
    );

    let unclaimed = host.ok_in(
        &host.home().join("projects"),
        &["unclaim", "lantern", "lantern"],
    );
    assert_stored(&unclaimed, "lantern at ~/projects/lantern");
    assert_eq!(host.ok(&["where"]), "");

    let again = host.ok(&["claim", "lantern", "projects/lantern"]);
    assert_stored(&again, "lantern at ~/projects/lantern");
    let again = host.claim_of("lantern");
    assert_ne!(again, id);
    assert_eq!(
        host.ok(&["where"]),
        format!("lantern  ~/projects/lantern  {again}\n")
    );
}

#[test]
fn a_session_opens_on_what_is_due_then_the_topics_of_its_directory() {
    let host = Host::stocked();
    let project = host.home().join("projects/lantern");
    host.ok_in(&project, &["claim", "lantern"]);
    host.followup("Check the driver");
    let due = host.due("Order a fuse", &[]);
    host.ok(&["new", "topic", "phone"]);

    let text = host.ok_in(&project, &["context"]);
    assert_eq!(
        text,
        opened(&[
            &format!("{DUE}due 2000-01-01  {due}  Order a fuse\n"),
            "1 draft left open on this machine — `worklog drafts`\n",
            "1 open followup not due — `worklog followups <topic>`\n",
            "lantern — claimed at ~/projects/lantern: A thing\n\
             \x20 fuse, relay\n\
             Ideas — unbuilt designs, settled or still open; opened like a fact:\n\
             \x20 dimmer\n",
            DESK,
        ])
    );
    assert_eq!(
        host.ok(&["show", "lantern/fuse"])
            .matches("Pin four")
            .count(),
        1
    );

    let whole = host.json_in(&project, &["context"]);
    assert_eq!(whole["topics"][0]["facts"][0]["label"], "lantern/fuse");
    assert_eq!(whole["due"][0]["row"]["summary"], "Order a fuse", "{whole}");
    assert_eq!(whole["draft_count"], 1, "{whole}");
}

#[test]
fn what_is_due_in_a_directory_is_listed_as_its_session_opens_on_it() {
    let host = Host::stocked();
    let project = host.home().join("projects/lantern");
    host.ok_in(&project, &["claim", "lantern"]);
    assert_eq!(host.ok_in(&project, &["due"]), "");
    assert_eq!(host.json_in(&project, &["due"]), Value::Array(Vec::new()));

    host.followup("Check the driver");
    let fuse = host.due("Order a fuse", &[]);
    let lens = host.followup("Fit the lens");
    host.ok(&["trigger", &lens, "touching", "lantern"]);
    let listed = format!(
        "due 2000-01-01  {fuse}  Order a fuse\n\
         touching lantern  {lens}  Fit the lens\n"
    );
    assert_eq!(host.ok_in(&project, &["due"]), listed);
    assert_eq!(host.ok(&["due", "projects/lantern"]), listed);
    assert_eq!(host.ok(&["due"]), "");
    let opened = host.ok_in(&project, &["context"]);
    assert!(opened.starts_with(&format!("{DUE}{listed}\n")), "{opened}");

    let due = host.json_in(&project, &["due"]);
    assert_eq!(due.as_array().map(Vec::len), Some(2), "{due}");
    assert_eq!(due, host.json_in(&project, &["context"])["due"]);
    assert_refused(&Host::new().run(&["due"]), 1, NOT_SET_UP);
}

#[test]
fn a_session_opens_on_what_is_due_under_a_part_of_its_topic() {
    let host = Host::stocked();
    let project = host.home().join("projects/lantern");
    host.ok_in(&project, &["claim", "lantern"]);
    let edges = "summary = \"A part\"\npart_of = [\"lantern\"]";
    host.drafted(&["new", "topic", "phone"], &[("summary = \"\"", edges)]);
    host.ok(&["save", "phone"]);
    let stored = host.ok(&[
        "new",
        "followup",
        "--topics",
        "phone",
        "--summary",
        "Charge the phone",
        "--look-again",
        "2000-01-01",
        "--why",
        "The cell ran flat",
    ]);
    let (id, _) = halves(&stored);

    let listed = format!("due 2000-01-01  {id}  Charge the phone\n");
    assert_eq!(host.ok_in(&project, &["due"]), listed);
    let opened = host.ok_in(&project, &["context"]);
    assert!(opened.starts_with(&format!("{DUE}{listed}\n")), "{opened}");
    assert!(!opened.contains("not due"), "{opened}");
    let whole = host.json_in(&project, &["context"]);
    assert_eq!(whole["due"][0]["row"]["summary"], "Charge the phone");
    assert_eq!(whole["open_count"], 0, "{whole}");
    assert_eq!(whole["topics"][0]["parts"][0]["open_count"], 1, "{whole}");
}

#[test]
fn a_session_over_an_empty_store_opens_on_the_machine_topic_alone() {
    let host = Host::set_up("desk");
    assert_eq!(host.ok(&["context"]), opened(&[DESK]));
    assert_eq!(
        host.ok_in(&host.root, &["context"]),
        opened(&[&unclaimed(&host.root), DESK])
    );
}

#[test]
fn a_directory_is_claimed_and_unclaimed_as_the_file_system_resolves_it() {
    let host = Host::set_up("desk");
    host.topic("lantern");
    let project = host.home().join("projects/lantern");
    std::os::unix::fs::symlink(&project, host.home().join("link")).unwrap();

    host.ok(&["claim", "lantern", "link"]);
    let placed = || {
        format!(
            "lantern  ~/projects/lantern  {}\n",
            host.claim_of("lantern")
        )
    };
    assert_eq!(host.ok(&["where"]), placed());
    assert_eq!(host.ok(&["context", "link"]), opened(&[LANTERN_HERE, DESK]));
    host.ok(&["unclaim", "lantern", "link"]);
    assert_eq!(host.ok(&["where"]), "");

    host.ok(&["claim", "lantern", "link/../projects/lantern"]);
    fs::remove_file(host.home().join("link")).unwrap();
    fs::remove_dir(&project).unwrap();
    let gone = host.run(&["where"]);
    assert_eq!(gone.code, Some(0));
    assert_eq!(gone.stdout, placed().replace('\n', "  missing\n"));
    assert_eq!(
        gone.stderr,
        "worklog: lantern: ~/projects/lantern is not on this machine; \
         `worklog unclaim lantern ~/projects/lantern` ends the claim\n"
    );
    host.ok(&["unclaim", "lantern", "projects/lantern"]);
    assert_eq!(host.ok(&["where"]), "");
}

#[test]
fn a_session_in_a_linked_directory_is_opened_by_the_claim_on_the_directory_itself() {
    let host = Host::set_up("desk");
    host.topic("lantern");
    let project = host.home().join("projects/lantern");
    fs::create_dir(project.join("case")).unwrap();
    std::os::unix::fs::symlink(&project, host.root.join("link")).unwrap();
    host.ok_in(&project, &["claim", "lantern"]);

    let here = opened(&[LANTERN_HERE, DESK]);
    let link = host.root.join("link");
    assert_eq!(host.ok(&["context", link.to_str().unwrap()]), here);
    assert_eq!(host.ok_in(&link.join("case"), &["context"]), here);
    assert_eq!(
        host.ok_in(&host.root, &["context", "link/case/later"]),
        here
    );
    assert_eq!(
        host.ok_in(&host.root, &["context"]),
        opened(&[&unclaimed(&host.root), DESK])
    );
}

#[test]
fn a_home_that_is_a_link_still_holds_what_is_under_it_in_the_home_form() {
    let host = Host::set_up("desk");
    host.topic("lantern");
    let real = host.root.join("real");
    fs::rename(host.home(), &real).unwrap();
    std::os::unix::fs::symlink(&real, host.home()).unwrap();

    host.ok_in(&real.join("projects/lantern"), &["claim", "lantern"]);
    let placed = format!(
        "lantern  ~/projects/lantern  {}\n",
        host.claim_of("lantern")
    );
    assert_eq!(host.ok(&["where"]), placed);
    assert_eq!(
        host.ok(&["context", "projects/lantern"]),
        opened(&[LANTERN_HERE, DESK])
    );
    let home = host.home();
    let through = home.join("projects/lantern");
    assert_stored(
        &host.ok(&["unclaim", "lantern", through.to_str().unwrap()]),
        "lantern at ~/projects/lantern",
    );
    assert_eq!(host.ok(&["where"]), "");
}

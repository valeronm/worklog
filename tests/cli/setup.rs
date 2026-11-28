use super::*;

#[test]
fn init_makes_the_machine_topic_and_a_second_init_is_refused() {
    let host = Host::new();
    let store = host.store();
    assert_eq!(host.init("desk", &store), "desk created\n");
    assert!(store.is_dir());
    assert_eq!(host.ok(&["topics"]), host.row("desk", "desk  A machine"));

    let again = host.run(&["init", "atlas", "--store", "elsewhere"]);
    assert_refused(
        &again,
        1,
        "worklog: this machine is already set up as desk\n",
    );
    assert!(!host.home().join("elsewhere").exists());
}

#[test]
fn init_alone_with_no_terminal_is_a_usage_error_naming_both_forms_with_arguments() {
    let host = Host::new();
    let before = snapshot(&host);
    let alone = host.run(&["init"]);
    assert_refused(
        &alone,
        2,
        "worklog: `init` alone asks its questions on a terminal. A machine is set up by its user, \
         who gives the directory of the store; without a terminal, `worklog init <NAME> --store \
         <DIR>` starts a new store and `worklog join <NAME> --store <DIR>` joins a shared one\n",
    );
    assert!(!host.root.join("next").exists());
    assert_eq!(snapshot(&host), before);
    assert_refused(&host.run(&["topics"]), 1, NOT_SET_UP);

    for half in [&["init", "desk"][..], &["init", "--store", "kept"]] {
        let ran = host.run(half);
        assert_eq!((ran.stdout.as_str(), ran.code), ("", Some(2)), "{half:?}");
        assert!(ran.stderr.starts_with("error: "), "{}", ran.stderr);
    }
    assert!(!host.home().join("kept").exists());
}

#[test]
fn init_refuses_a_directory_of_other_files_and_writes_nothing() {
    let host = Host::new();
    let project = host.home().join("projects/lantern");
    fs::write(project.join("notes.md"), "a person's own").unwrap();
    let before = snapshot(&host);

    let line = [
        "init",
        "desk",
        "--store",
        "projects/lantern",
        "--summary",
        "A machine",
    ];
    let refused = host.run(&line);
    assert_refused(
        &refused,
        1,
        &format!(
            "worklog: {}: is not empty and holds no store\n",
            project.display()
        ),
    );
    assert!(!host.root.join("next").exists());
    assert_eq!(snapshot(&host), before);
    assert_refused(&host.run(&["topics"]), 1, NOT_SET_UP);
}

#[test]
fn init_makes_a_store_in_a_directory_of_dot_named_entries_alone() {
    let host = Host::new();
    let synced = host.root.join("synced");
    fs::create_dir_all(synced.join(".stfolder")).unwrap();
    assert_eq!(host.init("desk", &synced), "desk created\n");
    assert_eq!(host.ok(&["topics"]), host.row("desk", "desk  A machine"));

    let phone = Host::new();
    let ignoring = phone.root.join("ignoring");
    fs::create_dir(&ignoring).unwrap();
    fs::write(ignoring.join(".stignore"), ".DS_Store\n").unwrap();
    assert_eq!(phone.init("phone", &ignoring), "phone created\n");

    let atlas = Host::new();
    let mixed = atlas.root.join("mixed");
    fs::create_dir_all(mixed.join(".stfolder")).unwrap();
    fs::write(mixed.join("notes.txt"), "a person's own").unwrap();
    let line = [
        "init",
        "atlas",
        "--store",
        mixed.to_str().unwrap(),
        "--summary",
        "A machine",
    ];
    let refused = atlas.run(&line);
    assert_refused(
        &refused,
        1,
        &format!(
            "worklog: {}: is not empty and holds no store\n",
            mixed.display()
        ),
    );
    assert!(!atlas.root.join("next").exists());
}

#[test]
fn a_second_host_is_bound_to_a_store_a_sync_tool_keeps_files_beside() {
    let desk = Host::set_up("desk");
    fs::create_dir(desk.store().join(".stfolder")).unwrap();
    fs::write(desk.store().join(".stignore"), ".DS_Store\n").unwrap();
    let phone = Host::new();
    let store = desk.store();
    let bound = phone.ok(&["join", "desk", "--store", store.to_str().unwrap()]);
    assert_eq!(bound, "desk joined\n");
    assert_eq!(phone.ok(&["topics"]), desk.ok(&["topics"]));
}

#[test]
fn init_refuses_a_store_that_holds_documents_and_names_join() {
    let desk = Host::set_up("desk");
    desk.settled();
    let phone = Host::new();
    let phone_before = snapshot_without_cache(&phone);
    let desk_before = snapshot(&desk);
    let store = desk.store();
    let line = [
        "init",
        "phone",
        "--store",
        store.to_str().unwrap(),
        "--summary",
        "A machine",
    ];
    let refused = phone.run(&line);
    assert_refused(
        &refused,
        1,
        "worklog: the store holds documents; `worklog join` sets this machine up with it\n",
    );
    assert_eq!(snapshot_without_cache(&phone), phone_before);
    assert_eq!(snapshot(&desk), desk_before);
    assert_refused(&phone.run(&["topics"]), 1, NOT_SET_UP);
}

#[test]
fn init_without_a_summary_makes_the_machine_topic_with_the_placeholder() {
    let host = Host::new();
    assert_eq!(
        host.ok(&["init", "desk", "--store", "kept"]),
        "desk created\n"
    );
    assert_eq!(
        host.ok(&["topics"]),
        host.row("desk", "desk  (summary not yet written)")
    );
}

#[test]
fn join_refuses_a_store_that_does_not_fit_what_it_is_told_and_writes_nothing() {
    let desk = Host::set_up("desk");
    desk.settled();
    let store = desk.store();
    let store = store.to_str().unwrap();
    let phone = Host::new();
    let empty = phone.root.join("empty");
    fs::create_dir(&empty).unwrap();
    let phone_before = snapshot_without_cache(&phone);
    let desk_before = snapshot(&desk);

    let nothing = phone.run(&["join", "desk", "--store", empty.to_str().unwrap()]);
    assert_refused(
        &nothing,
        1,
        "worklog: the store holds no documents; a shared store may not have synced yet; \
         `worklog init` starts a new store\n",
    );
    let lacking = phone.run(&["join", "phone", "--store", store]);
    assert_refused(
        &lacking,
        1,
        "worklog: the store holds no topic named phone; it may not have synced yet; \
         `--summary` makes a new machine topic\n",
    );
    let held = phone.run(&["join", "desk", "--store", store, "--summary", "A machine"]);
    assert_refused(
        &held,
        1,
        "worklog: desk is already in the store; without `--summary` this machine is set up as \
         desk\n",
    );
    assert_eq!(snapshot_without_cache(&phone), phone_before);
    assert_eq!(snapshot(&desk), desk_before);
    assert_refused(&phone.run(&["topics"]), 1, NOT_SET_UP);
}

#[test]
fn a_store_named_from_the_working_directory_is_kept_from_the_root() {
    let host = Host::new();
    let made = host.ok(&["init", "desk", "--store", "kept", "--summary", "A machine"]);
    assert_eq!(made, "desk created\n");
    assert!(host.home().join("kept").is_dir());
    let elsewhere = host.home().join("projects");
    assert_eq!(
        host.ok_in(&elsewhere, &["topics"]),
        host.row("desk", "desk  A machine")
    );
}

#[test]
fn a_command_before_init_is_refused() {
    let host = Host::new();
    for args in [&["topics"][..], &["new", "topic", "lantern"], &["check"]] {
        assert_refused(&host.run(args), 1, NOT_SET_UP);
    }
    assert_refused(&host.run(&["context"]), 0, NOT_SET_UP);
    let json = host.run(&["context", "--json"]);
    assert_eq!(json.stdout, "null\n");
    assert_eq!((json.stderr.as_str(), json.code), (NOT_SET_UP, Some(0)));
}

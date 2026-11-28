use std::path::Path;

use serde_json::{Map, Value, json};

use crate::cli::NAME;
use worklog_app::Failure;
use worklog_wiring::{Agent, HookFormat};

// A shell still interprets these inside double quotes.
const UNQUOTABLE: [char; 4] = ['"', '$', '\\', '`'];

fn refuse_binary(binary: &Path, reason: &str) -> Failure {
    Failure::at(binary.display(), reason)
}

fn spelled<'a>(binary: &'a str, homes: &[&Path]) -> (&'static str, &'a str) {
    for home in homes {
        if let Some(rest) = Path::new(binary)
            .strip_prefix(home)
            .ok()
            .and_then(Path::to_str)
        {
            return ("$HOME/", rest);
        }
    }
    ("", binary)
}

/// `binary` in double quotes for a shell to run, spelled with a leading `$HOME` under one of
/// `homes`; refuses a path that is not UTF-8 or holds one of `UNQUOTABLE`.
pub(in crate::cli) fn quoted(binary: &Path, homes: &[&Path]) -> Result<String, Failure> {
    let Some(text) = binary.to_str() else {
        return Err(refuse_binary(binary, "is not UTF-8"));
    };
    let (home, rest) = spelled(text, homes);
    if let Some(found) = rest.chars().find(|c| UNQUOTABLE.contains(c)) {
        return Err(refuse_binary(
            binary,
            &format!("holds {found:?}, which a shell command cannot quote"),
        ));
    }
    Ok(format!("\"{home}{rest}\""))
}

/// The command the hook runs for `binary`, quoted as `quoted` does; refuses also a path whose
/// command `runs_context` does not match.
pub(in crate::cli) fn command(
    binary: &Path,
    homes: &[&Path],
    hook_word: &str,
) -> Result<String, Failure> {
    let quoted = quoted(binary, homes)?;
    let command = format!("{quoted} context --hook {hook_word} 2>/dev/null || true");
    if !runs_context(&command) {
        return Err(misnamed(binary, "its hook is not found again"));
    }
    Ok(command)
}

pub(in crate::cli) fn misnamed(binary: &Path, or_else: &str) -> Failure {
    let reason = format!("the binary's file name must be {NAME}, or {or_else}");
    refuse_binary(binary, &reason)
}

fn agent_command(binary: &Path, agent: &Agent) -> Result<String, Failure> {
    command(binary, &agent.homes(), agent.hook_word())
}

/// `None` where `input`, what an agent gave its session hook, is not JSON or holds no text
/// under `key`.
pub(in crate::cli) fn text_under(input: &str, key: &str) -> Option<String> {
    let given: Value = serde_json::from_str(input).ok()?;
    given[key].as_str().map(str::to_owned)
}

/// The agent's working directory from a hook's JSON input: `cwd`, or the first entry of
/// `workspacePaths` when `cwd` is absent or empty.
pub(in crate::cli) fn working_directory(input: &str) -> Option<String> {
    let given: Value = serde_json::from_str(input).ok()?;
    [&given["cwd"], &given["workspacePaths"][0]]
        .into_iter()
        .find_map(|value| value.as_str().filter(|text| !text.is_empty()))
        .map(str::to_owned)
}

/// Wraps `text` in the JSON payload a named `SessionStart` hook prints on stdout, or `{}` when
/// `text` is empty.
pub(in crate::cli) fn inject_system_message(text: &str) -> String {
    if text.is_empty() {
        return "{}\n".to_owned();
    }
    let payload = json!({
        "injectSteps": [{
            "systemMessage": {
                "systemMessage": text
            }
        }]
    });
    let mut rendered = serde_json::to_string(&payload).expect("a JSON object");
    rendered.push('\n');
    rendered
}

fn handler(command: &str) -> Value {
    json!({ "type": "command", "command": command })
}

fn entry(command: &str) -> Value {
    json!({
        "hooks": [handler(command)]
    })
}

// `None` marks an operator, which ends the adjacency of the words around it.
fn words(command: &str) -> Vec<Option<String>> {
    let mut found = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    for c in command.chars() {
        let operator = ";|&()<>".contains(c);
        match quote {
            Some(open) if c == open => quote = None,
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c.is_whitespace() || operator => {
                if !word.is_empty() {
                    found.push(Some(std::mem::take(&mut word)));
                }
                if operator {
                    found.push(None);
                }
            }
            Some(_) | None => word.push(c),
        }
    }
    if !word.is_empty() {
        found.push(Some(word));
    }
    found
}

fn runs_context(command: &str) -> bool {
    words(command).windows(2).any(|pair| {
        matches!(pair, [Some(binary), Some(next)]
            if binary.rsplit('/').next() == Some(NAME) && next == "context")
    })
}

fn runs_context_hook(hook: &Value) -> bool {
    hook["command"].as_str().is_some_and(runs_context)
}

fn any_runs_context(session_start: &Value) -> bool {
    session_start["hooks"]
        .as_array()
        .is_some_and(|hooks| hooks.iter().any(runs_context_hook))
}

fn entries(root: &mut Value) -> Result<&mut Vec<Value>, String> {
    let object = root
        .as_object_mut()
        .ok_or("the top level is not an object")?;
    let hooks = object
        .entry("hooks")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or("`hooks` is not an object")?;
    hooks
        .entry("SessionStart")
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| "`hooks.SessionStart` is not an array".into())
}

fn merge(entries: &mut Vec<Value>, entry: Value) -> bool {
    if entries.iter().any(any_runs_context) {
        return false;
    }
    entries.push(entry);
    true
}

fn remove(entries: &mut Vec<Value>) -> bool {
    let before = entries.len();
    entries.retain(|group| !any_runs_context(group));
    entries.len() != before
}

fn keep_first(list: &mut Vec<Value>, owned: fn(&Value) -> bool) -> bool {
    let before = list.len();
    let mut found = false;
    list.retain(|item| !owned(item) || !std::mem::replace(&mut found, true));
    list.len() != before
}

// A group that runs `context` may hold a person's own keys and hooks beside that hook.
fn replace(entries: &mut Vec<Value>, command: &str) -> bool {
    let mut changed = keep_first(entries, any_runs_context);
    let hooks = entries
        .iter_mut()
        .find(|group| any_runs_context(group))
        .and_then(|group| group.get_mut("hooks"))
        .and_then(Value::as_array_mut);
    if let Some(hooks) = hooks {
        changed |= keep_first(hooks, runs_context_hook);
        if let Some(hook) = hooks.iter_mut().find(|hook| runs_context_hook(hook))
            && hook["command"] != command
        {
            hook["command"] = Value::from(command);
            changed = true;
        }
    }
    changed
}

fn pruned(mut root: Value) -> Value {
    if let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut)
        && hooks
            .get("SessionStart")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
    {
        hooks.remove("SessionStart");
        if hooks.is_empty()
            && let Some(object) = root.as_object_mut()
        {
            object.remove("hooks");
        }
    }
    root
}

fn named_object(root: &mut Value) -> Result<&mut Map<String, Value>, String> {
    let object = root
        .as_object_mut()
        .ok_or("the top level is not an object")?;
    for (name, spec) in object.iter() {
        let Some(spec) = spec.as_object() else {
            return Err(format!("`{name}` is not an object"));
        };
        if let Some(session_start) = spec.get("SessionStart")
            && !session_start.is_array()
        {
            return Err(format!("`{name}.SessionStart` is not an array"));
        }
    }
    Ok(object)
}

fn has_named(object: &Map<String, Value>) -> bool {
    object.values().any(|spec| {
        spec.get("SessionStart")
            .and_then(Value::as_array)
            .is_some_and(|handlers| handlers.iter().any(runs_context_hook))
    })
}

fn merge_named(object: &mut Map<String, Value>, command: &str) -> bool {
    if has_named(object) {
        return false;
    }
    let spec = object
        .entry(NAME)
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .expect("validated as an object");
    let handlers = spec
        .entry("SessionStart")
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .expect("validated as an array");
    handlers.push(handler(command));
    true
}

fn retain_named(object: &mut Map<String, Value>, mut keep: impl FnMut(&mut Value) -> bool) -> bool {
    let mut changed = false;
    object.retain(|_, spec| {
        let spec = spec.as_object_mut().expect("validated as an object");
        let Some(handlers) = spec.get_mut("SessionStart").and_then(Value::as_array_mut) else {
            return true;
        };
        let before = handlers.len();
        handlers.retain_mut(&mut keep);
        if handlers.len() == before {
            return true;
        }
        changed = true;
        if handlers.is_empty() {
            spec.remove("SessionStart");
        }
        !spec.is_empty()
    });
    changed
}

fn remove_named(object: &mut Map<String, Value>) -> bool {
    retain_named(object, |h| !runs_context_hook(h))
}

fn replace_named(object: &mut Map<String, Value>, command: &str) -> bool {
    let mut found = false;
    let mut updated = false;
    let pruned = retain_named(object, |h| {
        if !runs_context_hook(h) {
            return true;
        }
        if std::mem::replace(&mut found, true) {
            return false;
        }
        if h["command"] != command {
            h["command"] = Value::from(command);
            updated = true;
        }
        true
    });
    pruned || updated
}

fn edited(
    file: &Path,
    mut root: Value,
    change: impl FnOnce(&mut Vec<Value>) -> Result<bool, Failure>,
) -> Result<Option<Value>, Failure> {
    let entries = entries(&mut root).map_err(|reason| Failure::at(file.display(), reason))?;
    Ok(change(entries)?.then(|| pruned(root)))
}

fn edited_named(
    file: &Path,
    mut root: Value,
    change: impl FnOnce(&mut Map<String, Value>) -> Result<bool, Failure>,
) -> Result<Option<Value>, Failure> {
    let object = named_object(&mut root).map_err(|reason| Failure::at(file.display(), reason))?;
    Ok(change(object)?.then_some(root))
}

// A hooks file is a person's, not a result of a command.
fn text_of(root: &Value) -> String {
    let mut text = serde_json::to_string_pretty(root).expect("a value with text for keys");
    text.push('\n');
    text
}

fn planned(
    agent: &Agent,
    edit: impl FnOnce(&Path, Value) -> Result<Option<Value>, Failure>,
) -> Result<Option<String>, Failure> {
    let file = agent.hooks();
    let text = agent.read_hooks()?.unwrap_or_else(|| "{}".to_owned());
    let root = serde_json::from_str(&text)
        .map_err(|e| Failure::at(file.display(), format!("not readable as JSON, {e}")))?;
    Ok(edit(file, root)?.as_ref().map(text_of))
}

/// Reads the agent's hooks file and writes nothing: its text with the hook for `binary` added,
/// or `None` where a hook is there, and a refusal where it is not the shape of a hooks file.
pub(in crate::cli) fn installed(agent: &Agent, binary: &Path) -> Result<Option<String>, Failure> {
    let command = agent_command(binary, agent)?;
    planned(agent, |file, root| match agent.hook_format() {
        HookFormat::Grouped => edited(file, root, |entries| Ok(merge(entries, entry(&command)))),
        HookFormat::Named => edited_named(file, root, |object| Ok(merge_named(object, &command))),
    })
}

/// Reads the agent's hooks file and writes nothing: its text with the hook taken out, or `None`
/// where there is none.
pub(in crate::cli) fn uninstalled(agent: &Agent) -> Result<Option<String>, Failure> {
    planned(agent, |file, root| match agent.hook_format() {
        HookFormat::Grouped => edited(file, root, |entries| Ok(remove(entries))),
        HookFormat::Named => edited_named(file, root, |object| Ok(remove_named(object))),
    })
}

/// Reads the agent's hooks file and writes nothing: whether it holds a hook, and its text with
/// one hook, running `binary`, or `None` where that is what it holds; `binary` is asked for
/// only where a hook is there.
pub(in crate::cli) fn refreshed<'p>(
    agent: &Agent,
    binary: impl FnOnce() -> Result<&'p Path, Failure>,
) -> Result<(bool, Option<String>), Failure> {
    let mut held = false;
    let text = planned(agent, |file, root| match agent.hook_format() {
        HookFormat::Grouped => edited(file, root, |entries| {
            held = entries.iter().any(any_runs_context);
            if !held {
                return Ok(false);
            }
            Ok(replace(entries, &agent_command(binary()?, agent)?))
        }),
        HookFormat::Named => edited_named(file, root, |object| {
            held = has_named(object);
            if !held {
                return Ok(false);
            }
            Ok(replace_named(object, &agent_command(binary()?, agent)?))
        }),
    })?;
    Ok((held, text))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn made(binary: &str) -> String {
        command(Path::new(binary), &[Path::new("/home/desk")], "lantern").unwrap()
    }

    #[test]
    fn a_hook_s_input_gives_the_text_under_a_key_and_nothing_where_it_holds_none() {
        let given = r#"{"session_id": "s-1", "cwd": "/home/desk", "turn": 4}"#;
        assert_eq!(text_under(given, "session_id"), Some("s-1".to_owned()));
        assert_eq!(text_under(given, "turn"), None);
        assert_eq!(text_under(given, "source"), None);
        for input in ["", "not json", "[]"] {
            assert_eq!(text_under(input, "session_id"), None, "{input}");
        }
    }

    #[test]
    fn a_hook_s_working_directory_comes_from_cwd_or_the_first_workspace_path() {
        assert_eq!(
            working_directory(r#"{"cwd": "/home/desk/lantern", "workspacePaths": ["/other"]}"#),
            Some("/home/desk/lantern".to_owned())
        );
        assert_eq!(
            working_directory(r#"{"cwd": "", "workspacePaths": ["/home/desk/atlas"]}"#),
            Some("/home/desk/atlas".to_owned())
        );
        assert_eq!(
            working_directory(r#"{"workspacePaths": ["/home/desk/atlas", "/other"]}"#),
            Some("/home/desk/atlas".to_owned())
        );
        for input in [
            "",
            "not json",
            "{}",
            r#"{"cwd": "", "workspacePaths": []}"#,
            r#"{"workspacePaths": [""]}"#,
        ] {
            assert_eq!(working_directory(input), None, "{input}");
        }
    }

    #[test]
    fn a_named_hook_wraps_its_output_as_an_injected_system_message() {
        assert_eq!(inject_system_message(""), "{}\n");
        let wrapped = inject_system_message("lantern\natlas\n");
        assert!(wrapped.ends_with('\n'));
        let parsed: Value = serde_json::from_str(&wrapped).unwrap();
        assert_eq!(
            parsed,
            json!({
                "injectSteps": [{
                    "systemMessage": {
                        "systemMessage": "lantern\natlas\n"
                    }
                }]
            })
        );
    }

    fn probe() -> Value {
        entry(&made("/opt/bin/worklog"))
    }

    fn theirs() -> Value {
        json!({ "hooks": [{ "type": "command", "command": "date" }] })
    }

    fn applied(root: Value, change: impl FnOnce(&mut Vec<Value>) -> bool) -> Option<Value> {
        let file = Path::new("/home/desk/.codex/hooks.json");
        edited(file, root, |entries| Ok(change(entries))).unwrap()
    }

    fn merged(root: Value, entry: Value) -> Option<Value> {
        applied(root, |entries| merge(entries, entry))
    }

    fn removed(root: Value) -> Option<Value> {
        applied(root, remove)
    }

    fn replaced(root: Value, command: &str) -> Option<Value> {
        applied(root, |entries| replace(entries, command))
    }

    #[test]
    fn the_command_spells_a_binary_under_home_with_the_variable() {
        assert_eq!(
            made("/home/desk/.local/bin/worklog"),
            "\"$HOME/.local/bin/worklog\" context --hook lantern 2>/dev/null || true"
        );
        assert_eq!(
            made("/opt/bin/worklog"),
            "\"/opt/bin/worklog\" context --hook lantern 2>/dev/null || true"
        );
        assert_eq!(
            made("/home/deskette/worklog"),
            "\"/home/deskette/worklog\" context --hook lantern 2>/dev/null || true"
        );
        let linked = [Path::new("/home/link"), Path::new("/real/home")];
        assert_eq!(
            command(Path::new("/real/home/bin/worklog"), &linked, "lantern").unwrap(),
            "\"$HOME/bin/worklog\" context --hook lantern 2>/dev/null || true"
        );
    }

    #[test]
    fn a_command_made_for_any_quotable_path_is_one_the_recognition_finds() {
        let homes = [Path::new("/home/desk"), Path::new("/real/desk")];
        for binary in [
            "/opt/bin/worklog",
            "/atlas/my tools/worklog",
            "/atlas/a (b); c & d/worklog",
            "/atlas/it's/worklog",
            "/atlas/<in>|out/worklog",
            "/home/desk/.local/bin/worklog",
            "/home/desk/my tools/it's (x)/worklog",
            "/real/desk/bin/worklog",
        ] {
            let command = command(Path::new(binary), &homes, "lantern").unwrap();
            assert!(runs_context(&command), "{binary}: {command}");
            let root = merged(json!({}), entry(&command)).unwrap();
            assert_eq!(merged(root.clone(), entry(&command)), None);
            assert_eq!(replaced(root.clone(), &command), None, "{binary}");
            assert_eq!(removed(root), Some(json!({})), "{binary}");
        }
    }

    #[test]
    fn a_binary_the_command_could_not_quote_or_find_again_is_refused_by_name() {
        use std::os::unix::ffi::OsStrExt as _;
        let homes = [Path::new("/home/desk")];
        for (binary, reason) in [
            ("/opt/a\"b/worklog", "holds '\"'"),
            ("/opt/$x/worklog", "holds '$'"),
            ("/opt/a\\b/worklog", "holds '\\\\'"),
            ("/opt/a`b/worklog", "holds '`'"),
            ("/home/desk/$x/worklog", "holds '$'"),
            (
                "/opt/bin/worklog-0.3.0",
                "the binary's file name must be worklog",
            ),
            (
                "/opt/bin/worklog-old",
                "the binary's file name must be worklog",
            ),
            ("/opt/bin/worklo", "the binary's file name must be worklog"),
            (
                "/opt/bin/worklog (deleted)",
                "the binary's file name must be worklog",
            ),
            (
                "/opt/worklog/bin/other",
                "the binary's file name must be worklog",
            ),
        ] {
            let Err(Failure::Refused(why)) = command(Path::new(binary), &homes, "lantern") else {
                panic!("{binary} must be refused");
            };
            assert!(why.starts_with(&format!("{binary}: ")), "{why}");
            assert!(why.contains(reason), "{why}");
        }
        let odd = Path::new(std::ffi::OsStr::from_bytes(b"/opt/\xff/worklog"));
        let Err(Failure::Refused(why)) = command(odd, &homes, "lantern") else {
            panic!("a path that is not UTF-8 must be refused");
        };
        assert!(why.ends_with("is not UTF-8"), "{why}");
    }

    #[test]
    fn the_shell_runs_the_command_that_was_made() {
        use std::os::unix::fs::PermissionsExt as _;
        let kept = tempfile::tempdir().unwrap();
        let home = std::fs::canonicalize(kept.path()).unwrap().join("home");
        for (directory, spelled_with_home) in [
            (home.join("my tools"), true),
            (home.join("bin"), true),
            (kept.path().join("apart (a); b/it's"), false),
        ] {
            fs::create_dir_all(&directory).unwrap();
            let script = directory.join("worklog");
            fs::write(
                &script,
                "#!/bin/sh\n[ \"$1\" = context ] && touch \"$(dirname \"$0\")/marker\"\n",
            )
            .unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            let command = command(&script, &[home.as_path()], "lantern").unwrap();
            assert_eq!(command.contains("$HOME/"), spelled_with_home, "{command}");
            let status = std::process::Command::new("sh")
                .arg("-c")
                .arg(&command)
                .env("HOME", &home)
                .status()
                .unwrap();
            assert!(status.success(), "{command}");
            assert!(directory.join("marker").is_file(), "{command}");
        }
    }

    #[test]
    fn recognizes_the_hook_by_the_binary_s_exact_name_however_it_is_spelled() {
        for ours in [
            "worklog context",
            "/opt/bin/worklog context",
            "\"$HOME/.local/bin/worklog\" context 2>/dev/null || true",
            "'/opt/bin/worklog' context",
            "\"/opt/bin/worklog\" context",
            "worklog context;",
            "worklog context>/dev/null",
            "(worklog context)",
            "FOO=1 worklog context",
            "exec worklog context",
            "worklog context||true",
            "worklog worklog context",
            "exec worklog context 2>/dev/null || true",
            "\"/atlas/my tools/worklog\" context",
            "'/atlas/my tools/worklog' context 2>/dev/null",
            "echo worklog context",
        ] {
            assert!(runs_context(ours), "{ours}");
        }
        for theirs in [
            "worklog-old context",
            "\"$HOME/.local/bin/worklog-old\" context 2>/dev/null || true",
            "worklog-0.2 context",
            "worklogish context",
            "worklo context",
            "/opt/bin/worklo context",
            "worklog check",
            "worklog",
            "echo worklog; echo context",
            "mylog context",
            "/opt/worklog/bin/other context",
            "worklog check context",
            "worklog; context",
            "command -v worklog && context",
            "worklog | context",
            "\"/a/b worklog\" context",
            "\"/atlas/my tools/worklog context",
        ] {
            assert!(!runs_context(theirs), "{theirs}");
        }
    }

    #[test]
    fn merges_once_and_after_what_is_there() {
        let root = merged(json!({}), probe()).expect("gained");
        assert_eq!(root["hooks"]["SessionStart"].as_array().unwrap().len(), 1);
        assert_eq!(merged(root, probe()), None);
        let both = json!({"hooks": {"SessionStart": [theirs()]}});
        let root = merged(both, probe()).expect("gained");
        assert_eq!(root["hooks"]["SessionStart"], json!([theirs(), probe()]));
    }

    #[test]
    fn another_binary_s_hook_is_not_this_one() {
        for theirs in ["worklog-old context", "worklo context"] {
            let other = json!({ "hooks": [{ "type": "command", "command": theirs }] });
            let root = merged(json!({"hooks": {"SessionStart": [other.clone()]}}), probe())
                .expect("gained");
            assert_eq!(
                root["hooks"]["SessionStart"],
                json!([other.clone(), probe()])
            );
            let root = removed(root).expect("lost");
            assert_eq!(root, json!({"hooks": {"SessionStart": [other]}}));
        }
    }

    #[test]
    fn removes_only_the_hook_and_what_merging_made() {
        let root = merged(json!({"hooks": {"Stop": []}}), probe()).expect("gained");
        let root = removed(root).expect("lost");
        assert_eq!(root, json!({"hooks": {"Stop": []}}));
        assert_eq!(removed(root), None);
        assert_eq!(removed(json!({})), None);
        let root = merged(json!({"model": "x"}), probe()).expect("gained");
        assert_eq!(removed(root), Some(json!({"model": "x"})));
        let both = json!({"hooks": {"SessionStart": [theirs(), probe()]}});
        let root = removed(both).expect("lost");
        assert_eq!(root, json!({"hooks": {"SessionStart": [theirs()]}}));
    }

    #[test]
    fn replaces_the_command_in_place_and_only_when_it_differs() {
        let stale = entry(&made("/old/worklog"));
        let root = json!({"hooks": {"SessionStart": [stale, theirs()], "Stop": []}});
        let root = replaced(root, &made("/opt/bin/worklog")).expect("replaced");
        assert_eq!(
            root,
            json!({"hooks": {"SessionStart": [probe(), theirs()], "Stop": []}})
        );
        let command = made("/opt/bin/worklog");
        assert_eq!(replaced(root, &command), None);
        assert_eq!(replaced(json!({}), &command), None);
        assert_eq!(replaced(json!({"hooks": {"Stop": []}}), &command), None);
    }

    #[test]
    fn a_refresh_keeps_what_a_person_added_to_the_group() {
        let old = made("/old/worklog");
        let new = made("/opt/bin/worklog");
        let group = json!({
            "matcher": "startup",
            "hooks": [
                {"type": "command", "command": "date"},
                {"type": "command", "command": old, "timeout": 5},
            ],
        });
        let root = json!({"hooks": {"SessionStart": [group]}});
        let root = replaced(root, &new).expect("replaced");
        assert_eq!(
            root["hooks"]["SessionStart"],
            json!([{
                "matcher": "startup",
                "hooks": [
                    {"type": "command", "command": "date"},
                    {"type": "command", "command": new, "timeout": 5},
                ],
            }])
        );
        assert_eq!(replaced(root, &new), None);
    }

    #[test]
    fn a_refresh_leaves_one_owned_hook_in_the_group_it_keeps() {
        let new = made("/opt/bin/worklog");
        let group = json!({
            "hooks": [
                {"type": "command", "command": made("/old/worklog")},
                {"type": "command", "command": "date"},
                {"type": "command", "command": "worklog context"},
                {"type": "command", "command": new},
            ],
        });
        let root = json!({"hooks": {"SessionStart": [group]}});
        let root = replaced(root, &new).expect("replaced");
        assert_eq!(
            root["hooks"]["SessionStart"],
            json!([{
                "hooks": [
                    {"type": "command", "command": new},
                    {"type": "command", "command": "date"},
                ],
            }])
        );
        assert_eq!(replaced(root, &new), None);
    }

    #[test]
    fn two_owned_groups_become_one_and_the_others_stay() {
        let old = made("/old/worklog");
        let new = made("/opt/bin/worklog");
        let by_hand = json!({"matcher": "startup", "hooks": [{"type": "command", "command": "worklog context"}]});
        let root = json!({"hooks": {"SessionStart": [by_hand, theirs(), entry(&old)]}});
        let root = replaced(root, &new).expect("replaced");
        assert_eq!(
            root["hooks"]["SessionStart"],
            json!([
                {"matcher": "startup", "hooks": [{"type": "command", "command": new}]},
                theirs(),
            ])
        );
        let same = json!({"hooks": {"SessionStart": [entry(&new), entry(&new)]}});
        let root = replaced(same, &new).expect("one dropped");
        assert_eq!(root["hooks"]["SessionStart"], json!([entry(&new)]));
    }

    mod on_disk {
        use std::fs;

        use super::*;
        use worklog_wiring::agents;

        fn claude(home: &Path) -> Agent {
            fs::create_dir_all(home.join(".claude")).unwrap();
            let home = home.as_os_str().to_owned();
            let variable = move |name: &str| (name == "HOME").then(|| home.clone());
            agents(&variable).unwrap().remove(0)
        }

        fn binary(home: &Path) -> std::path::PathBuf {
            home.join(".local/bin/worklog")
        }

        fn written(agent: &Agent, planned: Result<Option<String>, Failure>) -> bool {
            let planned = planned.unwrap();
            if let Some(text) = &planned {
                agent.write_hooks(text).unwrap();
            }
            planned.is_some()
        }

        fn install(agent: &Agent, binary: &Path) -> bool {
            written(agent, installed(agent, binary))
        }

        fn refresh(agent: &Agent, binary: &Path) -> bool {
            written(agent, refreshed(agent, || Ok(binary)).map(|(_, text)| text))
        }

        fn uninstall(agent: &Agent) -> bool {
            written(agent, uninstalled(agent))
        }

        #[test]
        fn an_absent_file_is_an_empty_object_and_the_hook_is_written_pretty_with_the_variable() {
            let kept = tempfile::tempdir().unwrap();
            let agent = claude(kept.path());
            assert!(install(&agent, &binary(kept.path())));
            let text = fs::read_to_string(agent.hooks()).unwrap();
            assert_eq!(
                text,
                concat!(
                    "{\n  \"hooks\": {\n    \"SessionStart\": [\n      {\n        \"hooks\": [\n",
                    "          {\n            \"type\": \"command\",\n",
                    "            \"command\": \"\\\"$HOME/.local/bin/worklog\\\" context --hook claude 2>/dev/null || true\"\n",
                    "          }\n        ]\n      }\n    ]\n  }\n}\n"
                )
            );
            assert!(!install(&agent, &binary(kept.path())));
        }

        #[test]
        fn install_refresh_and_uninstall_say_whether_they_wrote() {
            let kept = tempfile::tempdir().unwrap();
            let agent = claude(kept.path());
            assert!(!refresh(&agent, &binary(kept.path())));
            assert!(!uninstall(&agent));
            assert!(!agent.hooks().exists());
            assert!(install(&agent, Path::new("/old/worklog")));
            assert!(refresh(&agent, &binary(kept.path())));
            assert!(!refresh(&agent, &binary(kept.path())));
            assert!(uninstall(&agent));
            assert_eq!(fs::read_to_string(agent.hooks()).unwrap(), "{}\n");
            assert!(!uninstall(&agent));
        }

        #[test]
        fn a_file_that_cannot_be_edited_is_refused_with_its_path_and_left_as_it_was() {
            for text in [
                "{ not json",
                "",
                "[]\n",
                "{\"hooks\": 1}",
                "{\"hooks\":   {\"SessionStart\": {}}}",
            ] {
                let kept = tempfile::tempdir().unwrap();
                let agent = claude(kept.path());
                fs::write(agent.hooks(), text).unwrap();
                let binary = binary(kept.path());
                for result in [
                    installed(&agent, &binary),
                    refreshed(&agent, || Ok(&binary)).map(|(_, text)| text),
                    uninstalled(&agent),
                ] {
                    let Err(Failure::Refused(why)) = result else {
                        panic!("{text:?} must be refused");
                    };
                    assert!(
                        why.starts_with(&agent.hooks().display().to_string()),
                        "{why}"
                    );
                }
                assert_eq!(fs::read_to_string(agent.hooks()).unwrap(), text);
            }
        }

        #[test]
        fn a_binary_that_makes_no_command_is_refused_where_its_command_would_be_written() {
            let kept = tempfile::tempdir().unwrap();
            let agent = claude(kept.path());
            fs::write(agent.hooks(), "{}").unwrap();
            let others = ["/opt/bin/other", "/opt/a\"b/worklog"].map(Path::new);
            for other in others {
                assert!(matches!(installed(&agent, other), Err(Failure::Refused(_))));
                assert_eq!(refreshed(&agent, || Ok(other)), Ok((false, None)));
            }
            assert!(install(&agent, &binary(kept.path())));
            for other in others {
                let Err(Failure::Refused(why)) = refreshed(&agent, || Ok(other)) else {
                    panic!("{} must be refused", other.display());
                };
                assert!(why.starts_with(&format!("{}: ", other.display())), "{why}");
            }
        }

        #[test]
        fn what_the_file_holds_beside_the_hook_survives_in_its_order() {
            let kept = tempfile::tempdir().unwrap();
            let agent = claude(kept.path());
            fs::write(
                agent.hooks(),
                "{\"zeta\": 1, \"hooks\": {\"Stop\": []}, \"alpha\": 2}",
            )
            .unwrap();
            assert!(install(&agent, &binary(kept.path())));
            let text = fs::read_to_string(agent.hooks()).unwrap();
            assert!(text.find("zeta") < text.find("hooks"));
            assert!(text.find("hooks") < text.find("alpha"));
            assert!(uninstall(&agent));
            let root: Value =
                serde_json::from_str(&fs::read_to_string(agent.hooks()).unwrap()).unwrap();
            assert_eq!(root, json!({"zeta": 1, "hooks": {"Stop": []}, "alpha": 2}));
        }

        fn antigravity(home: &Path) -> Agent {
            fs::create_dir_all(home.join(".gemini/config")).unwrap();
            let home = home.as_os_str().to_owned();
            let variable = move |name: &str| (name == "HOME").then(|| home.clone());
            agents(&variable).unwrap().remove(2)
        }

        #[test]
        fn a_named_hooks_file_is_installed_refreshed_and_uninstalled_preserving_the_rest() {
            let kept = tempfile::tempdir().unwrap();
            let agent = antigravity(kept.path());
            let bin = binary(kept.path());
            assert!(!refresh(&agent, &bin));
            assert!(!uninstall(&agent));
            assert!(!agent.hooks().exists());

            assert!(install(&agent, &bin));
            let text = fs::read_to_string(agent.hooks()).unwrap();
            assert_eq!(
                text,
                concat!(
                    "{\n  \"worklog\": {\n    \"SessionStart\": [\n      {\n",
                    "        \"type\": \"command\",\n",
                    "        \"command\": \"\\\"$HOME/.local/bin/worklog\\\" context --hook antigravity 2>/dev/null || true\"\n",
                    "      }\n    ]\n  }\n}\n"
                )
            );
            assert!(!install(&agent, &bin));
            assert!(!refresh(&agent, &bin));

            assert!(uninstall(&agent));
            assert_eq!(fs::read_to_string(agent.hooks()).unwrap(), "{}\n");
            assert!(!uninstall(&agent));
        }

        #[test]
        fn a_named_hooks_file_keeps_other_hooks_deduplicates_on_refresh_and_prunes_empty_entries() {
            let kept = tempfile::tempdir().unwrap();
            let agent = antigravity(kept.path());
            let bin = binary(kept.path());
            let expected =
                "\"$HOME/.local/bin/worklog\" context --hook antigravity 2>/dev/null || true";
            let before = json!({
                "lint": {
                    "PreToolUse": [{"matcher": "run_command", "hooks": [{"type": "command", "command": "date"}]}]
                },
                "custom": {
                    "enabled": true,
                    "SessionStart": [
                        {"type": "command", "command": "date"},
                        {"type": "command", "command": "/old/worklog context", "timeout": 5},
                        {"type": "command", "command": "worklog context"}
                    ]
                },
                "worklog": {
                    "SessionStart": [
                        {"type": "command", "command": "/other/worklog context"}
                    ]
                }
            });
            fs::write(agent.hooks(), before.to_string()).unwrap();

            assert!(!install(&agent, &bin));
            assert!(refresh(&agent, &bin));
            let after: Value =
                serde_json::from_str(&fs::read_to_string(agent.hooks()).unwrap()).unwrap();
            assert_eq!(
                after,
                json!({
                    "lint": {
                        "PreToolUse": [{"matcher": "run_command", "hooks": [{"type": "command", "command": "date"}]}]
                    },
                    "custom": {
                        "enabled": true,
                        "SessionStart": [
                            {"type": "command", "command": "date"},
                            {"type": "command", "command": expected, "timeout": 5}
                        ]
                    }
                })
            );
            assert!(!refresh(&agent, &bin));

            assert!(uninstall(&agent));
            let after: Value =
                serde_json::from_str(&fs::read_to_string(agent.hooks()).unwrap()).unwrap();
            assert_eq!(
                after,
                json!({
                    "lint": {
                        "PreToolUse": [{"matcher": "run_command", "hooks": [{"type": "command", "command": "date"}]}]
                    },
                    "custom": {
                        "enabled": true,
                        "SessionStart": [
                            {"type": "command", "command": "date"}
                        ]
                    }
                })
            );
        }

        #[test]
        fn a_named_hooks_file_of_another_shape_is_refused_with_its_path_and_left_as_it_was() {
            for text in [
                "{ not json",
                "[]\n",
                "{\"lint\": 1}",
                "{\"lint\": {\"SessionStart\": {}}}",
            ] {
                let kept = tempfile::tempdir().unwrap();
                let agent = antigravity(kept.path());
                fs::write(agent.hooks(), text).unwrap();
                let bin = binary(kept.path());
                for result in [
                    installed(&agent, &bin),
                    refreshed(&agent, || Ok(&bin)).map(|(_, text)| text),
                    uninstalled(&agent),
                ] {
                    let Err(Failure::Refused(why)) = result else {
                        panic!("{text:?} must be refused");
                    };
                    assert!(
                        why.starts_with(&agent.hooks().display().to_string()),
                        "{why}"
                    );
                }
                assert_eq!(fs::read_to_string(agent.hooks()).unwrap(), text);
            }
        }
    }
}

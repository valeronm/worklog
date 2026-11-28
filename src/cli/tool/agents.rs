use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::sandbox::Edit;
use super::skill::SKILL;
use super::{hook, sandbox};
use crate::cli::args::{AgentsAction, Shell};
use crate::cli::json::Pinned;
use crate::cli::render::{Output, Render, Stopped, output};
use crate::cli::{Environment, NAME, complete};
use worklog_app::Failure;
use worklog_wiring::Agent;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(in crate::cli) struct Placed {
    pub written: Vec<String>,
}

pub(in crate::cli) fn lines(written: &[String]) -> String {
    written
        .iter()
        .flat_map(|path| [path.as_str(), "\n"])
        .collect()
}

impl Render for Placed {
    fn text(&self) -> String {
        lines(&self.written)
    }
}

#[derive(Default)]
pub(in crate::cli) struct Done {
    pub(in crate::cli) written: Vec<String>,
    pub(in crate::cli) notes: Vec<String>,
}

impl Done {
    pub(in crate::cli) fn wrote(&mut self, path: &Path) {
        self.written.push(path.display().to_string());
    }

    // An edit is made from the file as it stands just before its write.
    fn hooks(
        &mut self,
        agent: &Agent,
        edit: impl FnOnce(&Agent) -> Result<Option<String>, Failure>,
    ) -> Result<bool, Failure> {
        let Some(text) = edit(agent)? else {
            return Ok(false);
        };
        self.wrote(&agent.write_hooks(&text)?);
        Ok(true)
    }

    fn config(
        &mut self,
        agent: &Agent,
        edit: impl FnOnce(&Agent) -> Result<Option<Edit>, Failure>,
    ) -> Result<(), Failure> {
        let Some(Edit {
            config,
            text,
            grants,
        }) = edit(agent)?
        else {
            return Ok(());
        };
        if let Some(root) = grants {
            worklog_wiring::make_drafts(&root)?;
        }
        self.wrote(&agent.write_config(&config, &text)?);
        Ok(())
    }

    pub(in crate::cli) fn ended<T: Render + Serialize + Pinned>(
        self,
        ended: Result<(), Failure>,
        json: bool,
        value: impl FnOnce(Vec<String>) -> T,
    ) -> Result<Output, Stopped> {
        // The notes are given under `json` too, since the value printed there carries none.
        let mut done = output(&value(self.written), json);
        done.notes.extend(self.notes);
        match ended {
            Ok(()) => Ok(done),
            Err(failure) => Err(Stopped {
                done: Some(done),
                failure,
            }),
        }
    }
}

fn unfound(environment: &Environment) -> Result<Option<String>, Failure> {
    let binary = environment.binary()?;
    Ok((!environment.found_as(OsStr::new(NAME))).then(|| {
        format!(
            "{}: not the {NAME} that PATH finds, which is the one an agent runs",
            binary.display()
        )
    }))
}

pub(in crate::cli) fn unoffered(environment: &Environment) -> Option<String> {
    let why = unfound(environment).ok().flatten()?;
    Some(format!(
        "{why}; `{NAME} agents install` sets the agents up once it is"
    ))
}

fn present(known: Vec<Agent>) -> Result<Vec<Agent>, Failure> {
    let names: Vec<&str> = known.iter().map(Agent::name).collect();
    let present: Vec<Agent> = known.into_iter().filter(Agent::is_present).collect();
    if present.is_empty() {
        let (last, first) = names.split_last().expect("agents the tool knows");
        let joined = if first.is_empty() {
            (*last).to_owned()
        } else {
            format!("{} or {last}", first.join(", "))
        };
        return Err(Failure::Refused(format!(
            "no {joined} home on this machine"
        )));
    }
    Ok(present)
}

/// The agents present on this host, by name; none on a host with no home directory.
pub(in crate::cli) fn present_names(
    environment: &Environment,
) -> Result<Vec<&'static str>, Failure> {
    if worklog_wiring::homes(environment.variable)?.is_empty() {
        return Ok(Vec::new());
    }
    let known = worklog_wiring::agents(environment.variable)?;
    let present = known.iter().filter(|agent| agent.is_present());
    Ok(present.map(Agent::name).collect())
}

// Every agent's hooks file and config is read and edited in memory before the first write.
fn checked(
    agents: &[Agent],
    hooks: impl Fn(&Agent) -> Result<Option<String>, Failure>,
    config: impl Fn(&Agent) -> Result<Option<Edit>, Failure>,
) -> Result<(), Failure> {
    for agent in agents {
        hooks(agent)?;
        config(agent)?;
    }
    Ok(())
}

/// An install with every refusal behind it: the binary's path is known, is the one `PATH` finds
/// and makes a command, an agent is present, and each hooks file and config was edited in
/// memory.
pub(in crate::cli) struct Placing {
    agents: Vec<Agent>,
    binary: PathBuf,
    drafts: PathBuf,
}

impl Placing {
    pub(in crate::cli) fn on_this_host(environment: &Environment) -> Result<Placing, Failure> {
        if let Some(why) = unfound(environment)? {
            return Err(Failure::Refused(why));
        }
        let binary = environment.binary()?.to_owned();
        let agents = present(worklog_wiring::agents(environment.variable)?)?;
        let drafts = worklog_wiring::drafts(environment.variable)?;
        let placing = Placing {
            agents,
            binary,
            drafts,
        };
        checked(
            &placing.agents,
            |agent| placing.hooks(agent),
            |agent| placing.config(agent),
        )?;
        Ok(placing)
    }

    fn hooks(&self, agent: &Agent) -> Result<Option<String>, Failure> {
        hook::installed(agent, &self.binary)
    }

    fn config(&self, agent: &Agent) -> Result<Option<Edit>, Failure> {
        sandbox::installed(agent, &self.drafts)
    }

    pub(in crate::cli) fn install_into(&self, done: &mut Done) -> Result<(), Failure> {
        for agent in &self.agents {
            done.wrote(&agent.write_skill(SKILL)?);
            if let Some(rule) = agent.write_rule()? {
                done.wrote(&rule);
            }
            done.config(agent, |agent| self.config(agent))?;
            if !done.hooks(agent, |agent| self.hooks(agent))? {
                done.notes.push(format!(
                    "{}: a SessionStart hook already runs {NAME} context",
                    agent.hooks().display()
                ));
            }
        }
        Ok(())
    }
}

/// A refresh planned and not yet written: each hooks file and config was edited in memory.
pub(in crate::cli) struct Refreshing {
    refreshed: Vec<Refreshed>,
    drafts: PathBuf,
    fish: Option<Fish>,
}

struct Fish {
    file: PathBuf,
    line: String,
}

struct Refreshed {
    agent: Agent,
    skill: Option<String>,
    /// Whether the skill or the hook is there, as on a host set up before the rule or the root
    /// existed.
    installed: bool,
}

impl Refreshed {
    fn config(&self, drafts: &Path) -> Result<Option<Edit>, Failure> {
        if self.installed {
            sandbox::installed(&self.agent, drafts)
        } else {
            Ok(None)
        }
    }
}

impl Refreshing {
    /// `None`, with a note in `done`, when an agent holds the skill or the hook, or `fish`, the
    /// file fish's completions go in, is given, and this binary is not the one `PATH` finds.
    pub(in crate::cli) fn on_this_host(
        environment: &Environment,
        fish: Option<PathBuf>,
        done: &mut Done,
    ) -> Result<Option<Refreshing>, Failure> {
        let agents = worklog_wiring::agents(environment.variable)?;
        let drafts = worklog_wiring::drafts(environment.variable)?;
        let refreshed = |agent: Agent| {
            let skill = agent.read_skill()?;
            let (holds_hook, _) = hook::refreshed(&agent, || environment.binary())?;
            let refreshed = Refreshed {
                installed: skill.is_some() || holds_hook,
                agent,
                skill,
            };
            refreshed.config(&drafts)?;
            Ok(refreshed)
        };
        let refreshed: Vec<Refreshed> = agents
            .into_iter()
            .map(refreshed)
            .collect::<Result<_, Failure>>()?;
        let there = fish.is_some() || refreshed.iter().any(|refreshed| refreshed.installed);
        if there && let Some(why) = unfound(environment)? {
            done.notes.push(format!("{why}; nothing is refreshed"));
            return Ok(None);
        }
        let fish = match fish {
            Some(file) => fish_line(environment, done)?.map(|line| Fish { file, line }),
            None => None,
        };
        Ok(Some(Refreshing {
            refreshed,
            drafts,
            fish,
        }))
    }

    pub(in crate::cli) fn write_into(
        &self,
        environment: &Environment,
        done: &mut Done,
    ) -> Result<(), Failure> {
        for refreshed in &self.refreshed {
            let agent = &refreshed.agent;
            if (refreshed.skill.as_deref()).is_some_and(|held| held != SKILL) {
                done.wrote(&agent.write_skill(SKILL)?);
            }
            if let Some(rule) = agent.refresh_rule(refreshed.installed)? {
                done.wrote(&rule);
            }
            done.config(agent, |_| refreshed.config(&self.drafts))?;
            done.hooks(agent, |agent| {
                Ok(hook::refreshed(agent, || environment.binary())?.1)
            })?;
        }
        if let Some(Fish { file, line }) = &self.fish {
            worklog_wiring::write_completions(file, line)?;
            done.wrote(file);
        }
        Ok(())
    }
}

// A binary whose path is unknown or cannot be quoted is refused before the first write.
fn fish_line(environment: &Environment, done: &mut Done) -> Result<Option<String>, Failure> {
    let binary = environment.binary()?;
    if !complete::runs_as_the_command(binary) {
        done.notes.push(format!(
            "{}: fish's completions are not written, since the binary's file name is not {NAME}",
            binary.display()
        ));
        return Ok(None);
    }
    let homes = worklog_wiring::homes(environment.variable)?;
    let homes: Vec<&Path> = homes.iter().map(PathBuf::as_path).collect();
    complete::registration(Shell::Fish, binary, &homes).map(Some)
}

fn refresh_into(environment: &Environment, done: &mut Done) -> Result<(), Failure> {
    if let Some(refreshing) = Refreshing::on_this_host(environment, None, done)? {
        refreshing.write_into(environment, done)?;
    }
    Ok(())
}

/// `on_this_host` refuses before anything is written, unless the binary is the one `PATH` finds
/// and each hooks file and config edits cleanly in memory.
pub(in crate::cli) struct Uninstalling {
    agents: Vec<Agent>,
    drafts: PathBuf,
}

impl Uninstalling {
    pub(in crate::cli) fn on_this_host(environment: &Environment) -> Result<Uninstalling, Failure> {
        if let Some(why) = unfound(environment)? {
            return Err(Failure::Refused(why));
        }
        let agents = worklog_wiring::agents(environment.variable)?;
        let drafts = worklog_wiring::drafts(environment.variable)?;
        let uninstalling = Uninstalling { agents, drafts };
        checked(&uninstalling.agents, hook::uninstalled, |agent| {
            uninstalling.config(agent)
        })?;
        Ok(uninstalling)
    }

    fn config(&self, agent: &Agent) -> Result<Option<Edit>, Failure> {
        sandbox::uninstalled(agent, &self.drafts)
    }

    pub(in crate::cli) fn uninstall_into(&self, done: &mut Done) -> Result<(), Failure> {
        for agent in &self.agents {
            if let Some(dir) = agent.remove_skill()? {
                done.wrote(&dir);
            }
            if let Some(rule) = agent.remove_rule()? {
                done.wrote(&rule);
            }
            done.config(agent, |agent| self.config(agent))?;
            done.hooks(agent, hook::uninstalled)?;
        }
        Ok(())
    }
}

pub(in crate::cli) fn run(
    action: AgentsAction,
    environment: &Environment,
    json: bool,
) -> Result<Output, Stopped> {
    let mut done = Done::default();
    let ended = match action {
        AgentsAction::Install => {
            Placing::on_this_host(environment).and_then(|placing| placing.install_into(&mut done))
        }
        AgentsAction::Refresh => refresh_into(environment, &mut done),
        AgentsAction::Uninstall => Uninstalling::on_this_host(environment)
            .and_then(|uninstalling| uninstalling.uninstall_into(&mut done)),
    };
    done.ended(ended, json, |written| Placed { written })
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::fs;

    use super::*;
    use crate::cli::tests::{Process, environment, scratch};

    fn found(home: &Path, binary: &Path) -> impl Fn(&str) -> Option<OsString> + use<> {
        let process = Process::of(Some(home), Some(binary.to_path_buf())).found();
        move |name: &str| process.variable(name)
    }

    #[test]
    fn an_edit_to_a_hooks_file_after_the_install_was_planned_is_kept() {
        let (_kept, root) = scratch_with_claude();
        let home = root.join("home");
        let binary = root.join("bin").join(NAME);
        let variable = found(&home, &binary);
        let environment = Environment {
            binary: Some(binary.clone()),
            ..environment(&variable)
        };
        let placing = Placing::on_this_host(&environment).unwrap();
        let hooks = home.join(".claude").join("settings.json");
        fs::write(&hooks, "{\"theme\": \"dark\"}\n").unwrap();
        placing.install_into(&mut Done::default()).unwrap();
        themed_with_a_hook_running(&hooks, &binary);
    }

    #[test]
    fn an_edit_to_a_hooks_file_after_the_refresh_was_planned_is_kept() {
        let (_kept, root) = scratch_with_claude();
        let home = root.join("home");
        let binary = root.join("bin").join(NAME);
        let variable = found(&home, &binary);
        let installed = Environment {
            binary: Some(binary),
            ..environment(&variable)
        };
        let placing = Placing::on_this_host(&installed).unwrap();
        placing.install_into(&mut Done::default()).unwrap();
        let moved = root.join("bench").join(NAME);
        let variable = found(&home, &moved);
        let environment = Environment {
            binary: Some(moved.clone()),
            ..environment(&variable)
        };
        let refreshing = Refreshing::on_this_host(&environment, None, &mut Done::default())
            .unwrap()
            .expect("a refresh from the binary PATH finds");
        let hooks = home.join(".claude").join("settings.json");
        darkened(&hooks);
        refreshing
            .write_into(&environment, &mut Done::default())
            .unwrap();
        themed_with_a_hook_running(&hooks, &moved);
    }

    #[test]
    fn an_edit_to_a_hooks_file_after_the_uninstall_was_planned_is_kept() {
        let (_kept, root) = scratch_with_claude();
        let home = root.join("home");
        let binary = root.join("bin").join(NAME);
        let variable = found(&home, &binary);
        let environment = Environment {
            binary: Some(binary),
            ..environment(&variable)
        };
        let placing = Placing::on_this_host(&environment).unwrap();
        placing.install_into(&mut Done::default()).unwrap();
        let uninstalling = Uninstalling::on_this_host(&environment).unwrap();
        let hooks = home.join(".claude").join("settings.json");
        darkened(&hooks);
        uninstalling.uninstall_into(&mut Done::default()).unwrap();
        assert_eq!(json_at(&hooks), serde_json::json!({"theme": "dark"}));
    }

    fn scratch_with_claude() -> (tempfile::TempDir, PathBuf) {
        let (kept, root) = scratch();
        fs::create_dir_all(root.join("home/.claude")).unwrap();
        (kept, root)
    }

    fn json_at(path: &Path) -> serde_json::Value {
        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
    }

    fn darkened(hooks: &Path) {
        let mut edited = json_at(hooks);
        edited["theme"] = "dark".into();
        fs::write(hooks, edited.to_string()).unwrap();
    }

    fn themed_with_a_hook_running(hooks: &Path, binary: &Path) {
        let written = json_at(hooks);
        assert_eq!(written["theme"], "dark");
        let command = &written["hooks"]["SessionStart"][0]["hooks"][0]["command"];
        let runs = format!("\"{}\" context", binary.display());
        assert!(
            command
                .as_str()
                .is_some_and(|command| command.starts_with(&runs)),
            "{written}"
        );
    }

    #[test]
    fn a_result_is_its_paths_one_to_a_line() {
        let written = vec!["/home/desk/a".to_owned(), "/home/desk/b".to_owned()];
        assert_eq!(Placed { written }.text(), "/home/desk/a\n/home/desk/b\n");
        assert_eq!(
            Placed {
                written: Vec::new()
            }
            .text(),
            ""
        );
    }
}

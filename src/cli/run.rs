use std::path::Path;

use serde::Serialize;

use super::args::{ChangeCommand, Command, DraftCommand, ListCommand, NewWhat, ReadCommand};
use super::json::Pinned;
use super::render::{
    Bodies, EachBody, Found, Listed, Output, Refusals, Render, Stopped, output, output_as,
    output_or_stopped, unread_note,
};
use super::{Environment, exit_code, said};
use worklog_app::followup::{NewFollowup, TriggerArg};
use worklog_app::proposal::NewProposal;
use worklog_app::search::Query;
use worklog_app::show::Linkers;
use worklog_app::{
    Deps, Failure, ReadDeps, activity, amend, bulk, check, claim, context, draft, dream, followup,
    fork, list, proposal, save, search, show, usage,
};
use worklog_domain::usage::Agent;
use worklog_schema::{Category, Date, KindOf, Reason};

fn directory(environment: &Environment, given: Option<&Path>) -> Result<String, Failure> {
    let path = match given {
        Some(given) => environment.joined(given)?,
        None => environment.working()?.to_path_buf(),
    };
    path.into_os_string()
        .into_string()
        .map_err(|path| Failure::Usage(format!("{}: is not UTF-8", Path::new(&path).display())))
}

fn claimed(
    environment: &Environment,
    dir: Option<&Path>,
    anywhere: bool,
) -> Result<Option<String>, Failure> {
    if anywhere {
        return Ok(None);
    }
    directory(environment, dir).map(Some)
}

fn agent(word: &str) -> Agent {
    match word {
        "none" => Agent::None,
        name => Agent::Named(name.to_owned()),
    }
}

fn trigger<'a>(when: &'a str, what: Option<&'a str>) -> Result<TriggerArg<'a>, Failure> {
    let Some(what) = what else {
        return Err(Failure::Usage(
            "a trigger is `<date> <why>` or `touching <topic>`".to_owned(),
        ));
    };
    Ok(match when {
        "touching" => TriggerArg::Touching(what),
        on => TriggerArg::LookAgain { on, why: what },
    })
}

fn opened(deps: &Deps, json: bool, new: &draft::New) -> Result<Output, Failure> {
    Ok(output(&draft::new(deps, new)?, json))
}

fn new(
    deps: &Deps,
    environment: &Environment,
    json: bool,
    what: &NewWhat,
) -> Result<Output, Stopped> {
    Ok(match what {
        NewWhat::Topic { name } => opened(deps, json, &draft::New::Topic { name })?,
        NewWhat::Fact { address } => opened(
            deps,
            json,
            &draft::New::Fact {
                address,
                idea: false,
            },
        )?,
        NewWhat::Idea { address } => opened(
            deps,
            json,
            &draft::New::Fact {
                address,
                idea: true,
            },
        )?,
        NewWhat::Entry { name, date } => opened(
            deps,
            json,
            &draft::New::Entry {
                name,
                date: date.as_deref(),
            },
        )?,
        NewWhat::Followup {
            topics,
            summary,
            body,
            body_file,
            look_again,
            why,
            touching,
            entry,
            about,
        } => {
            let topics: Vec<&str> = topics.iter().map(String::as_str).collect();
            let trigger = match (look_again, why, touching) {
                (Some(on), Some(why), _) => Some(TriggerArg::LookAgain { on, why }),
                (_, _, Some(topic)) => Some(TriggerArg::Touching(topic)),
                _ => None,
            };
            let filed = (body_file.as_deref())
                .map(|path| environment.given_text(path))
                .transpose()?;
            let what = NewFollowup {
                topics: &topics,
                summary: summary.as_deref(),
                body: body.as_deref().or(filed.as_deref()),
                entry: entry.as_deref(),
                about: about.as_deref(),
                trigger,
            };
            output_or_stopped(followup::new_followup(deps, &what), json)?
        }
        NewWhat::Proposal {
            topics,
            job,
            about,
            summary,
            body,
            body_file,
        } => {
            let topics: Vec<&str> = topics.iter().map(String::as_str).collect();
            let filed = (body_file.as_deref())
                .map(|path| environment.given_text(path))
                .transpose()?;
            let what = NewProposal {
                topics: &topics,
                job: *job,
                summary: summary.as_deref(),
                body: body.as_deref().or(filed.as_deref()),
                about: about.as_deref(),
            };
            output_or_stopped(proposal::new_proposal(deps, &what), json)?
        }
    })
}

fn drafted(
    deps: &Deps,
    environment: &Environment,
    json: bool,
    command: &DraftCommand,
) -> Result<Output, Stopped> {
    Ok(match command {
        DraftCommand::New { what } => new(deps, environment, json, what)?,
        DraftCommand::Checkout { target } => output(&draft::checkout(deps, target)?, json),
        DraftCommand::Save { target } => output(&save::save(deps, target)?, json),
        DraftCommand::Discard { target } => output(&draft::discard(deps, target)?, json),
        DraftCommand::Resolve { target } => output(&fork::resolve(deps, target)?, json),
    })
}

fn changed(
    deps: &Deps,
    environment: &Environment,
    json: bool,
    command: &ChangeCommand,
) -> Result<Output, Stopped> {
    let note = |note: &Option<String>| note.clone().unwrap_or_default();
    let ended = |target: &str, reason: &str, said: &Option<String>, by: Option<&str>| {
        Ok(output(
            &amend::end(deps, target, reason, &note(said), by)?,
            json,
        ))
    };
    let written = match command {
        ChangeCommand::Rename { target, name } => amend::rename(deps, target, name)?,
        ChangeCommand::Move { from, to, targets } => {
            let targets: Vec<&str> = targets.iter().map(String::as_str).collect();
            return output_or_stopped(bulk::move_to(deps, &targets, from, to), json);
        }
        ChangeCommand::Verify { fact } => amend::verify(deps, fact)?,
        ChangeCommand::End {
            target,
            reason,
            note: said,
            by,
        } => return ended(target, reason, said, by.as_deref()),
        ChangeCommand::Reopen { target } => amend::reopen(deps, target)?,
        ChangeCommand::Done {
            followup,
            note: said,
        } => return ended(followup, Reason::Done.word(), said, None),
        ChangeCommand::Drop {
            followup,
            note: said,
        } => return ended(followup, Reason::Dropped.word(), said, None),
        ChangeCommand::Trigger {
            followup,
            when,
            what,
        } => followup::set_trigger(deps, followup, &trigger(when, what.as_deref())?)?,
        ChangeCommand::Claim {
            topic,
            dir,
            anywhere,
        } => {
            let directory = claimed(environment, dir.as_deref(), *anywhere)?;
            claim::claim(deps, topic, directory.as_deref())?
        }
        ChangeCommand::Unclaim {
            topic,
            dir,
            anywhere,
        } => {
            let directory = claimed(environment, dir.as_deref(), *anywhere)?;
            claim::unclaim(deps, topic, directory.as_deref())?
        }
    };
    Ok(output(&written, json))
}

// Several targets are each shown or refused, so one that names nothing costs no second call.
fn shown(
    deps: &ReadDeps,
    json: bool,
    targets: &[String],
    ended: bool,
    body: bool,
) -> Result<Output, Stopped> {
    let linkers = match (body, ended) {
        (true, _) => Linkers::None,
        (false, false) => Linkers::Live,
        (false, true) => Linkers::EndedToo,
    };
    let addresses: Vec<&str> = targets.iter().map(String::as_str).collect();
    let mut each = show::show_each(deps, &addresses, linkers)?;
    if let [_] = each[..] {
        let shown = each.remove(0)?;
        return Ok(if body {
            output_as(&shown, &Bodies(&shown), json)
        } else {
            output(&shown, json)
        });
    }
    let (mut shown, mut failures) = (Vec::new(), Vec::new());
    for one in each {
        match one {
            Ok(one) => shown.push(one),
            Err(failure) => failures.push(failure),
        }
    }
    let mut done = if body {
        output_as(&shown, &EachBody(&shown), json)
    } else {
        output(&shown, json)
    };
    // The worst failure is the call's, whatever the order its targets came in.
    let Some(worst) = failures.iter().map(exit_code).max() else {
        return Ok(done);
    };
    let at = failures
        .iter()
        .rposition(|failure| exit_code(failure) == worst);
    let failure = failures.remove(at.unwrap_or_default());
    done.notes.extend(failures.iter().map(said));
    Err(Stopped {
        done: Some(done),
        failure,
    })
}

fn read(
    deps: &ReadDeps,
    environment: &Environment,
    json: bool,
    command: &ReadCommand,
) -> Result<Output, Stopped> {
    Ok(match command {
        ReadCommand::Show {
            targets,
            ended,
            body,
        } => return shown(deps, json, targets, *ended, *body),
        ReadCommand::History { target } => output(&show::history(deps, target)?, json),
        ReadCommand::Diff { target, other } => {
            output(&show::diff(deps, target, other.as_deref())?, json)
        }
        ReadCommand::Log { n, machine } => {
            output(&search::log(deps, *n, machine.as_deref())?, json)
        }
        ReadCommand::Search {
            term,
            regex,
            topic,
            ended,
            brief,
            n,
        } => {
            let query = Query {
                term,
                regex: *regex,
                topic: topic.as_deref(),
                ended: *ended,
            };
            let matched = search::search(deps, &query)?;
            let hits = Some(matched.len());
            let (kept, left_out) = search::capped(matched, n.unwrap_or(usize::MAX));
            let found = Found {
                hits: &kept,
                brief: *brief,
                left_out: &left_out,
            };
            Output {
                hits,
                ..output_as(&kept, &found, json)
            }
        }
        ReadCommand::Context { dir, .. } => {
            let directory = directory(environment, dir.as_deref())?;
            output(&context::context(deps, &directory)?, json)
        }
        ReadCommand::Due { dir } => {
            let directory = directory(environment, dir.as_deref())?;
            output(&context::due(deps, &directory)?, json)
        }
        ReadCommand::Activity { topic, year } => {
            output(&activity::activity(deps, topic.as_deref(), *year)?, json)
        }
        ReadCommand::Check => output(&check::check(deps)?, json),
        ReadCommand::Dream { job, unit, since } => {
            match dream::asked(deps, job.zip(unit.as_deref()), since.as_deref())? {
                dream::Asked::Index(index) => output(&index, json),
                dream::Asked::Topic(packet) => output(&packet, json),
                dream::Asked::Session(packet) => output(&packet, json),
            }
        }
        ReadCommand::Usage {
            machine,
            since,
            agent,
            refused,
        } => {
            let by = agent.as_deref().map(self::agent);
            let counts = usage::usage(deps, machine.as_deref(), since.as_deref(), by)?;
            if *refused {
                output_as(&counts, &Refusals(&counts), json)
            } else {
                output(&counts, json)
            }
        }
    })
}

fn cut<R>(mut rows: Vec<R>, n: Option<usize>) -> (Vec<R>, usize) {
    let left_out = rows.len().saturating_sub(n.unwrap_or(usize::MAX));
    rows.truncate(rows.len() - left_out);
    (rows, left_out)
}

fn listing<R>(
    mut rows: Vec<R>,
    created: fn(&R) -> Date,
    newest: bool,
    of: Category,
    n: Option<usize>,
    json: bool,
) -> Output
where
    Vec<R>: Render + Serialize + Pinned,
    for<'a> Listed<'a, R>: Render,
{
    if newest {
        list::newest_first(&mut rows, created);
    }
    let (rows, left_out) = cut(rows, n);
    let listed = Listed {
        rows: &rows,
        by_created: newest,
        of,
        left_out,
    };
    output_as(&rows, &listed, json)
}

fn listed(deps: &ReadDeps, json: bool, command: &ListCommand) -> Result<Output, Failure> {
    Ok(match command {
        ListCommand::Drafts => output(&worklog_app::drafts::drafts(deps)?, json),
        ListCommand::Topics { topic, ended } => {
            output(&list::topics(deps, topic.as_deref(), *ended)?, json)
        }
        ListCommand::Facts {
            topic,
            ended,
            newest,
            n,
        } => {
            let facts = list::facts(deps, topic.as_deref(), *ended)?;
            let of = Category::Kind(KindOf::Fact);
            listing(facts, |fact| fact.created, *newest, of, *n, json)
        }
        ListCommand::Ideas {
            topic,
            ended,
            newest,
            n,
        } => {
            let ideas = list::ideas(deps, topic.as_deref(), *ended)?;
            listing(
                ideas,
                |idea| idea.created,
                *newest,
                Category::Idea,
                *n,
                json,
            )
        }
        ListCommand::Entries {
            topic,
            on,
            n,
            ended,
        } => {
            let entries = list::entries(deps, topic.as_deref(), on.as_deref(), *ended)?;
            let of = Category::Kind(KindOf::Entry);
            listing(entries, |entry| entry.date, false, of, *n, json)
        }
        ListCommand::Followups {
            about,
            ended,
            newest,
            n,
        } => {
            let followups = list::followups(deps, about.as_deref(), *ended)?;
            let of = Category::Kind(KindOf::Followup);
            listing(
                followups,
                |followup| followup.created,
                *newest,
                of,
                *n,
                json,
            )
        }
        ListCommand::Proposals {
            topic,
            job,
            ended,
            newest,
            n,
        } => {
            let proposals = list::proposals(deps, topic.as_deref(), *job, *ended)?;
            let of = Category::Kind(KindOf::Proposal);
            listing(
                proposals,
                |proposal| proposal.created,
                *newest,
                of,
                *n,
                json,
            )
        }
        ListCommand::Where { topic, machine } => output(
            &list::where_(deps, topic.as_deref(), machine.as_deref())?,
            json,
        ),
        ListCommand::Forks => output(&list::forks(deps)?, json),
    })
}

fn answered(
    deps: &Deps,
    environment: &Environment,
    json: bool,
    command: &Command,
) -> Result<Output, Stopped> {
    Ok(match command {
        Command::Draft(command) => drafted(deps, environment, json, command)?,
        Command::Change(command) => changed(deps, environment, json, command)?,
        Command::Read(command) => read(&deps.read(), environment, json, command)?,
        Command::List(command) => listed(&deps.read(), json, command)?,
    })
}

/// A command that read the store notes on stderr the documents that do not read, under
/// `json` too, whose results have no field for them. `check` and `context` report them
/// themselves.
pub(super) fn run(
    deps: &Deps,
    environment: &Environment,
    json: bool,
    command: &Command,
) -> Result<Output, Stopped> {
    let answer = answered(deps, environment, json, command);
    if matches!(
        command,
        Command::Read(ReadCommand::Check | ReadCommand::Context { .. })
    ) {
        return answer;
    }
    let Some(note) = unread_note(deps.read().store.unread_count()) else {
        return answer;
    };
    match answer {
        Ok(mut output) => {
            output.notes.push(note);
            Ok(output)
        }
        Err(mut stopped) => {
            let done = stopped.done.get_or_insert_with(Output::default);
            done.notes.push(note);
            Err(stopped)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::cli::NAME;
    use crate::cli::args::{Cli, Invoked};
    use crate::cli::render::{CONTEXT_BYTES, DUE, assert_fits};
    use crate::cli::tests::environment;
    use worklog_app::testing::{
        World, claim_fields, entry, fact, followup, fork, proposal_by, topic, world_with_atlas,
    };
    use worklog_domain::id::DocumentId;
    use worklog_domain::ports::Usage as _;
    use worklog_domain::testing::ran;

    const PROJECT: &str = "/home/desk/projects/lantern";

    struct Fixture {
        world: World,
        lantern: DocumentId,
    }

    impl Fixture {
        fn new() -> Fixture {
            let (mut world, lantern, _) = world_with_atlas();
            world.host.set_home(Some("/home/desk".to_owned()));
            world.host.link("/home/desk/link", PROJECT);
            Fixture { world, lantern }
        }

        fn run_in(&self, cwd: Option<&str>, line: &[&str]) -> Result<Output, Failure> {
            let cli = Cli::parsed([&[NAME], line].concat()).expect("a command");
            let Invoked::Run(command) = &cli.command else {
                panic!("{line:?} returns no result");
            };
            let environment = Environment {
                cwd: cwd.map(PathBuf::from),
                ..environment(&|_| None)
            };
            run(&self.world.deps(), &environment, cli.json, command)
                .map_err(|stopped| stopped.failure)
        }

        fn run(&self, line: &[&str]) -> Result<Output, Failure> {
            self.run_in(Some(PROJECT), line)
        }

        fn text_in(&self, cwd: &str, line: &[&str]) -> String {
            let output = self.run_in(Some(cwd), line).unwrap_or_else(|failure| {
                panic!("{line:?} failed: {failure}");
            });
            assert_eq!((output.exit, output.notes.len()), (0, 0), "{line:?}");
            output.text
        }

        fn text(&self, line: &[&str]) -> String {
            self.text_in(PROJECT, line)
        }

        fn stored(&self, line: &[&str], label: &str) {
            let text = self.text(line);
            let version = text
                .strip_prefix(&format!("{label} "))
                .and_then(|rest| rest.strip_suffix('\n'))
                .unwrap_or_else(|| panic!("{line:?} printed {text:?}"));
            assert_eq!(version.len(), 12, "{text}");
        }

        fn claim(&self, cwd: &str, line: &[&str]) -> DocumentId {
            let stored = self.text_in(cwd, &[line, &["--json"]].concat());
            let stored: serde_json::Value = serde_json::from_str(&stored).expect("one value");
            let id = stored["document"].as_str().expect("a claim's id");
            DocumentId::parse(id).expect("a whole id")
        }

        fn claimed(&self, cwd: &str, line: &[&str]) -> String {
            self.claim(cwd, line).short().to_owned()
        }

        fn followup(&self, rest: &str) -> String {
            let id = followup(&self.world, &[&self.lantern], "Check the driver", rest);
            id.short().to_owned()
        }
    }

    fn usage(result: Result<Output, Failure>) -> String {
        match result {
            Err(Failure::Usage(text)) => text,
            other => panic!("expected a usage failure, got {other:?}"),
        }
    }

    fn refused(result: Result<Output, Failure>) -> String {
        match result {
            Err(Failure::Refused(text)) => text,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn dream_prints_the_index_whose_packet_commands_read_its_window() {
        let fixture = Fixture::new();
        entry(&fixture.world, "2026-10-01", "wiring", &[&fixture.lantern]);
        let index = fixture.text(&["dream", "--since", "2026-10-01"]);
        assert!(
            index.starts_with("hygiene  2026-10-01 to 2026-10-09\n"),
            "{index}"
        );
        let command = (index.split('`').nth(1))
            .and_then(|command| command.strip_prefix("worklog "))
            .unwrap_or_else(|| panic!("a packet command in {index}"));
        assert_eq!(command, "dream hygiene lantern --since 2026-10-01");
        let packet = fixture.text(&command.split(' ').collect::<Vec<_>>());
        assert!(packet.contains("\nentries\n2026-10-01  "), "{packet}");
        assert_eq!(
            usage(fixture.run(&["dream", "--since", "2026-10-10"])),
            "`2026-10-10` is after today"
        );
    }

    #[test]
    fn dream_needs_a_day_for_the_index_and_a_topic_s_packet_and_a_unit_with_a_job() {
        let fixture = Fixture::new();
        assert_eq!(
            usage(fixture.run(&["dream"])),
            "the index needs `--since <day>`"
        );
        assert_eq!(
            usage(fixture.run(&["dream", "hygiene", "lantern"])),
            "a hygiene packet needs `--since <day>`"
        );
        let line: &[&str] = &["dream", "hygiene", "--since", "2026-10-01"];
        let Err(error) = Cli::parsed([&[NAME], line].concat()) else {
            panic!("{line:?} parsed");
        };
        assert_eq!(
            error.kind(),
            clap::error::ErrorKind::MissingRequiredArgument
        );
    }

    #[test]
    fn dream_lists_a_session_whose_packet_command_prints_what_it_changed() {
        let fixture = Fixture::new();
        let run = worklog_domain::usage::Invocation {
            session: Some(worklog_domain::testing::lamp_session()),
            arguments: vec!["relay".to_owned()],
            ..worklog_domain::testing::ran(&fixture.world.machine(), "save", "2026-10-02")
        };
        fixture.world.usage.record(&run).unwrap();
        let index = fixture.text(&["dream", "--since", "2026-10-01"]);
        let command = (index.split('`').nth(1))
            .and_then(|command| command.strip_prefix("worklog "))
            .unwrap_or_else(|| panic!("a packet command in {index}"));
        assert_eq!(command, "dream capture s-1");
        let packet = fixture.text(&command.split(' ').collect::<Vec<_>>());
        assert!(
            packet.ends_with("\nchanges\n2026-10-02T10:00:00+01:00  save  relay\n"),
            "{packet}"
        );
    }

    #[test]
    fn a_move_a_store_problem_stops_prints_what_it_stored_before_it_fails() {
        let Fixture { world, lantern } = Fixture::new();
        fact(&world, &lantern, "relay", "");
        fact(&world, &lantern, "fuse", "");
        let world = world.counted();
        world.store.puts_left.set(Some(1));
        let line = ["move", "lantern", "atlas", "lantern/relay", "lantern/fuse"];
        let cli = Cli::parsed([&[NAME], &line[..]].concat()).expect("a command");
        let Invoked::Run(command) = &cli.command else {
            panic!("{line:?} returns no result");
        };
        let stopped = run(&world.deps(), &environment(&|_| None), false, command).unwrap_err();
        assert!(matches!(stopped.failure, Failure::Store(_)), "{stopped:?}");
        let done = stopped.done.expect("what the move stored");
        let stored: Vec<&str> = done.text.lines().collect();
        assert_eq!(stored.len(), 1, "{}", done.text);
        assert!(stored[0].starts_with("atlas/relay "), "{}", done.text);
    }

    #[test]
    fn a_trigger_is_a_date_with_a_why_or_a_topic_after_touching() {
        let fixture = Fixture::new();
        let id = fixture.followup("");
        let shown = || fixture.text(&["show", &id]);

        fixture.stored(&["trigger", &id, "2026-11-01", "The part arrives"], &id);
        assert!(shown().contains("look_again = 2026-11-01"), "{}", shown());
        fixture.stored(&["trigger", &id, "touching", "lantern"], &id);
        assert!(shown().contains("touching = "), "{}", shown());
        assert!(!shown().contains("look_again"), "{}", shown());

        assert_eq!(
            usage(fixture.run(&["trigger", &id, "someday", "why"])),
            "`someday` is not a date (YYYY-MM-DD)"
        );
        for line in [
            &["trigger", &id, "2026-11-01"][..],
            &["trigger", &id, "touching"],
            &["trigger", &id, "none"],
        ] {
            assert_eq!(
                usage(fixture.run(line)),
                "a trigger is `<date> <why>` or `touching <topic>`",
                "{line:?}"
            );
        }
        assert_eq!(
            refused(fixture.run(&["trigger", &id, "touching", "atlas"])),
            "atlas: is not one of the followup's topics"
        );
    }

    #[test]
    fn a_new_proposal_is_listed_under_its_topic_and_job_until_it_is_ended() {
        let fixture = Fixture::new();
        fact(&fixture.world, &fixture.lantern, "relay", "");
        let stored = fixture.text(&[
            "new",
            "proposal",
            "--topics",
            "lantern",
            "--job",
            "hygiene",
            "--about",
            "lantern/relay",
            "--summary",
            "End the relay fact",
        ]);
        let id = stored.split(' ').next().expect("an id").to_owned();
        let row = format!("hygiene  {id}  End the relay fact  about lantern/relay\n");
        assert_eq!(fixture.text(&["proposals"]), row);
        assert_eq!(
            fixture.text(&["proposals", "lantern", "--job", "hygiene"]),
            row
        );
        assert_eq!(fixture.text(&["proposals", "atlas"]), "");
        assert_eq!(fixture.text(&["proposals", "--job", "capture"]), "");

        fixture.stored(&["end", &id, "rejected", "the relay is still fitted"], &id);
        assert_eq!(fixture.text(&["proposals"]), "");
        assert_eq!(
            fixture.text(&["proposals", "--ended"]),
            format!(
                "hygiene  {id}  End the relay fact  about lantern/relay  ended rejected  \
                 the relay is still fitted\n"
            )
        );
    }

    #[test]
    fn proposals_newest_first_lead_with_their_day_and_a_cut_notes_what_it_left_out() {
        let fixture = Fixture::new();
        let lantern = [&fixture.lantern];
        let made = |created, summary| {
            proposal_by(&fixture.world, &lantern, "hygiene", created, summary, "")
        };
        let old = made("2026-10-02", "End the relay fact");
        let new = made("2026-10-05", "Split the topic");
        let line = |day: &str, id: &DocumentId, summary: &str| {
            format!("{day}  hygiene  {}  {summary}\n", id.short())
        };
        let newest = line("2026-10-05", &new, "Split the topic");
        assert_eq!(
            fixture.text(&["proposals", "--newest"]),
            newest.clone() + &line("2026-10-02", &old, "End the relay fact")
        );
        let cut = fixture.run(&["proposals", "--newest", "-n", "1"]).unwrap();
        assert_eq!(cut.text, newest);
        assert_eq!(cut.notes, ["left out: 1 proposal"]);
    }

    #[test]
    fn a_proposal_s_job_is_one_of_the_four() {
        let parsed = Cli::parsed([
            NAME, "new", "proposal", "--topics", "lantern", "--job", "tidying",
        ]);
        assert!(parsed.is_err());
    }

    #[test]
    fn a_new_followup_takes_its_date_its_entry_and_what_it_is_about() {
        let fixture = Fixture::new();
        entry(&fixture.world, "2026-10-08", "wiring", &[&fixture.lantern]);
        fact(&fixture.world, &fixture.lantern, "relay", "");
        let stored = fixture.text(&[
            "new",
            "followup",
            "--topics",
            "lantern",
            "--summary",
            "Order a fuse",
            "--entry",
            "2026-10-08-wiring",
            "--about",
            "lantern/relay",
            "--look-again",
            "2026-11-01",
            "--why",
            "The part arrives",
        ]);
        let id = stored.split(' ').next().expect("an id");
        assert_eq!(
            fixture.text(&["followups", "2026-10-08-wiring"]),
            format!("by 2026-11-01  {id}  Order a fuse\n")
        );
        assert_eq!(fixture.text(&["followups", "atlas"]), "");
        assert!(
            fixture
                .text(&["show", id])
                .contains("look_again = 2026-11-01")
        );

        let bad_date = [
            "new",
            "followup",
            "--topics",
            "lantern",
            "--summary",
            "s",
            "--look-again",
            "soon",
            "--why",
            "w",
        ];
        assert_eq!(
            usage(fixture.run(&bad_date)),
            "`soon` is not a date (YYYY-MM-DD)"
        );
        assert_eq!(
            usage(fixture.run(&["new", "entry", "soldering", "--date", "soon"])),
            "`soon` is not a date (YYYY-MM-DD)"
        );
    }

    #[test]
    fn an_ending_without_a_note_is_refused_unless_the_reason_is_done() {
        let fixture = Fixture::new();
        let relay = fact(&fixture.world, &fixture.lantern, "relay", "");
        let (done, dropped) = (fixture.followup(""), fixture.followup(""));
        assert_eq!(
            refused(fixture.run(&["end", "lantern/relay", "false"])),
            "lantern/relay: an ending says why in its note"
        );
        assert_eq!(
            refused(fixture.run(&["drop", &dropped])),
            format!("{dropped}: an ending says why in its note")
        );
        assert_eq!(
            refused(fixture.run(&["end", "lantern/relay", "done", "n"])),
            "lantern/relay: a fact does not end as done"
        );
        fixture.stored(&["done", &done], &done);
        fixture.stored(&["end", &dropped, "dropped", "No longer wanted"], &dropped);
        assert_eq!(
            fixture.text(&["facts"]),
            format!("2026-09-04  {}  lantern/relay  s\n", relay.short())
        );
        assert_eq!(fixture.text(&["followups"]), "");
    }

    #[test]
    fn a_directory_left_out_is_the_working_directory_and_anywhere_is_none() {
        let fixture = Fixture::new();
        let here = fixture.claimed(PROJECT, &["claim", "lantern"]);
        let anywhere = fixture.claimed(PROJECT, &["claim", "atlas", "--anywhere"]);
        let placed = format!("lantern  ~/projects/lantern  {here}\n");
        assert_eq!(
            fixture.text(&["where"]),
            format!("atlas  (anywhere)  {anywhere}\n{placed}")
        );
        assert_eq!(fixture.text(&["where", "lantern"]), placed);
        assert_eq!(
            fixture.text(&["where", "--machine", "desk"]),
            fixture.text(&["where"])
        );
        assert_eq!(fixture.text(&["where", "--machine", "atlas"]), "");

        let opened = |first: &str, text: String| {
            let blocks = format!("{first}: s\n  (no facts)\n\ndesk — this machine: s\n");
            assert!(text.starts_with(&blocks), "{text}");
        };
        opened(
            "lantern — claimed at ~/projects/lantern",
            fixture.text(&["context"]),
        );
        assert_eq!(
            fixture.text_in("/home/desk", &["context", "projects/lantern/case"]),
            fixture.text(&["context"])
        );
        opened(
            "atlas — claimed anywhere",
            fixture.text_in("/home/desk", &["context"]),
        );

        fixture.stored(&["unclaim", "lantern"], "lantern at ~/projects/lantern");
        assert_eq!(
            fixture.text(&["where"]),
            format!("atlas  (anywhere)  {anywhere}\n")
        );
        fixture.stored(&["unclaim", "atlas", "--anywhere"], "atlas anywhere");
        assert_eq!(fixture.text(&["where"]), "");

        for line in [
            &["claim", "lantern"][..],
            &["unclaim", "lantern"],
            &["claim", "lantern", "projects"],
            &["context"],
        ] {
            assert_eq!(
                refused(fixture.run_in(None, line)),
                "no working directory",
                "{line:?}"
            );
        }
        assert!(
            fixture
                .run_in(None, &["claim", "lantern", "--anywhere"])
                .is_ok()
        );
    }

    #[test]
    fn what_is_due_is_listed_for_the_working_directory_or_the_one_given() {
        let fixture = Fixture::new();
        fixture.claimed(PROJECT, &["claim", "lantern"]);
        assert_eq!(fixture.text(&["due"]), "");
        assert_eq!(fixture.text(&["due", "--json"]), "[]\n");
        let id = fixture.followup("look_again = 2026-01-05\nwhy = \"w\"\n");
        fixture.followup("");

        let line = format!("due 2026-01-05  {id}  Check the driver\n");
        assert_eq!(fixture.text(&["due"]), line);
        assert_eq!(fixture.text(&["followups"]).lines().count(), 2);
        assert_eq!(fixture.text_in("/home/desk", &["due"]), "");
        assert_eq!(
            fixture.text_in("/home/desk", &["due", "link/case/.."]),
            line
        );
        let opened = fixture.text(&["context"]);
        assert!(opened.starts_with(&format!("{DUE}{line}\n")), "{opened}");
        assert_eq!(
            refused(fixture.run_in(None, &["due"])),
            "no working directory"
        );
    }

    #[test]
    fn a_session_over_more_facts_than_fit_counts_the_machine_s_and_keeps_what_is_due() {
        let fixture = Fixture::new();
        let (world, lantern) = (&fixture.world, &fixture.lantern);
        fixture.claimed(PROJECT, &["claim", "lantern"]);
        for n in 0..3 {
            fact(world, lantern, &format!("relay-{n}"), "");
        }
        for n in 0..700 {
            fact(world, &world.machine(), &format!("socket-{n}-is-fused"), "");
        }
        let due: Vec<String> = (0..3)
            .map(|_| fixture.followup("look_again = 2026-01-05\nwhy = \"w\"\n"))
            .collect();

        let text = fixture.text(&["context"]);
        assert_fits(&text);
        assert!(
            text.starts_with(&format!("{DUE}due 2026-01-05  ")),
            "{text}"
        );
        for id in &due {
            let line = format!("due 2026-01-05  {id}  Check the driver\n");
            assert!(text.contains(&line), "{text}");
        }
        assert!(
            text.contains(
                "lantern — claimed at ~/projects/lantern: s\n  relay-0, relay-1, relay-2\n"
            ),
            "{text}"
        );
        assert!(
            text.contains("desk — this machine: s\n  (700 facts)\n"),
            "{text}"
        );

        let whole = fixture.text(&["context", "--json"]);
        assert!(whole.len() > CONTEXT_BYTES, "{}", whole.len());
        let whole: serde_json::Value = serde_json::from_str(&whole).expect("one value");
        assert_eq!(
            whole["topics"][1]["facts"].as_array().map(Vec::len),
            Some(700)
        );
    }

    #[test]
    fn a_claim_is_printed_by_its_label_and_addressed_by_its_short_id() {
        let fixture = Fixture::new();
        let id = fixture.claim(PROJECT, &["claim", "lantern"]);
        let claim = id.short().to_owned();
        let label = "lantern at ~/projects/lantern";
        let logged = fixture.text(&["log"]);
        assert!(logged.contains(&format!("  {label}  claim\n")), "{logged}");

        let fields = claim_fields(
            &fixture.world.machine(),
            &fixture.lantern,
            "~/projects/lantern",
        );
        fork(&fixture.world, &id, &fields);
        let forks = fixture.text(&["forks"]);
        let row = format!("{claim}  {label}  forked\n");
        assert!(forks.starts_with(&row), "{forks}");
        let opened = fixture.text(&["context"]);
        let forked = format!(
            "Forked — `worklog forks` lists each with its id, \
             `worklog resolve <id>` opens one: {label}\n\nlantern — "
        );
        assert!(opened.starts_with(&forked), "{opened}");
        let shown = fixture.run(&["show", &claim]).unwrap();
        assert_eq!(shown.notes, [format!("{label}: forked: resolve it")]);
        assert_eq!(
            refused(fixture.run(&["unclaim", "lantern"])),
            format!("{label}: is forked; resolve it first")
        );
        usage(fixture.run(&["show", label]));
    }

    #[test]
    fn a_directory_given_is_read_as_the_host_resolves_it_by_every_command() {
        let fixture = Fixture::new();
        let claim = fixture.claimed("/home/desk", &["claim", "lantern", "link"]);
        assert_eq!(
            fixture.text(&["where"]),
            format!("lantern  ~/projects/lantern  {claim}\n")
        );
        let opened = fixture.text_in("/home/desk", &["context", "link/case/.."]);
        assert!(
            opened
                .starts_with("lantern — claimed at ~/projects/lantern: s\n  (no facts)\n\ndesk — "),
            "{opened}"
        );
        fixture.text_in("/home/desk/projects", &["unclaim", "lantern", "../link"]);
        assert_eq!(fixture.text(&["where"]), "");
    }

    #[test]
    fn usage_counts_the_runs_logged_for_a_machine_topic_and_since_a_day() {
        let fixture = Fixture::new();
        let world = &fixture.world;
        for (command, day) in [("show", "2026-09-01"), ("facts", "2026-09-02")] {
            let run = ran(&world.machine(), command, day);
            world.usage.record(&run).unwrap();
        }
        let counted = fixture.text(&["usage"]);
        assert_eq!(
            counted,
            "desk — 2 runs\n    no agent 2 runs\n      1 facts\n      1 show\n"
        );
        assert_eq!(fixture.text(&["usage", "--machine", "desk"]), counted);
        assert_eq!(fixture.text(&["usage", "--agent", "none"]), counted);
        let none = fixture.run(&["usage", "--agent", "lamp"]).unwrap();
        assert_eq!((none.text.as_str(), none.exit), ("", 0));
        assert_eq!(none.notes, ["nothing logged"]);
        assert_eq!(
            fixture.text(&["usage", "--refused"]),
            "desk — 2 runs\n    no agent 2 runs\n"
        );
        assert_eq!(
            fixture.text(&["usage", "--refused", "--json"]),
            fixture.text(&["usage", "--json"])
        );
        let none = fixture.run(&["usage", "--machine", "atlas"]).unwrap();
        assert_eq!((none.text.as_str(), none.exit), ("", 0));
        assert_eq!(none.notes, ["nothing logged"]);
        assert_eq!(
            fixture.text(&["usage", "--since", "2026-09-02"]),
            "desk — 1 run\n    no agent 1 run\n      1 facts\n"
        );
        let later = ["usage", "--since", "2026-09-03", "--json"];
        assert_eq!(fixture.text(&later), "[]\n");
        assert_eq!(
            usage(fixture.run(&["usage", "--since", "soon"])),
            "`soon` is not a date (YYYY-MM-DD)"
        );
        assert_eq!(
            refused(fixture.run(&["usage", "--machine", "torch"])),
            "torch: names no document"
        );
        assert_eq!(fixture.run(&["search", "lantern"]).unwrap().hits, Some(1));
        let capped = fixture.run(&["search", "lantern", "-n", "0"]).unwrap();
        assert_eq!(capped.hits, Some(1));
        assert_eq!(fixture.run(&["topics"]).unwrap().hits, None);
    }

    #[test]
    fn a_listing_is_narrowed_by_its_topic_and_widened_by_ended() {
        let fixture = Fixture::new();
        let (world, lantern) = (&fixture.world, &fixture.lantern);
        let phone = topic(world, "phone", "");
        let relay = fact(world, lantern, "relay", "");
        let dimmer = fact(world, lantern, "dimmer", "idea = true\n");
        let case = fact(world, &phone, "case", "idea = true\n");
        let fuse = fact(
            world,
            lantern,
            "fuse",
            "ended = \"false\"\nended_on = 2026-10-09\nnote = \"n\"\n",
        );
        let wiring = entry(world, "2026-10-08", "wiring", &[lantern]);
        entry(world, "2026-10-07", "casing", &[&phone]);
        let confirmed =
            |id: &DocumentId, rest: &str| format!("2026-09-04  {}  {rest}\n", id.short());

        let live = confirmed(&relay, "lantern/relay  s");
        assert_eq!(fixture.text(&["facts"]), live);
        assert_eq!(
            fixture.text(&["facts", "--ended"]),
            confirmed(&fuse, "lantern/fuse  s  ended false") + &live
        );
        assert_eq!(
            fixture.text(&["ideas", "lantern"]),
            confirmed(&dimmer, "lantern/dimmer  s")
        );
        assert_eq!(
            fixture.text(&["ideas", "phone"]),
            confirmed(&case, "phone/case  s")
        );
        let wired = format!("2026-10-08  {}  2026-10-08-wiring  s\n", wiring.short());
        assert_eq!(fixture.text(&["entries", "lantern"]), wired);
        assert_eq!(
            fixture.text(&["entries", "-n", "2"]),
            fixture.text(&["entries"])
        );
        let newest = fixture.run(&["entries", "-n", "1"]).unwrap();
        assert_eq!(newest.text, wired);
        assert_eq!(newest.notes, ["left out: 1 entry"]);
        assert_eq!(fixture.text(&["entries", "--on", "2026-10-08"]), wired);
        assert_eq!(fixture.text(&["entries", "--on", "2026-10-06"]), "");
        let grid = fixture.text(&["activity", "phone"]);
        assert!(
            grid.contains("1 entry from 2025-10-06 to 2026-10-09\n"),
            "{grid}"
        );
        assert!(
            fixture
                .text(&["activity", "--year", "2026"])
                .contains("2 entries from 2026-01-01"),
            "{grid}"
        );
        assert_eq!(
            refused(fixture.run(&["facts", "torch"])),
            "torch: names no document"
        );
    }

    #[test]
    fn the_reads_of_one_document_and_of_the_whole_store_each_print_their_lines() {
        let fixture = Fixture::new();
        let relay = fact(&fixture.world, &fixture.lantern, "relay", "");
        let hit = format!("{}  lantern/relay  s\n    The relay.\n", relay.short());
        assert_eq!(fixture.text(&["search", "relay"]), hit);
        assert_eq!(
            fixture.text(&["search", "^the", "--regex", "--topic", "lantern"]),
            hit
        );
        assert_eq!(fixture.text(&["search", "relay", "--topic", "atlas"]), "");
        assert_eq!(fixture.text(&["log"]).lines().count(), 4);
        assert_eq!(fixture.text(&["log", "1"]).lines().count(), 1);
        assert_eq!(fixture.text(&["history", "lantern"]).lines().count(), 1);

        let listed = fixture.text(&["history", "lantern"]);
        let version = &listed[..12];
        assert_eq!(fixture.run(&["checkout", "lantern"]).unwrap().exit, 0);
        assert_eq!(
            fixture.text(&["diff", "lantern"]),
            format!("--- {version}\n+++ lantern\nno changes\n")
        );
        assert_eq!(
            usage(fixture.run(&["history", version])),
            format!("{version}: names a version; a history is of a document")
        );
    }
}

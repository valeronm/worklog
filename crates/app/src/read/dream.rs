//! What a dream pass should read: for each job its window and its units, and one unit's
//! packet. Nothing here pairs a document with another or weighs one.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use serde::Serialize;

use crate::index::Topics;
use crate::list::{EntryRow, FactRow, newest_entries_first};
use crate::lookup::{Lookup, Names};
use crate::rows::{
    Addressed, EndedRow, Filings, FollowupRow, ProposalRow, by_label, ended_rows, followup_rows,
    members, proposal_rows, shown,
};
use crate::{Failure, ReadDeps, day_given};
use worklog_domain::id::DocumentId;
use worklog_domain::usage::RunFilter;
use worklog_domain::version::Stamp;
use worklog_schema::{Content, Date, Job, KindOf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Dream {
    /// One per job, in `Job::ALL` order.
    pub jobs: Vec<JobWork>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct JobWork {
    pub job: Job,
    pub state: JobState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum JobState {
    Window {
        since: Date,
        until: Date,
        units: Vec<Unit>,
    },
    /// The sessions of this machine with a run from `since` on.
    Sessions {
        since: Date,
        until: Date,
        units: Vec<SessionUnit>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Unit {
    pub topic: Addressed,
    pub entry_count: usize,
    pub fact_count: usize,
    pub idea_count: usize,
    pub followup_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Packet {
    pub job: Job,
    pub topic: Addressed,
    pub since: Date,
    pub until: Date,
    pub entries: Vec<EntryRow>,
    pub facts: Vec<FactRow>,
    pub ideas: Vec<FactRow>,
    pub followups: Vec<FollowupRow>,
    pub ended_in_window: Vec<EndedRow>,
    pub proposals: Vec<ProposalRow>,
}

/// The runs one machine logged under one agent and one session id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SessionUnit {
    pub agent: String,
    pub session: String,
    /// Of its first run.
    pub directory: String,
    pub first_run: Stamp,
    pub last_run: Stamp,
    pub run_count: usize,
    /// The runs of a command that changes the store, that exited 0.
    pub change_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Change {
    pub written: Stamp,
    pub command: String,
    pub arguments: Vec<String>,
}

/// Command paths as a usage line records them, for the commands that change the store.
pub const STORING: [&str; 13] = [
    "save",
    "new followup",
    "new proposal",
    "rename",
    "move",
    "verify",
    "end",
    "reopen",
    "done",
    "drop",
    "trigger",
    "claim",
    "unclaim",
];

enum Units {
    Topics,
    Sessions,
}

fn units_of(job: Job) -> Units {
    match job {
        Job::Hygiene | Job::Synthesis => Units::Topics,
        Job::Capture => Units::Sessions,
    }
}

struct Logged {
    unit: SessionUnit,
    changes: Vec<Change>,
}

/// This machine's sessions, oldest first, without the one this process runs in. A run made
/// in no session belongs to none.
fn sessions(deps: &ReadDeps) -> Result<Vec<Logged>, Failure> {
    let own = deps.host.session();
    let filter = RunFilter {
        machine: Some(deps.machine()?),
        ..RunFilter::default()
    };
    let mut found: BTreeMap<(String, String), Logged> = BTreeMap::new();
    for run in deps.usage.read(&filter)? {
        let Some(session) = run.session else {
            continue;
        };
        if own.as_ref() == Some(&session) {
            continue;
        }
        let key = (session.agent.clone(), session.id.clone());
        let logged = found.entry(key).or_insert_with(|| Logged {
            unit: SessionUnit {
                agent: session.agent,
                session: session.id,
                directory: run.directory.clone(),
                first_run: run.written.clone(),
                last_run: run.written.clone(),
                run_count: 0,
                change_count: 0,
            },
            changes: Vec::new(),
        });
        if run.written < logged.unit.first_run {
            logged.unit.first_run = run.written.clone();
            logged.unit.directory.clone_from(&run.directory);
        }
        if run.written > logged.unit.last_run {
            logged.unit.last_run = run.written.clone();
        }
        logged.unit.run_count += 1;
        if run.exit == 0 && STORING.contains(&run.command.as_str()) {
            logged.unit.change_count += 1;
            logged.changes.push(Change {
                written: run.written,
                command: run.command,
                arguments: run.arguments,
            });
        }
    }
    let mut sessions: Vec<Logged> = found.into_values().collect();
    for logged in &mut sessions {
        logged.changes.sort_by(|a, b| a.written.cmp(&b.written));
    }
    sessions.sort_by(|a, b| {
        (&a.unit.first_run, &a.unit.agent, &a.unit.session).cmp(&(
            &b.unit.first_run,
            &b.unit.agent,
            &b.unit.session,
        ))
    });
    Ok(sessions)
}

/// This machine's sessions as `sessions` gives them, whatever their days.
pub fn machine_sessions(deps: &ReadDeps) -> Result<Vec<SessionUnit>, Failure> {
    Ok((sessions(deps)?.into_iter())
        .map(|logged| logged.unit)
        .collect())
}

fn session_units(deps: &ReadDeps, since: Date) -> Result<Vec<SessionUnit>, Failure> {
    let day = since.to_string();
    Ok((machine_sessions(deps)?.into_iter())
        .filter(|unit| unit.last_run.day() >= day)
        .collect())
}

struct Reading<'a> {
    lookup: Lookup<'a>,
    topics: Topics,
    since: Date,
    today: Date,
}

impl<'a> Reading<'a> {
    fn of(deps: &ReadDeps<'a>, since: &str) -> Result<Reading<'a>, Failure> {
        let today = deps.today()?;
        let since = day_given(since)?;
        if since > today {
            return Err(Failure::Usage(format!("`{since}` is after today")));
        }
        let lookup = Lookup::new(deps.store);
        Ok(Reading {
            topics: Topics::load(&lookup)?,
            lookup,
            since,
            today,
        })
    }

    fn entries(&self) -> Result<BTreeMap<DocumentId, Vec<EntryRow>>, Failure> {
        let documents = self.lookup.of_kind(KindOf::Entry)?;
        let mut by_topic: BTreeMap<DocumentId, Vec<EntryRow>> = BTreeMap::new();
        for found in shown(&self.topics, &documents, false) {
            let Content::Entry(entry) = found.record.content else {
                continue;
            };
            if entry.date < self.since || entry.date > self.today {
                continue;
            }
            for topic in entry.topics {
                if self.topics.name(&topic).is_some() && !self.topics.is_ended(&topic) {
                    by_topic.entry(topic).or_default().push(EntryRow {
                        row: found.row.clone(),
                        date: entry.date,
                    });
                }
            }
        }
        Ok(by_topic)
    }

    fn addressed(&self, topic: &DocumentId, names: &Names) -> Result<Addressed, Failure> {
        Addressed::of(self.topics.reference(topic), names)
    }
}

/// For each job, its window from `since` to today and its units: the topics an entry of the
/// window lists, or this machine's sessions. A day that is not `YYYY-MM-DD`, or is after today,
/// is a usage failure.
pub fn dream(deps: &ReadDeps, since: &str) -> Result<Dream, Failure> {
    let reading = Reading::of(deps, since)?;
    let topics = units(&reading)?;
    let mut jobs = Vec::new();
    for job in Job::ALL {
        let state = match units_of(job) {
            Units::Topics => JobState::Window {
                since: reading.since,
                until: reading.today,
                units: topics.clone(),
            },
            Units::Sessions => JobState::Sessions {
                since: reading.since,
                until: reading.today,
                units: session_units(deps, reading.since)?,
            },
        };
        jobs.push(JobWork { job, state });
    }
    Ok(Dream { jobs })
}

fn units(reading: &Reading) -> Result<Vec<Unit>, Failure> {
    let entries = reading.entries()?;
    let listed: BTreeSet<DocumentId> = entries.keys().cloned().collect();
    let filings = Filings::of(&reading.lookup, &listed)?;
    let names = Names::of(&reading.lookup);
    let mut units = Vec::new();
    for (topic, entries) in &entries {
        let counts = filings.counts(&BTreeSet::from([topic.clone()]));
        units.push(Unit {
            topic: reading.addressed(topic, &names)?,
            entry_count: entries.len(),
            fact_count: counts.facts,
            idea_count: counts.ideas,
            followup_count: counts.open,
        });
    }
    units.sort_by(|a, b| {
        (&a.topic.label, &a.topic.document).cmp(&(&b.topic.label, &b.topic.document))
    });
    Ok(units)
}

/// One unit's reading over the window from `since` to today: the entries of the window that
/// list the topic, what is filed on the topic itself and not ended, the facts, ideas and
/// followups filed on it that ended in the window, and the job's proposals filed on the topic
/// about any of those, about the topic or about no one document, ended ones included. The
/// topic counts as touched, so a followup touching it is due. A day is taken as `dream` takes
/// it. Refuses an address that is not one topic, and a topic no entry in the window lists.
fn packet(deps: &ReadDeps, job: Job, unit: &str, since: &str) -> Result<Packet, Failure> {
    let reading = Reading::of(deps, since)?;
    let topic = reading.lookup.one_topic(unit)?;
    let Some(mut entries) = reading.entries()?.remove(&topic) else {
        let none = format!(
            "no entry from {} to {} lists it",
            reading.since, reading.today
        );
        return Err(Failure::at(unit, none));
    };
    newest_entries_first(&mut entries);

    let own = BTreeSet::from([topic.clone()]);
    let held = |kind, ended| members(&reading.lookup, kind, &own, ended);
    let (mut facts, mut ideas) = (Vec::new(), Vec::new());
    let documents = held(KindOf::Fact, false)?;
    for found in shown(&reading.topics, &documents, false) {
        let Content::Fact(fact) = found.record.content else {
            continue;
        };
        let row = FactRow {
            row: found.row,
            created: fact.created,
            confirmed: fact.confirmed,
        };
        if fact.idea {
            ideas.push(row);
        } else {
            facts.push(row);
        }
    }
    by_label(&mut facts, |fact| &fact.row);
    by_label(&mut ideas, |idea| &idea.row);

    let documents = held(KindOf::Followup, false)?;
    let open = shown(&reading.topics, &documents, false);
    let followups = followup_rows(&reading.lookup, &reading.topics, open, reading.today, &own)?;

    let mut ended = Vec::new();
    for kind in [KindOf::Fact, KindOf::Followup] {
        let documents = held(kind, true)?;
        let all = shown(&reading.topics, &documents, true);
        ended.extend(ended_rows(all, reading.since));
    }
    ended.sort_by(|a, b| {
        (b.on, &a.row.label, &a.row.document).cmp(&(a.on, &b.row.label, &b.row.document))
    });

    let listed: BTreeSet<&DocumentId> = (entries.iter().map(|entry| &entry.row.document))
        .chain(facts.iter().chain(&ideas).map(|fact| &fact.row.document))
        .chain(followups.iter().map(|followup| &followup.row.document))
        .chain(ended.iter().map(|ended| &ended.row.document))
        .chain([&topic])
        .collect();
    let documents = held(KindOf::Proposal, true)?;
    let prior = shown(&reading.topics, &documents, true);
    let mut proposals = proposal_rows(&reading.lookup, prior, Some(job))?;
    proposals.retain(|proposal| {
        (proposal.about.as_ref()).is_none_or(|about| listed.contains(&about.document))
    });

    Ok(Packet {
        job,
        topic: reading.addressed(&topic, &Names::of(&reading.lookup))?,
        since: reading.since,
        until: reading.today,
        entries,
        facts,
        ideas,
        followups,
        ended_in_window: ended,
        proposals,
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SessionPacket {
    pub job: Job,
    pub unit: SessionUnit,
    /// Oldest first.
    pub changes: Vec<Change>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    Index(Dream),
    Topic(Packet),
    Session(SessionPacket),
}

/// The index and a topic's packet are read over a window from a day; a session's packet is read
/// whole and takes none. A day missing where one is needed, or given where none is taken, is a
/// usage failure.
pub fn asked(
    deps: &ReadDeps,
    unit: Option<(Job, &str)>,
    since: Option<&str>,
) -> Result<Asked, Failure> {
    let Some((job, unit)) = unit else {
        let since =
            since.ok_or_else(|| Failure::Usage("the index needs `--since <day>`".to_string()))?;
        return dream(deps, since).map(Asked::Index);
    };
    let word = job.word();
    match (units_of(job), since) {
        (Units::Topics, Some(since)) => packet(deps, job, unit, since).map(Asked::Topic),
        (Units::Topics, None) => Err(Failure::Usage(format!(
            "a {word} packet needs `--since <day>`"
        ))),
        (Units::Sessions, None) => session_packet(deps, job, unit).map(Asked::Session),
        (Units::Sessions, Some(_)) => Err(Failure::Usage(format!(
            "a {word} packet takes no `--since`"
        ))),
    }
}

/// The session of this machine whose id is `start`, or else the one whose id begins with it.
fn session_packet(deps: &ReadDeps, job: Job, start: &str) -> Result<SessionPacket, Failure> {
    let mut found = sessions(deps)?;
    if found.iter().any(|logged| logged.unit.session == start) {
        found.retain(|logged| logged.unit.session == start);
    } else {
        found.retain(|logged| logged.unit.session.starts_with(start));
    }
    let mut found = found.into_iter();
    match (found.next(), found.next()) {
        (Some(only), None) => Ok(SessionPacket {
            job,
            unit: only.unit,
            changes: only.changes,
        }),
        (Some(_), Some(_)) => Err(Failure::at(start, "is the start of more than one session")),
        (None, _) => Err(Failure::at(start, "is no session of this machine")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rows::Row;
    use crate::testing::World;
    use crate::testing::{
        DONE, ENDED, ENDED_FACT, REJECTED, entry, fact, followup, proposal, proposal_by, topic,
        world_with_atlas,
    };
    use alloc::borrow::ToOwned;
    use alloc::format;
    use alloc::string::ToString;
    use alloc::vec;
    use worklog_domain::ports::Usage as _;
    use worklog_domain::session::Session;
    use worklog_domain::testing::{atlas, lamp_session, ran};
    use worklog_domain::usage::Invocation;
    use worklog_domain::version::Stamp;

    fn stamp(at: &str) -> Stamp {
        Stamp::parse(at).expect("a stamp")
    }

    fn logged(world: &World, id: &str, command: &str, at: &str) -> Invocation {
        let run = Invocation {
            written: stamp(at),
            session: Some(Session {
                agent: "Lamp".to_owned(),
                id: id.to_owned(),
            }),
            directory: "~/lantern".to_owned(),
            arguments: vec!["relay".to_owned()],
            ..ran(&world.machine(), command, "2026-10-01")
        };
        world.usage.record(&run).unwrap();
        run
    }

    fn sessions_of(index: &Dream) -> Vec<SessionUnit> {
        let JobState::Sessions { units, .. } = index.jobs[1].state.clone() else {
            panic!("capture lists sessions");
        };
        units
    }

    #[test]
    fn a_session_is_listed_whole_when_its_last_run_is_in_the_window() {
        let (world, _, _) = world_with_atlas();
        logged(&world, "s-1", "context", "2026-09-30T23:00:00+01:00");
        logged(&world, "s-1", "save", "2026-10-01T00:30:00+01:00");
        let refused = Invocation {
            exit: 1,
            ..logged(&world, "s-1", "show", "2026-10-01T00:40:00+01:00")
        };
        world
            .usage
            .record(&Invocation {
                command: "save".to_owned(),
                written: stamp("2026-10-01T00:35:00+01:00"),
                ..refused
            })
            .unwrap();
        logged(&world, "s-0", "save", "2026-09-30T12:00:00+01:00");
        world
            .usage
            .record(&ran(&world.machine(), "save", "2026-10-02"))
            .unwrap();
        let elsewhere = Invocation {
            machine: atlas(),
            ..logged(&world, "s-9", "save", "2026-10-02T09:00:00+01:00")
        };
        world.usage.record(&elsewhere).unwrap();

        let index = dream(&world.deps().read(), "2026-10-01").unwrap();
        assert_eq!(
            sessions_of(&index),
            [
                SessionUnit {
                    agent: "Lamp".to_owned(),
                    session: "s-1".to_owned(),
                    directory: "~/lantern".to_owned(),
                    first_run: stamp("2026-09-30T23:00:00+01:00"),
                    last_run: stamp("2026-10-01T00:40:00+01:00"),
                    run_count: 4,
                    change_count: 1,
                },
                SessionUnit {
                    agent: "Lamp".to_owned(),
                    session: "s-9".to_owned(),
                    directory: "~/lantern".to_owned(),
                    first_run: stamp("2026-10-02T09:00:00+01:00"),
                    last_run: stamp("2026-10-02T09:00:00+01:00"),
                    run_count: 1,
                    change_count: 1,
                },
            ]
        );
    }

    #[test]
    fn the_session_the_command_runs_in_is_left_out() {
        let (mut world, _, _) = world_with_atlas();
        logged(&world, "s-1", "save", "2026-10-02T09:00:00+01:00");
        world.host.set_session(Some(lamp_session()));
        let index = dream(&world.deps().read(), "2026-10-01").unwrap();
        assert_eq!(sessions_of(&index), []);
    }

    fn hygiene(dream: &Dream) -> &JobState {
        &dream.jobs[0].state
    }

    #[test]
    fn the_window_runs_from_the_day_given_to_today_both_days_included() {
        let (world, lantern, _) = world_with_atlas();
        entry(&world, "2026-09-30", "too-early", &[&lantern]);
        let first = entry(&world, "2026-10-01", "lamp-driver", &[&lantern]);
        let last = entry(&world, "2026-10-09", "wiring", &[&lantern]);
        proposal(&world, &[&lantern], "End the relay fact", REJECTED);
        let deps = world.deps();
        let index = dream(&deps.read(), "2026-10-01").unwrap();
        let jobs: Vec<Job> = index.jobs.iter().map(|work| work.job).collect();
        assert_eq!(jobs, Job::ALL);
        assert_eq!(index.jobs[2].state, index.jobs[0].state);
        let JobState::Window {
            since,
            until,
            units,
        } = hygiene(&index).clone()
        else {
            panic!("a day opens the window");
        };
        assert_eq!(
            (since.to_string(), until.to_string()),
            ("2026-10-01".to_owned(), "2026-10-09".to_owned())
        );
        let counted: Vec<_> = (units.iter())
            .map(|unit| (unit.topic.address(), unit.entry_count))
            .collect();
        assert_eq!(counted, [("lantern", 2)]);

        let found = packet(&deps.read(), Job::Hygiene, "lantern", "2026-10-01").unwrap();
        let entries: Vec<DocumentId> = (found.entries.iter())
            .map(|entry| entry.row.document.clone())
            .collect();
        assert_eq!(entries, [last, first]);

        let JobState::Window {
            since,
            until,
            units,
        } = hygiene(&dream(&deps.read(), "2026-10-09").unwrap()).clone()
        else {
            panic!("today opens a window of one day");
        };
        assert_eq!(
            (since.to_string(), until.to_string()),
            ("2026-10-09".to_owned(), "2026-10-09".to_owned())
        );
        let counted: Vec<_> = (units.iter())
            .map(|unit| (unit.topic.address(), unit.entry_count))
            .collect();
        assert_eq!(counted, [("lantern", 1)]);
    }

    #[test]
    fn a_day_after_today_or_not_a_day_is_a_usage_failure() {
        let (world, lantern, _) = world_with_atlas();
        entry(&world, "2026-10-09", "wiring", &[&lantern]);
        let deps = world.deps();
        let after = Failure::Usage("`2026-10-10` is after today".to_owned());
        assert_eq!(dream(&deps.read(), "2026-10-10").unwrap_err(), after);
        assert_eq!(
            packet(&deps.read(), Job::Hygiene, "lantern", "2026-10-10").unwrap_err(),
            after
        );
        assert!(matches!(
            dream(&deps.read(), "someday"),
            Err(Failure::Usage(_))
        ));
    }

    #[test]
    fn a_synthesis_packet_is_the_topic_s_reading_with_the_proposals_of_its_own_job() {
        let (world, lantern, _) = world_with_atlas();
        let driver = entry(&world, "2026-10-01", "lamp-driver", &[&lantern]);
        proposal(&world, &[&lantern], "Split the topic", "");
        let recurs = proposal_by(
            &world,
            &[&lantern],
            "synthesis",
            "2026-09-04",
            "State the relay quirk",
            "",
        );
        let Ok(Asked::Topic(found)) = asked(
            &world.deps().read(),
            Some((Job::Synthesis, "lantern")),
            Some("2026-10-01"),
        ) else {
            panic!("a synthesis unit is a topic");
        };
        assert_eq!(found.job, Job::Synthesis);
        let entries: Vec<_> = found
            .entries
            .iter()
            .map(|entry| &entry.row.document)
            .collect();
        assert_eq!(entries, [&driver]);
        let proposals: Vec<_> = (found.proposals.iter())
            .map(|proposal| &proposal.row.document)
            .collect();
        assert_eq!(proposals, [&recurs]);
    }

    #[test]
    fn a_unit_is_a_live_topic_an_entry_in_the_window_lists_with_what_is_filed_on_it() {
        let (world, lantern, atlas) = world_with_atlas();
        let gone = topic(&world, "phone", ENDED);
        entry(&world, "2026-10-01", "lamp-driver", &[&lantern, &gone]);
        entry(&world, "2026-10-09", "wiring", &[&lantern]);
        entry(&world, "2026-09-30", "too-early", &[&atlas]);
        fact(&world, &lantern, "relay", "");
        fact(&world, &lantern, "dimmer", "idea = true\n");
        fact(&world, &lantern, "old-pin", ENDED_FACT);
        followup(&world, &[&lantern], "open", "");
        followup(&world, &[&lantern], "done", DONE);
        let JobState::Window { units, .. } =
            hygiene(&dream(&world.deps().read(), "2026-10-01").unwrap()).clone()
        else {
            panic!("a window");
        };
        let shown: Vec<_> = (units.iter())
            .map(|unit| {
                (
                    unit.topic.address(),
                    unit.entry_count,
                    unit.fact_count,
                    unit.idea_count,
                    unit.followup_count,
                )
            })
            .collect();
        assert_eq!(shown, [("lantern", 2, 1, 1, 1)]);
    }

    #[test]
    fn a_packet_lists_the_entries_the_live_documents_and_the_prior_proposals_about_them() {
        let (world, lantern, atlas) = world_with_atlas();
        let driver = entry(&world, "2026-10-01", "lamp-driver", &[&lantern]);
        entry(&world, "2026-09-30", "too-early", &[&lantern]);
        let relay = fact(&world, &lantern, "relay", "");
        let dimmer = fact(&world, &lantern, "dimmer", "idea = true\n");
        let old = fact(&world, &lantern, "old-pin", ENDED_FACT);
        let before = "ended = \"false\"\nended_on = 2026-09-30\nnote = \"n\"\n";
        let older = fact(&world, &lantern, "older-pin", before);
        let map = fact(&world, &atlas, "map", "");
        let open = followup(&world, &[&lantern], "open", "");
        let earlier = "ended = \"done\"\nended_on = 2026-10-02\nnote = \"\"\n";
        let done = followup(&world, &[&lantern], "done", earlier);
        let about = |id| format!("about = \"{id}\"\n");
        let weighed = proposal(
            &world,
            &[&lantern],
            "End the relay fact",
            &format!("{}{REJECTED}", about(&relay)),
        );
        let general = proposal(&world, &[&lantern], "Split the topic", "");
        let merge = proposal(&world, &[&lantern], "Merge the driver", &about(&driver));
        let retire = proposal(&world, &[&lantern], "Retire the topic", &about(&lantern));
        let reword = proposal(&world, &[&lantern], "Reword the old pin", &about(&old));
        proposal(&world, &[&lantern], "Reword the older pin", &about(&older));
        proposal(&world, &[&lantern], "Redraw the map", &about(&map));
        proposal(&world, &[&atlas], "Merge the two maps", "");

        let found = packet(&world.deps().read(), Job::Hygiene, "lantern", "2026-10-01").unwrap();
        let ids = |rows: &[Row]| {
            rows.iter()
                .map(|row| row.document.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(found.topic.address(), "lantern");
        assert_eq!(
            found
                .entries
                .iter()
                .map(|entry| entry.row.document.clone())
                .collect::<Vec<_>>(),
            [driver]
        );
        assert_eq!(
            found
                .facts
                .iter()
                .map(|fact| fact.row.document.clone())
                .collect::<Vec<_>>(),
            [relay]
        );
        assert_eq!(
            found
                .ideas
                .iter()
                .map(|idea| idea.row.document.clone())
                .collect::<Vec<_>>(),
            [dimmer]
        );
        assert_eq!(
            found
                .followups
                .iter()
                .map(|open| open.row.document.clone())
                .collect::<Vec<_>>(),
            [open]
        );
        let ended: Vec<_> = (found.ended_in_window.iter())
            .map(|ended| {
                let day = ended.on.to_string();
                (ended.row.document.clone(), day, ended.note.clone())
            })
            .collect();
        assert_eq!(
            ended,
            [
                (old, "2026-10-09".to_owned(), Some("n".to_owned())),
                (done, "2026-10-02".to_owned(), None),
            ]
        );
        let mut expected = vec![weighed.clone(), general, merge, retire, reword];
        expected.sort_by(|a, b| a.short().cmp(b.short()));
        let rows: Vec<Row> = found
            .proposals
            .iter()
            .map(|proposal| proposal.row.clone())
            .collect();
        assert_eq!(ids(&rows), expected);
        let rejected = found
            .proposals
            .iter()
            .find(|row| row.row.document == weighed)
            .unwrap();
        assert_eq!(
            (rejected.row.ended.as_deref(), rejected.note.as_deref()),
            (Some("rejected"), Some("n"))
        );
    }

    #[test]
    fn a_packet_counts_its_own_topic_as_touched() {
        let (world, lantern, atlas) = world_with_atlas();
        entry(&world, "2026-10-01", "lamp-driver", &[&lantern]);
        let own = followup(
            &world,
            &[&lantern],
            "On the lamp",
            &format!("touching = \"{lantern}\"\n"),
        );
        let other = followup(
            &world,
            &[&lantern, &atlas],
            "On the map",
            &format!("touching = \"{atlas}\"\n"),
        );
        let later = followup(
            &world,
            &[&lantern],
            "Later",
            "look_again = 2026-11-01\nwhy = \"after the shipment\"\n",
        );
        let found = packet(&world.deps().read(), Job::Hygiene, "lantern", "2026-10-01").unwrap();
        let mut due: Vec<_> = (found.followups.iter())
            .map(|open| (open.row.document.clone(), open.due))
            .collect();
        due.sort();
        let mut expected = vec![(own, true), (other, false), (later, false)];
        expected.sort();
        assert_eq!(due, expected);
    }

    #[test]
    fn a_packet_is_refused_for_a_topic_no_entry_in_the_window_lists() {
        let (world, lantern, _) = world_with_atlas();
        entry(&world, "2026-10-01", "lamp-driver", &[&lantern]);
        let deps = world.deps();
        let Err(Failure::Refused(text)) = packet(&deps.read(), Job::Hygiene, "atlas", "2026-10-01")
        else {
            panic!("atlas has no entry in the window");
        };
        assert_eq!(
            text,
            "atlas: no entry from 2026-10-01 to 2026-10-09 lists it"
        );
    }

    fn session_packet(world: &World, start: &str) -> Result<SessionPacket, Failure> {
        match asked(&world.deps().read(), Some((Job::Capture, start)), None)? {
            Asked::Session(packet) => Ok(packet),
            other => panic!("capture gives a session's packet, not {other:?}"),
        }
    }

    #[test]
    fn a_session_s_packet_lists_its_runs_that_changed_the_store_oldest_first() {
        let (world, _, _) = world_with_atlas();
        logged(&world, "s-1", "claim", "2026-10-02T09:20:00+01:00");
        logged(&world, "s-1", "show", "2026-10-02T09:10:00+01:00");
        logged(&world, "s-1", "save", "2026-10-02T09:00:00+01:00");
        logged(&world, "s-2", "save", "2026-10-03T09:00:00+01:00");
        let packet = session_packet(&world, "s-1").unwrap();
        assert_eq!(packet.job, Job::Capture);
        assert_eq!(
            (packet.unit.session.as_str(), packet.unit.run_count),
            ("s-1", 3)
        );
        let changes: Vec<_> = (packet.changes.iter())
            .map(|change| (change.command.as_str(), change.arguments.clone()))
            .collect();
        assert_eq!(
            changes,
            [
                ("save", vec!["relay".to_owned()]),
                ("claim", vec!["relay".to_owned()]),
            ]
        );
    }

    #[test]
    fn a_session_is_taken_by_the_start_of_its_id_when_one_session_has_it() {
        let (world, _, _) = world_with_atlas();
        logged(&world, "s-1", "save", "2026-10-02T09:00:00+01:00");
        logged(&world, "s-2", "save", "2026-10-03T09:00:00+01:00");
        logged(&world, "t-1", "save", "2026-10-04T09:00:00+01:00");
        assert_eq!(session_packet(&world, "t").unwrap().unit.session, "t-1");
        assert_eq!(
            session_packet(&world, "s-").unwrap_err(),
            Failure::Refused("s-: is the start of more than one session".to_owned())
        );
        assert_eq!(
            session_packet(&world, "u").unwrap_err(),
            Failure::Refused("u: is no session of this machine".to_owned())
        );
    }

    #[test]
    fn a_session_whose_id_is_the_text_wins_over_a_longer_id_that_starts_with_it() {
        let (world, _, _) = world_with_atlas();
        logged(&world, "s-1", "save", "2026-10-02T09:00:00+01:00");
        logged(&world, "s-10", "save", "2026-10-03T09:00:00+01:00");
        assert_eq!(session_packet(&world, "s-1").unwrap().unit.session, "s-1");
        assert_eq!(session_packet(&world, "s-10").unwrap().unit.session, "s-10");
        assert_eq!(
            session_packet(&world, "s-").unwrap_err(),
            Failure::Refused("s-: is the start of more than one session".to_owned())
        );
    }

    #[test]
    fn a_run_that_exited_1_is_not_among_the_changes() {
        let (world, _, _) = world_with_atlas();
        logged(&world, "s-1", "save", "2026-10-02T09:00:00+01:00");
        let refused = Invocation {
            exit: 1,
            command: "end".to_owned(),
            ..logged(&world, "s-1", "show", "2026-10-02T09:10:00+01:00")
        };
        world.usage.record(&refused).unwrap();
        let packet = session_packet(&world, "s-1").unwrap();
        assert_eq!((packet.unit.run_count, packet.unit.change_count), (3, 1));
        let commands: Vec<_> = (packet.changes.iter())
            .map(|change| change.command.as_str())
            .collect();
        assert_eq!(commands, ["save"]);
    }

    #[test]
    fn the_directory_of_a_session_is_the_one_of_its_first_run() {
        let (world, _, _) = world_with_atlas();
        let later = Invocation {
            directory: "~/atlas".to_owned(),
            ..logged(&world, "s-1", "save", "2026-10-02T10:00:00+01:00")
        };
        world.usage.record(&later).unwrap();
        let first = Invocation {
            directory: "~/lantern".to_owned(),
            ..logged(&world, "s-1", "save", "2026-10-02T09:00:00+01:00")
        };
        world.usage.record(&first).unwrap();
        assert_eq!(
            session_packet(&world, "s-1").unwrap().unit.directory,
            "~/lantern"
        );
    }

    #[test]
    fn the_calling_session_has_no_packet() {
        let (mut world, _, _) = world_with_atlas();
        logged(&world, "s-1", "save", "2026-10-02T09:00:00+01:00");
        world.host.set_session(Some(lamp_session()));
        assert_eq!(
            session_packet(&world, "s-1").unwrap_err(),
            Failure::Refused("s-1: is no session of this machine".to_owned())
        );
    }

    #[test]
    fn what_dream_is_asked_takes_a_day_for_the_index_and_a_topic_and_none_for_a_session() {
        let (world, lantern, _) = world_with_atlas();
        entry(&world, "2026-10-01", "lamp-driver", &[&lantern]);
        logged(&world, "s-1", "save", "2026-10-02T09:00:00+01:00");
        let deps = world.deps();
        let read = deps.read();
        let hygiene = Some((Job::Hygiene, "lantern"));
        let capture = Some((Job::Capture, "s-1"));
        assert!(matches!(
            asked(&read, None, Some("2026-10-01")),
            Ok(Asked::Index(_))
        ));
        assert_eq!(
            asked(&read, None, None).unwrap_err(),
            Failure::Usage("the index needs `--since <day>`".to_owned())
        );
        assert!(matches!(
            asked(&read, hygiene, Some("2026-10-01")),
            Ok(Asked::Topic(_))
        ));
        assert_eq!(
            asked(&read, hygiene, None).unwrap_err(),
            Failure::Usage("a hygiene packet needs `--since <day>`".to_owned())
        );
        assert_eq!(
            asked(&read, capture, Some("2026-10-01")).unwrap_err(),
            Failure::Usage("a capture packet takes no `--since`".to_owned())
        );
        assert_eq!(
            asked(&read, Some((Job::Synthesis, "lantern")), None).unwrap_err(),
            Failure::Usage("a synthesis packet needs `--since <day>`".to_owned())
        );
    }
}

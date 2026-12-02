//! What a dream pass should read: for each job its window and its units, and one unit's
//! packet. Nothing here pairs a document with another or weighs one.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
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
    /// This worklog has no reading for the job.
    NotBuilt,
    Window {
        since: Date,
        until: Date,
        units: Vec<Unit>,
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

fn is_built(job: Job) -> bool {
    job == Job::Hygiene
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

/// For each job, its window from `since` to today and the units in it. A day that is not
/// `YYYY-MM-DD`, or is after today, is a usage failure.
pub fn dream(deps: &ReadDeps, since: &str) -> Result<Dream, Failure> {
    let reading = Reading::of(deps, since)?;
    let mut jobs = Vec::new();
    for job in Job::ALL {
        let state = if is_built(job) {
            JobState::Window {
                since: reading.since,
                until: reading.today,
                units: units(&reading)?,
            }
        } else {
            JobState::NotBuilt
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
/// it. Refuses a job with no reading, an address that is not one topic, and a topic no entry
/// in the window lists.
pub fn packet(deps: &ReadDeps, job: Job, unit: &str, since: &str) -> Result<Packet, Failure> {
    let reading = Reading::of(deps, since)?;
    if !is_built(job) {
        return Err(Failure::at(
            job.word(),
            "is not a job this worklog reads for",
        ));
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rows::Row;
    use crate::testing::{
        DONE, ENDED, ENDED_FACT, REJECTED, entry, fact, followup, proposal, topic, world_with_atlas,
    };
    use alloc::borrow::ToOwned;
    use alloc::format;
    use alloc::string::ToString;
    use alloc::vec;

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
        assert!(
            index.jobs[1..]
                .iter()
                .all(|work| work.state == JobState::NotBuilt)
        );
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
    fn a_packet_is_refused_for_a_job_with_no_reading() {
        let (world, lantern, _) = world_with_atlas();
        entry(&world, "2026-10-01", "lamp-driver", &[&lantern]);
        let Err(Failure::Refused(text)) =
            packet(&world.deps().read(), Job::Capture, "lantern", "2026-10-01")
        else {
            panic!("a job with no reading has no packet");
        };
        assert_eq!(text, "capture: is not a job this worklog reads for");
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
}

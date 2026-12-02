use std::fmt::Write as _;

use super::listings::followup_fields;
use super::{INDENT, Render, labels_after, line, row_fields};
use worklog_app::dream::{Dream, JobState, Packet, Unit};
use worklog_app::{Addressed, Reference, Row, counted};
use worklog_schema::Date;

fn unit_line(text: &mut String, job: &str, since: Date, unit: &Unit) {
    let counts = [
        counted(unit.entry_count, "entry", "entries"),
        counted(unit.fact_count, "fact", "facts"),
        counted(unit.idea_count, "idea", "ideas"),
        counted(unit.followup_count, "followup", "followups"),
    ];
    let address = unit.topic.address();
    let fields = [
        format!("{INDENT}{address}"),
        counts.join(", "),
        format!("`worklog dream {job} {address} --since {since}`"),
    ];
    line(text, &fields);
}

impl Render for Dream {
    fn text(&self) -> String {
        let mut text = String::new();
        for work in &self.jobs {
            let job = work.job.word();
            match &work.state {
                JobState::NotBuilt => line(&mut text, &[job, "not built"]),
                JobState::Window {
                    since,
                    until,
                    units,
                } => {
                    line(&mut text, &[job.to_owned(), format!("{since} to {until}")]);
                    for unit in units {
                        unit_line(&mut text, job, *since, unit);
                    }
                }
            }
        }
        text
    }
}

/// A row filed on several topics appears in the packet of each.
fn also_on(row: &Row, unit: &Addressed) -> Vec<String> {
    let others: Vec<Reference> = (row.topics.iter())
        .filter(|topic| topic.document != unit.document)
        .cloned()
        .collect();
    labels_after("also on", &others).into_iter().collect()
}

/// `none` tells an empty list from a list left out.
fn section(text: &mut String, heading: &str, rows: &str) {
    let rows = if rows.is_empty() { "none\n" } else { rows };
    let _ = write!(text, "\n{heading}\n{rows}");
}

impl Render for Packet {
    fn text(&self) -> String {
        let mut text = String::new();
        let window = format!("{} to {}", self.since, self.until);
        line(&mut text, &[self.job.word(), self.topic.address(), &window]);
        section(&mut text, "entries", &self.entries.text());
        section(&mut text, "facts", &self.facts.text());
        section(&mut text, "ideas", &self.ideas.text());

        let mut followups = String::new();
        for followup in &self.followups {
            let also = also_on(&followup.row, &self.topic);
            line(&mut followups, &followup_fields(followup, also));
        }
        section(&mut text, "followups", &followups);

        let mut ended = String::new();
        for row in &self.ended_in_window {
            let mut fields = vec![row.on.to_string()];
            fields.extend(row_fields(&row.row, also_on(&row.row, &self.topic)));
            fields.extend(row.note.clone());
            line(&mut ended, &fields);
        }
        section(&mut text, "ended", &ended);
        section(&mut text, "proposals", &self.proposals.text());
        text
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{followup, row};
    use super::*;
    use worklog_app::dream::{self, JobWork};
    use worklog_app::list::{EntryRow, FactRow};
    use worklog_app::testing::{entry, to, world_with_atlas};
    use worklog_app::{EndedRow, ProposalRow};
    use worklog_domain::id::DocumentId;
    use worklog_domain::testing::{atlas, lantern};
    use worklog_schema::{Date, Job};

    fn day(text: &str) -> Date {
        Date::parse(text).expect("a date")
    }

    fn lantern_unit() -> Unit {
        let (world, lantern, _) = world_with_atlas();
        entry(&world, "2026-10-01", "lamp-driver", &[&lantern]);
        let index = dream::dream(&world.deps().read(), "2026-09-04").expect("an index");
        let JobState::Window { units, .. } = index.jobs[0].state.clone() else {
            panic!("a window");
        };
        units.into_iter().next().expect("a unit")
    }

    fn unit(entries: usize, facts: usize, ideas: usize, followups: usize) -> Unit {
        Unit {
            entry_count: entries,
            fact_count: facts,
            idea_count: ideas,
            followup_count: followups,
            ..lantern_unit()
        }
    }

    #[test]
    fn an_index_is_a_line_for_each_job_and_one_for_each_unit_with_the_command_for_its_packet() {
        let index = Dream {
            jobs: vec![
                JobWork {
                    job: Job::Hygiene,
                    state: JobState::Window {
                        since: day("2026-09-04"),
                        until: day("2026-10-09"),
                        units: vec![unit(2, 1, 1, 1)],
                    },
                },
                JobWork {
                    job: Job::Capture,
                    state: JobState::NotBuilt,
                },
            ],
        };
        assert_eq!(
            index.text(),
            "hygiene  2026-09-04 to 2026-10-09\n\
             \x20   lantern  2 entries, 1 fact, 1 idea, 1 followup  \
             `worklog dream hygiene lantern --since 2026-09-04`\n\
             capture  not built\n"
        );
    }

    #[test]
    fn a_packet_is_its_window_then_each_list_under_its_heading() {
        let fact = |id: &DocumentId, label: &str, summary: &str, confirmed: &str| FactRow {
            row: row(id, label, summary),
            created: day("2026-08-01"),
            confirmed: day(confirmed),
        };
        let weighed = DocumentId::from_bytes([0x11; 16]);
        let mut rejected = row(&weighed, weighed.short(), "End the relay fact");
        rejected.ended = Some("rejected".to_owned());
        let mut gone = row(&atlas(), "lantern/fuse", "The fuse is 2 A");
        gone.ended = Some("false".to_owned());
        let unit = lantern_unit().topic;
        let filed = vec![to(&unit.document, "lantern"), to(&atlas(), "atlas")];
        let mut shared = followup("Paint the case", None, false);
        shared.row.topics.clone_from(&filed);
        let mut shipped = row(&lantern(), "7f3a91c0", "Ship the case");
        shipped.ended = Some("done".to_owned());
        shipped.topics = filed;
        let packet = Packet {
            job: Job::Hygiene,
            topic: unit,
            since: day("2026-10-01"),
            until: day("2026-10-09"),
            entries: vec![EntryRow {
                row: row(
                    &lantern(),
                    "2026-10-01-lamp-driver",
                    "Wired the lamp driver",
                ),
                date: day("2026-10-01"),
            }],
            facts: vec![fact(
                &atlas(),
                "lantern/relay",
                "The relay pin is fixed",
                "2026-09-04",
            )],
            ideas: vec![fact(
                &atlas(),
                "lantern/dimmer",
                "A dimmer on the second channel",
                "2026-09-10",
            )],
            followups: vec![shared],
            ended_in_window: vec![
                EndedRow {
                    row: gone,
                    on: day("2026-10-08"),
                    note: Some("the fuse was removed".to_owned()),
                },
                EndedRow {
                    row: shipped,
                    on: day("2026-10-02"),
                    note: None,
                },
            ],
            proposals: vec![ProposalRow {
                row: rejected,
                created: day("2026-09-04"),
                job: Job::Hygiene,
                about: Some(to(&atlas(), "lantern/relay")),
                note: Some("the relay is still fitted".to_owned()),
            }],
        };
        assert_eq!(
            packet.text(),
            "hygiene  lantern  2026-10-01 to 2026-10-09\n\
             \nentries\n2026-10-01  7f3a91c0  2026-10-01-lamp-driver  Wired the lamp driver\n\
             \nfacts\n2026-09-04  a71a5000  lantern/relay  The relay pin is fixed\n\
             \nideas\n2026-09-10  a71a5000  lantern/dimmer  A dimmer on the second channel\n\
             \nfollowups\nno trigger  7f3a91c0  Paint the case  also on atlas\n\
             \nended\n2026-10-08  a71a5000  lantern/fuse  The fuse is 2 A  ended false  \
             the fuse was removed\n\
             2026-10-02  7f3a91c0  Ship the case  also on atlas  ended done\n\
             \nproposals\nhygiene  11111111  End the relay fact  about lantern/relay  \
             ended rejected  the relay is still fitted\n"
        );

        let empty = Packet {
            entries: Vec::new(),
            facts: Vec::new(),
            ideas: Vec::new(),
            followups: Vec::new(),
            ended_in_window: Vec::new(),
            proposals: Vec::new(),
            ..packet
        };
        assert_eq!(
            empty.text(),
            "hygiene  lantern  2026-10-01 to 2026-10-09\n\
             \nentries\nnone\n\nfacts\nnone\n\nideas\nnone\n\nfollowups\nnone\n\
             \nended\nnone\n\nproposals\nnone\n"
        );
    }
}

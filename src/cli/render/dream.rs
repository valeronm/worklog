use std::fmt::Write as _;

use super::{INDENT, Render, line, row_fields};
use worklog_app::EndedRow;
use worklog_app::counted;
use worklog_app::dream::{Dream, JobState, Packet, Unit};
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

fn ended_rows(rows: &[EndedRow]) -> String {
    let mut text = String::new();
    for ended in rows {
        let mut fields = vec![ended.on.to_string()];
        fields.extend(row_fields(&ended.row, Vec::new()));
        fields.extend(ended.note.clone());
        line(&mut text, &fields);
    }
    text
}

fn section(text: &mut String, heading: &str, rows: &str) {
    if !rows.is_empty() {
        let _ = write!(text, "\n{heading}\n{rows}");
    }
}

impl Render for Packet {
    fn text(&self) -> String {
        let mut text = String::new();
        let window = format!("{} to {}", self.since, self.until);
        line(&mut text, &[self.job.word(), self.topic.address(), &window]);
        section(&mut text, "entries", &self.entries.text());
        section(&mut text, "facts", &self.facts.text());
        section(&mut text, "ideas", &self.ideas.text());
        section(&mut text, "followups", &self.followups.text());
        section(&mut text, "ended", &ended_rows(&self.ended_in_window));
        section(&mut text, "proposals", &self.proposals.text());
        text
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{followup, row};
    use super::*;
    use worklog_app::ProposalRow;
    use worklog_app::dream::{self, JobWork};
    use worklog_app::list::{EntryRow, FactRow};
    use worklog_app::testing::{entry, to, world_with_atlas};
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
    fn a_packet_is_its_window_then_a_heading_over_each_list_that_holds_something() {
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
        let packet = Packet {
            job: Job::Hygiene,
            topic: lantern_unit().topic,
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
            followups: vec![followup("Paint the case", None, false)],
            ended_in_window: vec![EndedRow {
                row: gone,
                on: day("2026-10-08"),
                note: Some("the fuse was removed".to_owned()),
            }],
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
             \nfollowups\nno trigger  7f3a91c0  Paint the case\n\
             \nended\n2026-10-08  a71a5000  lantern/fuse  The fuse is 2 A  ended false  \
             the fuse was removed\n\
             \nproposals\nhygiene  11111111  End the relay fact  about lantern/relay  \
             ended rejected  the relay is still fitted\n"
        );
    }
}

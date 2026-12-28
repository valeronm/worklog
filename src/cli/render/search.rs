use std::fmt::Write as _;

use super::{INDENT, Render, change_or_ending, left_out_note, line, row_line, written};
use worklog_app::search::{Hit, Log};
use worklog_render::hit_lines;
use worklog_schema::{Category, KindOf};

impl Render for Vec<Hit> {
    fn text(&self) -> String {
        let mut text = String::new();
        for hit in self {
            row_line(&mut text, &hit.row);
            let (shown, more) = hit_lines(&hit.lines);
            for line in shown.iter().map(|line| &line.text).chain(&more) {
                let _ = writeln!(text, "{INDENT}{line}");
            }
        }
        text
    }

    fn notes(&self) -> Vec<String> {
        (self.iter())
            .filter_map(|hit| {
                let unread = hit.unread.as_ref()?;
                Some(format!("{}: {}", hit.row.label, unread.note()))
            })
            .collect()
    }
}

pub(in super::super) struct Found<'a> {
    pub(in super::super) hits: &'a Vec<Hit>,
    pub(in super::super) brief: bool,
    pub(in super::super) left_out: &'a [(KindOf, usize)],
}

impl Render for Found<'_> {
    fn text(&self) -> String {
        if !self.brief {
            return self.hits.text();
        }
        let mut text = String::new();
        for hit in self.hits {
            row_line(&mut text, &hit.row);
        }
        text
    }

    fn notes(&self) -> Vec<String> {
        let mut notes = self.hits.notes();
        let left_out = (self.left_out.iter()).map(|(kind, count)| (Category::Kind(*kind), *count));
        notes.extend(left_out_note(left_out));
        notes
    }
}

impl Render for Log {
    fn text(&self) -> String {
        let mut text = String::new();
        for version in &self.versions {
            let fields = [
                &written(&version.written),
                &version.machine.label,
                version.version.short(),
                &version.label,
                &change_or_ending(&version.change, version.ended.as_deref()),
            ];
            line(&mut text, &fields);
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{WRITTEN, row, stamp, to};
    use super::*;
    use worklog_app::search::{Logged, Matched};
    use worklog_app::show::{Unread, Why};
    use worklog_domain::id::VersionId;
    use worklog_domain::testing::{atlas, lantern};

    #[test]
    fn a_hit_is_its_row_over_at_most_three_of_its_lines() {
        let hit = |id, label: &str, lines: &[&str]| Hit {
            row: row(id, label, "Pin four"),
            lines: (lines.iter())
                .map(|text| Matched {
                    text: (*text).to_owned(),
                    spans: Vec::new(),
                })
                .collect(),
            label_spans: Vec::new(),
            unread: None,
        };
        let hits = vec![
            hit(&lantern(), "lantern/relay", &["Pin four", "The relay."]),
            hit(&atlas(), "atlas/relay-map", &[]),
            hit(&lantern(), "lantern", &["one", "two", "three"]),
            hit(&atlas(), "atlas", &["one", "two", "three", "four", "five"]),
        ];
        assert_eq!(
            hits.text(),
            "7f3a91c0  lantern/relay  Pin four\n\
             \x20   Pin four\n\
             \x20   The relay.\n\
             a71a5000  atlas/relay-map  Pin four\n\
             7f3a91c0  lantern  Pin four\n\
             \x20   one\n\
             \x20   two\n\
             \x20   three\n\
             a71a5000  atlas  Pin four\n\
             \x20   one\n\
             \x20   two\n\
             \x20   three\n\
             \x20   … 2 more\n"
        );
        assert_eq!(Vec::<Hit>::new().text(), "");
        let found = |brief, left_out| Found {
            hits: &hits,
            brief,
            left_out,
        };
        assert_eq!(found(false, &[]).text(), hits.text());
        assert_eq!(
            found(true, &[]).text(),
            "7f3a91c0  lantern/relay  Pin four\n\
             a71a5000  atlas/relay-map  Pin four\n\
             7f3a91c0  lantern  Pin four\n\
             a71a5000  atlas  Pin four\n"
        );
        assert_eq!(found(true, &[]).notes(), Vec::<String>::new());
        assert_eq!(
            found(false, &[(KindOf::Fact, 1), (KindOf::Entry, 12)]).notes(),
            ["left out: 1 fact, 12 entries"]
        );
    }

    #[test]
    fn a_hit_whose_body_did_not_read_is_a_note_naming_the_document_and_the_version() {
        let torn = VersionId::of(b"torn");
        let hit = Hit {
            row: row(&lantern(), "lantern/relay", "Pin four"),
            lines: Vec::new(),
            label_spans: Vec::new(),
            unread: Some(Unread {
                version: Some(torn.clone()),
                why: Why::Missing {
                    text: "its file is not there".to_owned(),
                },
            }),
        };
        let whole = Hit {
            unread: None,
            ..hit.clone()
        };
        assert_eq!(
            vec![whole, hit].notes(),
            [format!(
                "lantern/relay: version {} does not read: its file is not there",
                torn.short()
            )]
        );
    }

    fn log(versions: Vec<Logged>) -> Log {
        Log {
            machine: None,
            machines: Vec::new(),
            versions,
        }
    }

    #[test]
    fn a_logged_version_is_a_line_naming_its_document_by_label_or_by_short_id() {
        let logged = |seed: &[u8], machine: &str, change: &str| Logged {
            document: atlas(),
            label: atlas().short().to_owned(),
            version: VersionId::of(seed),
            written: stamp(WRITTEN),
            machine: to(machine),
            change: change.to_owned(),
            ended: None,
            row: None,
        };
        let mut renamed = logged(b"left", "desk", "rename");
        renamed.document = lantern();
        renamed.label = "lantern/relay".to_owned();
        renamed.row = Some(row(&lantern(), "lantern/relay", "Pin four"));
        let short = |seed: &[u8]| VersionId::of(seed).short().to_owned();
        assert_eq!(
            log(vec![renamed, logged(b"right", "phone", "new")]).text(),
            format!(
                "2026-10-09T18:22:41.118+01:00  desk  {}  lantern/relay  rename\n\
                 2026-10-09T18:22:41.118+01:00  phone  {}  a71a5000  new\n",
                short(b"left"),
                short(b"right")
            )
        );
        let mut ended = logged(b"left", "desk", "end");
        ended.ended = Some("retired".to_owned());
        assert_eq!(
            log(vec![ended]).text(),
            format!(
                "2026-10-09T18:22:41.118+01:00  desk  {}  a71a5000  ended retired\n",
                short(b"left")
            )
        );
        assert_eq!(log(Vec::new()).text(), "");
    }
}

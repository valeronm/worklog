use std::fmt::Write as _;

use super::{Render, change_or_ending, line, linker_line, written};
use worklog_app::show::{Diff, History, Linker, Shown, ShownVersion, Unread};
use worklog_app::{Reference, counted};
use worklog_domain::id::VersionId;
use worklog_domain::version::Stamp;
use worklog_render::diff::{UNTERMINATED, hunks};
use worklog_render::{against, ended, unread_notes};
use worklog_schema::KindOf;

fn naming(
    version: &VersionId,
    at: &Stamp,
    machine: &Reference,
    change: &str,
    ended: Option<&str>,
) -> Vec<String> {
    vec![
        version.short().to_owned(),
        written(at),
        machine.label.clone(),
        change_or_ending(change, ended),
    ]
}

fn headed(text: &mut String, version: &ShownVersion, held: &str) {
    let fields = naming(
        &version.version,
        &version.written,
        &version.machine,
        &version.change,
        version.ended.as_deref(),
    );
    let _ = writeln!(text, "==== {}", fields.join("  "));
    text.push_str(held);
    if !held.is_empty() && !held.ends_with('\n') {
        text.push('\n');
    }
}

fn unread(label: &str, files: &[Unread]) -> Vec<String> {
    (unread_notes(files).iter())
        .map(|note| format!("{label}: {note}"))
        .collect()
}

// An entry's links cite what was true on its day.
fn linked_from(text: &mut String, linkers: &[Linker]) {
    if linkers.is_empty() {
        return;
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    let _ = writeln!(text, "==== linked from");
    let (entries, rest): (Vec<_>, Vec<_>) =
        (linkers.iter()).partition(|linker| linker.row.kind == KindOf::Entry);
    for linker in rest {
        linker_line(text, linker);
    }
    if !entries.is_empty() {
        let _ = writeln!(
            text,
            "{}",
            counted(entries.len(), KindOf::Entry.word(), KindOf::Entry.plural())
        );
    }
}

impl Render for Shown {
    fn text(&self) -> String {
        let mut text = String::new();
        match self {
            Shown::Document(document) => {
                let ended = document.heads.iter().any(|head| head.ended.is_some());
                for head in &document.heads {
                    if document.forked || ended {
                        headed(&mut text, head, &head.text);
                    } else {
                        text.push_str(&head.text);
                    }
                }
                linked_from(&mut text, &document.linked_from);
            }
            Shown::Version(compared) => {
                headed(&mut text, &compared.version, &compared.version.text);
            }
        }
        text
    }

    fn notes(&self) -> Vec<String> {
        let Shown::Document(document) = self else {
            return Vec::new();
        };
        let mut notes = unread(&document.label, &document.unreadable);
        if document.forked {
            notes.push(format!("{}: forked: resolve it", document.label));
        }
        notes
    }
}

fn label(shown: &Shown) -> &str {
    match shown {
        Shown::Document(document) => &document.label,
        Shown::Version(compared) => &compared.label,
    }
}

fn each_under_its_label(shown: &[Shown], text_of: impl Fn(&Shown) -> String) -> String {
    let mut text = String::new();
    for shown in shown {
        let _ = writeln!(text, "======== {}", label(shown));
        text.push_str(&text_of(shown));
        if !text.ends_with('\n') {
            text.push('\n');
        }
    }
    text
}

impl Render for Vec<Shown> {
    fn text(&self) -> String {
        each_under_its_label(self, Shown::text)
    }

    fn notes(&self) -> Vec<String> {
        self.iter().flat_map(Shown::notes).collect()
    }
}

pub(in super::super) struct EachBody<'a>(pub(in super::super) &'a [Shown]);

impl Render for EachBody<'_> {
    fn text(&self) -> String {
        each_under_its_label(self.0, |shown| Bodies(shown).text())
    }

    fn notes(&self) -> Vec<String> {
        (self.0.iter())
            .flat_map(|shown| Bodies(shown).notes())
            .collect()
    }
}

pub(in super::super) struct Bodies<'a>(pub(in super::super) &'a Shown);

impl Render for Bodies<'_> {
    // Only a fork's bodies are headed: one body has nothing to be told apart from.
    fn text(&self) -> String {
        match self.0 {
            Shown::Document(document) if document.forked => {
                let mut text = String::new();
                for head in &document.heads {
                    headed(&mut text, head, &head.body);
                }
                text
            }
            Shown::Document(document) => {
                (document.heads.iter().map(|head| head.body.as_str())).collect()
            }
            Shown::Version(compared) => compared.version.body.clone(),
        }
    }

    // A fork's headings carry each head's ending.
    fn notes(&self) -> Vec<String> {
        let mut notes = self.0.notes();
        let (label, reason) = match self.0 {
            Shown::Document(document) if document.forked => return notes,
            Shown::Document(document) => (&document.label, &document.ended),
            Shown::Version(compared) => (&compared.label, &compared.document_ended),
        };
        if let Some(reason) = reason {
            notes.push(format!("{label}: {}", ended(reason)));
        }
        notes
    }
}

impl Render for History {
    fn text(&self) -> String {
        let mut text = String::new();
        for version in &self.versions {
            let mut fields = naming(
                &version.version,
                &version.written,
                &version.machine,
                &version.change,
                version.ended.as_deref(),
            );
            if version.head {
                fields.push("head".to_owned());
            }
            line(&mut text, &fields);
        }
        text
    }

    fn notes(&self) -> Vec<String> {
        unread(&self.label, &self.unreadable)
    }
}

fn changes(before: &str, after: &str) -> String {
    let hunks = hunks(before, after);
    if hunks.is_empty() {
        return "no changes\n".to_owned();
    }
    let mut text = String::new();
    for hunk in hunks {
        let _ = writeln!(text, "{}", hunk.header);
        for line in hunk.lines {
            let _ = write!(text, "{}{}{}", line.mark.sign(), line.text, line.terminator);
            if line.terminator.is_empty() {
                let _ = writeln!(text, "\n{UNTERMINATED}");
            }
        }
    }
    text
}

impl Render for Diff {
    fn text(&self) -> String {
        let mut text = String::new();
        for side in &self.sides {
            let _ = writeln!(text, "--- {}\n+++ {}", against(side).words, self.label);
            text.push_str(&changes(&side.before, &self.after));
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{WRITTEN, stamp, to, to_ended};
    use super::*;
    use worklog_app::show::{Compared, Linked, ShownDocument, ShownVersion, Side};
    use worklog_app::testing::history_row;
    use worklog_domain::document::Unreadable;
    use worklog_domain::id::VersionId;
    use worklog_domain::testing::lantern;
    use worklog_domain::version::ReadError;

    const SHOWN: &str = "2026-10-09T18:22:41.118+01:00";

    fn version(seed: &[u8], text: &str) -> ShownVersion {
        ShownVersion {
            version: VersionId::of(seed),
            written: stamp(WRITTEN),
            machine: to("desk"),
            change: "save".to_owned(),
            parents: Vec::new(),
            head: true,
            ended: None,
            text: text.to_owned(),
            fields: Vec::new(),
            body: String::new(),
            links: Vec::new(),
        }
    }

    fn document(heads: Vec<ShownVersion>) -> ShownDocument {
        ShownDocument {
            document: lantern(),
            kind: Some("topic".to_owned()),
            reads_as: None,
            label: "lantern".to_owned(),
            former: Vec::new(),
            forked: heads.len() > 1,
            ended: None,
            heads,
            unreadable: Vec::new(),
            linked_from: Vec::new(),
        }
    }

    fn alone(version: ShownVersion) -> Shown {
        Shown::Version(Box::new(Compared {
            document: lantern(),
            label: "lantern".to_owned(),
            document_ended: None,
            version,
            sides: vec![Side {
                against: None,
                held: true,
                before: "before\n".to_owned(),
            }],
        }))
    }

    fn short(seed: &[u8]) -> String {
        VersionId::of(seed).short().to_owned()
    }

    #[test]
    fn the_links_of_a_version_add_nothing_to_its_text() {
        let body = "+++\nname = \"lantern\"\n+++\nSee [[atlas]] and [[phone]].\n";
        let plain = version(b"left", body);
        let mut linking = plain.clone();
        linking.links = vec![
            Linked {
                text: "atlas".to_owned(),
                target: Some(to_ended("atlas", "retired")),
            },
            Linked {
                text: "phone".to_owned(),
                target: None,
            },
        ];
        assert_eq!(alone(linking.clone()).text(), alone(plain.clone()).text());
        let shown = Shown::Document(document(vec![linking]));
        assert_eq!(shown.text(), body);
        assert_eq!(shown.notes(), Vec::<String>::new());
    }

    fn linker(seed: u8, kind: KindOf, label: &str, by: &[&str]) -> Linker {
        let mut row = worklog_app::testing::row(
            &worklog_domain::id::DocumentId::from_bytes([seed; 16]),
            label,
            "s",
        );
        row.kind = kind;
        Linker {
            row,
            by: by.iter().map(|how| (*how).to_owned()).collect(),
        }
    }

    #[test]
    fn what_links_a_document_follows_its_text_and_entries_are_counted() {
        let mut shown = document(vec![version(b"left", "+++\nname = \"lantern\"\n")]);
        shown.linked_from = vec![
            linker(1, KindOf::Topic, "atlas", &["part_of"]),
            linker(2, KindOf::Fact, "lantern/old", &["link", "ended_by"]),
            linker(3, KindOf::Entry, "2026-09-07-wired", &["link"]),
            linker(4, KindOf::Entry, "2026-09-05-cut", &["link"]),
        ];
        shown.linked_from[1].row.ended = Some("false".to_owned());
        assert_eq!(
            Shown::Document(shown).text(),
            "+++\nname = \"lantern\"\n\
             ==== linked from\n\
             01010101  atlas  s  part_of\n\
             02020202  lantern/old  s  link,ended_by  ended false\n\
             2 entries\n"
        );
    }

    #[test]
    fn a_live_document_is_its_text_alone() {
        let shown = Shown::Document(document(vec![version(
            b"left",
            "+++\nname = \"lantern\"\n",
        )]));
        assert_eq!(shown.text(), "+++\nname = \"lantern\"\n");
        assert_eq!(shown.notes(), Vec::<String>::new());
    }

    #[test]
    fn a_forked_document_names_each_head_and_notes_the_fork() {
        let mut right = version(b"right", "right\n");
        right.machine = to("phone");
        right.change = "rename".to_owned();
        let shown = Shown::Document(document(vec![version(b"left", "left\n"), right]));
        assert_eq!(
            shown.text(),
            format!(
                "==== {}  {SHOWN}  desk  save\nleft\n==== {}  {SHOWN}  phone  rename\nright\n",
                short(b"left"),
                short(b"right")
            )
        );
        assert_eq!(shown.notes(), ["lantern: forked: resolve it"]);
    }

    #[test]
    fn a_head_whose_text_ends_without_a_newline_is_closed_before_the_next_heading() {
        let heads = vec![version(b"left", "left"), version(b"right", "right")];
        assert_eq!(
            Shown::Document(document(heads)).text(),
            format!(
                "==== {}  {SHOWN}  desk  save\nleft\n==== {}  {SHOWN}  desk  save\nright\n",
                short(b"left"),
                short(b"right")
            )
        );
    }

    #[test]
    fn an_ended_document_names_its_one_head() {
        let mut ended = version(b"left", "left\n");
        ended.ended = Some("retired".to_owned());
        ended.change = "end".to_owned();
        let shown = Shown::Document(document(vec![ended]));
        assert_eq!(
            shown.text(),
            format!(
                "==== {}  {SHOWN}  desk  ended retired\nleft\n",
                short(b"left")
            )
        );
        assert_eq!(shown.notes(), Vec::<String>::new());
    }

    fn bodied(seed: &[u8], body: &str) -> ShownVersion {
        let mut version = version(seed, &format!("+++\nname = \"lantern\"\n+++\n{body}"));
        body.clone_into(&mut version.body);
        version
    }

    #[test]
    fn a_body_alone_leaves_out_the_fields_and_what_links_the_document() {
        let mut held = document(vec![bodied(b"left", "The wick.\n")]);
        held.linked_from = vec![linker(1, KindOf::Topic, "atlas", &["part_of"])];
        let shown = Shown::Document(held);
        assert_eq!(Bodies(&shown).text(), "The wick.\n");
        assert_eq!(Bodies(&shown).notes(), Vec::<String>::new());

        let version = alone(bodied(b"left", "The wick.\n"));
        assert_eq!(Bodies(&version).text(), "The wick.\n");
    }

    #[test]
    fn a_body_with_no_heading_notes_that_its_document_is_ended() {
        let retired = || Some("retired".to_owned());
        let mut ended = bodied(b"left", "The wick.\n");
        ended.ended = retired();
        let mut held = document(vec![ended.clone()]);
        held.ended = retired();
        let shown = Shown::Document(held.clone());
        assert_eq!(Bodies(&shown).text(), "The wick.\n");
        assert_eq!(Bodies(&shown).notes(), ["lantern: ended retired"]);

        let Shown::Version(mut compared) = alone(bodied(b"left", "The wick.\n")) else {
            panic!("a version");
        };
        compared.document_ended = retired();
        let version = Shown::Version(compared);
        assert_eq!(Bodies(&version).notes(), ["lantern: ended retired"]);

        held.heads.push(ended);
        held.forked = true;
        let fork = Shown::Document(held);
        assert!(Bodies(&fork).text().contains("ended retired\nThe wick.\n"));
        assert_eq!(Bodies(&fork).notes(), ["lantern: forked: resolve it"]);
    }

    #[test]
    fn the_bodies_of_a_fork_come_each_under_its_head_with_the_fork_noted() {
        let heads = vec![bodied(b"left", "left\n"), bodied(b"right", "right")];
        let shown = Shown::Document(document(heads));
        assert_eq!(
            Bodies(&shown).text(),
            format!(
                "==== {}  {SHOWN}  desk  save\nleft\n==== {}  {SHOWN}  desk  save\nright\n",
                short(b"left"),
                short(b"right")
            )
        );
        assert_eq!(Bodies(&shown).notes(), ["lantern: forked: resolve it"]);
    }

    #[test]
    fn a_file_that_does_not_read_is_a_note_beside_what_does() {
        let mut held = document(vec![version(b"left", "left\n")]);
        held.unreadable = [
            Unreadable {
                version: Some(VersionId::of(b"lost")),
                why: ReadError::Corrupt,
            },
            Unreadable {
                version: Some(VersionId::of(b"later")),
                why: ReadError::Newer { format: 9 },
            },
        ]
        .iter()
        .map(Unread::from)
        .collect();
        let notes = [
            format!(
                "lantern: version {} does not read: the bytes do not hash to the file's name",
                short(b"lost")
            ),
            format!(
                "lantern: version {} does not read: written in format 9, a newer one",
                short(b"later")
            ),
        ];
        let shown = Shown::Document(held.clone());
        assert_eq!(shown.text(), "left\n");
        assert_eq!(shown.notes(), notes);

        let history = History {
            document: lantern(),
            label: "lantern".to_owned(),
            ended: None,
            versions: held.heads.into_iter().map(history_row).collect(),
            unreadable: held.unreadable,
        };
        assert_eq!(history.notes(), notes);
    }

    #[test]
    fn a_version_is_its_text_under_a_line_naming_it() {
        let mut old = version(b"left", "left\n");
        old.head = false;
        let shown = alone(old);
        assert_eq!(
            shown.text(),
            format!("==== {}  {SHOWN}  desk  save\nleft\n", short(b"left"))
        );
        assert_eq!(shown.notes(), Vec::<String>::new());
    }

    #[test]
    fn a_history_is_a_line_a_version_with_the_heads_marked() {
        let mut first = version(b"first", "");
        first.head = false;
        first.change = "new".to_owned();
        first.machine = to("phone");
        let history = History {
            document: lantern(),
            label: "lantern".to_owned(),
            ended: None,
            versions: vec![history_row(version(b"left", "")), history_row(first)],
            unreadable: Vec::new(),
        };
        assert_eq!(
            history.text(),
            format!(
                "{}  {SHOWN}  desk  save  head\n{}  {SHOWN}  phone  new\n",
                short(b"left"),
                short(b"first")
            )
        );
        assert_eq!(history.notes(), Vec::<String>::new());
        let mut ended = version(b"left", "");
        ended.ended = Some("false".to_owned());
        ended.change = "end".to_owned();
        let closed = History {
            versions: vec![history_row(ended)],
            ..history.clone()
        };
        assert_eq!(
            closed.text(),
            format!("{}  {SHOWN}  desk  ended false  head\n", short(b"left"))
        );
        let none = History {
            versions: Vec::new(),
            ..history
        };
        assert_eq!(none.text(), "");
    }

    fn hashed(short: &str) -> VersionId {
        VersionId::parse(&format!("b3-{short:0<64}")).expect("the start of a hash")
    }

    fn diff(sides: &[(Option<&str>, &str)], after: &str) -> Diff {
        Diff {
            label: "lantern".to_owned(),
            sides: sides
                .iter()
                .map(|(against, before)| Side {
                    against: against.map(hashed),
                    held: true,
                    before: (*before).to_owned(),
                })
                .collect(),
            after: after.to_owned(),
        }
    }

    #[test]
    fn a_diff_is_unified_over_lines_with_three_of_context() {
        let before = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\n";
        let after = "a\nb\nc\nd\nE\nf\ng\nh\ni\nj\nk\n";
        assert_eq!(
            diff(&[(Some("1a2b3c4d5e6f"), before)], after).text(),
            "--- 1a2b3c4d5e6f\n+++ lantern\n@@ -2,9 +2,10 @@\n b\n c\n d\n-e\n+E\n f\n g\n h\n i\n j\n+k\n"
        );
    }

    #[test]
    fn a_diff_has_one_block_a_side_and_says_when_a_side_is_equal() {
        let after = "name = \"lantern\"\n";
        assert_eq!(
            diff(
                &[
                    (Some("1a2b3c4d5e6f"), after),
                    (Some("6f5e4d3c2b1a"), "name = \"lamp\"\n")
                ],
                after
            )
            .text(),
            "--- 1a2b3c4d5e6f\n+++ lantern\nno changes\n\
             --- 6f5e4d3c2b1a\n+++ lantern\n@@ -1 +1 @@\n-name = \"lamp\"\n+name = \"lantern\"\n"
        );
        assert_eq!(
            diff(&[(None, "")], "a\nb\n").text(),
            "--- nothing\n+++ lantern\n@@ -0,0 +1,2 @@\n+a\n+b\n"
        );
        assert_eq!(diff(&[], after).text(), "");
    }

    #[test]
    fn a_side_whose_version_is_not_held_says_so_over_everything_added() {
        let mut unheld = diff(&[(Some("1a2b3c4d5e6f"), "")], "a\n");
        unheld.sides[0].held = false;
        assert_eq!(
            unheld.text(),
            "--- 1a2b3c4d5e6f (not held)\n+++ lantern\n@@ -0,0 +1 @@\n+a\n"
        );
    }

    #[test]
    fn a_diff_is_what_the_differ_s_own_unified_text_is() {
        let texts = [
            "",
            "a\n",
            "a",
            "a\nb\nc\n",
            "a\r\nb\rc\n",
            "a\r\nB\rc",
            "a\rb\r",
            "\r\n\r",
            "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\n",
            "A\nb\nc\nd\ne\nf\ng\nh\ni\nj\nK",
        ];
        for before in texts {
            for after in texts {
                let unified = if before == after {
                    "no changes\n".to_owned()
                } else {
                    similar::TextDiff::from_lines(before, after)
                        .unified_diff()
                        .context_radius(3)
                        .to_string()
                };
                assert_eq!(changes(before, after), unified, "{before:?} to {after:?}");
            }
        }
    }

    #[test]
    fn a_line_that_ends_in_a_carriage_return_is_printed_with_it_and_nothing_after() {
        assert_eq!(
            diff(&[(Some("1a2b3c4d5e6f"), "a\r\nb\rc\n")], "a\r\nB\rc\n").text(),
            "--- 1a2b3c4d5e6f\n+++ lantern\n@@ -1,3 +1,3 @@\n a\r\n-b\r+B\r c\n"
        );
    }

    #[test]
    fn a_text_that_ends_without_a_newline_is_marked_under_its_last_line() {
        assert_eq!(
            diff(&[(Some("1a2b3c4d5e6f"), "a\nb")], "a\nc\n").text(),
            "--- 1a2b3c4d5e6f\n+++ lantern\n@@ -1,2 +1,2 @@\n a\n-b\n\\ No newline at end of file\n+c\n"
        );
    }
}

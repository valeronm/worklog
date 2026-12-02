//! A document as it stands, and a topic as its document over what is filed under it.

use askama::Template;

use super::home::TopicLine;
use super::links::{Layout, Link, Place, Stamped, Text, doc_href, history_href, marks, with_query};
use super::listing::{Item, entry_items, fact_items, followup_items, leave_out, proposal_items};
use crate::markdown::{Markup, summary_html, to_html};
use worklog_app::list::{ClaimRow, EntryRow, FactRow, TopicClaims, TopicRow};
use worklog_app::show::Linker;
use worklog_app::show::{FieldItem, ShownDocument, ShownField, ShownVersion};
use worklog_app::{FollowupRow, ProposalRow, Reference};
use worklog_render::{ended, unread_notes};
use worklog_schema::KindOf;

pub struct Field {
    pub name: String,
    pub values: Vec<Text>,
}

impl From<&ShownField> for Field {
    fn from(field: &ShownField) -> Field {
        Field {
            name: field.name.clone(),
            values: (field.values.iter())
                .map(|item| match item {
                    FieldItem::Text { text } => Text::plain(text),
                    FieldItem::Reference { reference } => Text::naming(reference),
                })
                .collect(),
        }
    }
}

pub struct Head {
    pub stamp: Stamped,
    pub summary: Option<Markup>,
    pub fields: Vec<Field>,
    pub body: Markup,
}

impl From<&ShownVersion> for Head {
    fn from(version: &ShownVersion) -> Head {
        let mut summary = None;
        let mut fields = Vec::new();
        for field in &version.fields {
            match field.values.as_slice() {
                [FieldItem::Text { text }] if field.name == "summary" => {
                    summary = Some(summary_html(text, Some((&version.links, doc_href))));
                }
                _ => fields.push(Field::from(field)),
            }
        }
        Head {
            stamp: Stamped {
                change: Some(version.change.clone()),
                ended: version.ended.as_deref().map(ended),
                ..Stamped::new(&version.version, &version.written, &version.machine)
            },
            summary,
            fields,
            body: to_html(&version.body, &version.links, doc_href),
        }
    }
}

pub struct Sheet {
    pub label: String,
    pub kind: Option<String>,
    pub history: String,
    // A topic's stats page.
    pub stats: Option<String>,
    pub forked: bool,
    pub marks: Vec<String>,
    pub former: Vec<String>,
    pub notes: Vec<String>,
    pub heads: Vec<Head>,
    pub linked_from: Vec<Item>,
    pub cited_by: Vec<Item>,
}

fn linker_items(linkers: &[&Linker]) -> Vec<Item> {
    (linkers.iter())
        .map(|linker| Item::new(&linker.row, &linker.by.join(", ")))
        .collect()
}

impl From<&ShownDocument> for Sheet {
    fn from(document: &ShownDocument) -> Sheet {
        let (cited_by, linked_from): (Vec<_>, Vec<_>) =
            (document.linked_from.iter()).partition(|linker| linker.row.kind == KindOf::Entry);
        Sheet {
            label: document.label.clone(),
            kind: document.kind.clone(),
            history: history_href(&document.document),
            stats: None,
            forked: document.forked,
            marks: marks(document.forked, document.ended.as_deref()),
            former: document.former.clone(),
            notes: unread_notes(&document.unreadable),
            heads: document.heads.iter().map(Head::from).collect(),
            linked_from: linker_items(&linked_from),
            cited_by: linker_items(&cited_by),
        }
    }
}

#[derive(Template)]
#[template(path = "document.html")]
pub struct DocumentPage {
    pub layout: Layout,
    pub document: Sheet,
}

impl DocumentPage {
    pub fn new(document: &ShownDocument) -> DocumentPage {
        DocumentPage {
            layout: Layout::at(None),
            document: Sheet::from(document),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Parts,
    Facts,
    Ideas,
    Followups,
    Proposals,
    Entries,
    Claims,
}

impl Section {
    const ALL: [Section; 7] = [
        Section::Parts,
        Section::Facts,
        Section::Ideas,
        Section::Followups,
        Section::Proposals,
        Section::Entries,
        Section::Claims,
    ];
    pub const FIRST: Section = Section::Facts;

    pub fn named(show: &str) -> Option<Section> {
        Section::ALL
            .into_iter()
            .find(|section| section.key() == show)
    }

    fn key(self) -> &'static str {
        match self {
            Section::Parts => "parts",
            Section::Facts => "facts",
            Section::Ideas => "ideas",
            Section::Followups => "followups",
            Section::Proposals => "proposals",
            Section::Entries => "entries",
            Section::Claims => "claims",
        }
    }

    fn listing(self) -> Option<Place> {
        match self {
            Section::Parts | Section::Claims => None,
            Section::Facts => Some(Place::Facts),
            Section::Ideas => Some(Place::Ideas),
            Section::Followups => Some(Place::Followups),
            Section::Proposals => Some(Place::Proposals),
            Section::Entries => Some(Place::Entries),
        }
    }

    fn name(self) -> &'static str {
        (self.listing()).map_or_else(
            || match self {
                Section::Parts => "Parts",
                _ => "Claims",
            },
            Place::title,
        )
    }
}

pub struct Held<'r> {
    pub parts: &'r [TopicRow],
    pub facts: &'r [FactRow],
    pub ideas: &'r [FactRow],
    pub followups: &'r [FollowupRow],
    pub proposals: &'r [ProposalRow],
    pub entries: &'r [EntryRow],
    pub claims: &'r TopicClaims,
}

/// The topic or the machine on the other side of claims naming the page's topic, with the
/// claims.
pub struct ClaimLine {
    pub other: Text,
    pub places: Vec<ClaimPlace>,
}

pub struct ClaimPlace {
    /// The claim's directory, or `anywhere`, linking the claim.
    pub directory: Link,
    pub marks: Vec<String>,
}

fn claim_lines(claims: &TopicClaims) -> Vec<ClaimLine> {
    let mut lines = lines_by(&claims.held, |row| &row.topic);
    lines.extend(lines_by(&claims.placing, |row| &row.machine));
    lines
}

// The rows come sorted by `side`.
fn lines_by(rows: &[ClaimRow], side: fn(&ClaimRow) -> &Reference) -> Vec<ClaimLine> {
    rows.chunk_by(|a, b| side(a).document == side(b).document)
        .map(|of_side| ClaimLine {
            other: Text::naming(side(&of_side[0])),
            places: (of_side.iter())
                .map(|row| ClaimPlace {
                    directory: Link::to(
                        &row.document,
                        row.directory.as_deref().unwrap_or("anywhere"),
                        None,
                    ),
                    marks: (marks(row.forked, None).into_iter())
                        .chain(row.missing().map(|_| "missing".to_owned()))
                        .collect(),
                })
                .collect(),
        })
        .collect()
}

pub enum Body {
    Parts(Vec<TopicLine>),
    Claims(Vec<ClaimLine>),
    Rows(Vec<Item>),
}

impl Body {
    pub fn is_empty(&self) -> bool {
        match self {
            Body::Parts(parts) => parts.is_empty(),
            Body::Claims(claims) => claims.is_empty(),
            Body::Rows(rows) => rows.is_empty(),
        }
    }
}

pub struct Tab {
    pub name: &'static str,
    pub href: String,
    pub count: usize,
    pub current: bool,
}

#[derive(Template)]
#[template(path = "topic.html")]
pub struct TopicPage {
    pub layout: Layout,
    pub document: Sheet,
    pub tabs: Vec<Tab>,
    pub section: &'static str,
    // None for the parts and the claims, which no listing page shows.
    pub listing: Option<String>,
    pub body: Body,
}

impl TopicPage {
    pub fn new(document: &ShownDocument, held: &Held, section: Section) -> TopicPage {
        let here = doc_href(&document.document);
        let rows = |mut rows: Vec<Item>| {
            leave_out(&mut rows, &here);
            Body::Rows(rows)
        };
        let body = match section {
            Section::Parts => Body::Parts(held.parts.iter().map(TopicLine::from).collect()),
            Section::Claims => Body::Claims(claim_lines(held.claims)),
            Section::Facts => rows(fact_items(held.facts)),
            Section::Ideas => rows(fact_items(held.ideas)),
            Section::Followups => rows(followup_items(held.followups)),
            Section::Proposals => rows(proposal_items(held.proposals)),
            Section::Entries => rows(entry_items(held.entries)),
        };
        let claimed = claim_lines(held.claims).len();
        let shown = |tab: &Section| *tab != Section::Claims || claimed > 0 || *tab == section;
        let tabs = Section::ALL.into_iter().filter(shown).map(|tab| Tab {
            name: tab.name(),
            href: if tab == Section::FIRST {
                here.clone()
            } else {
                format!("{here}?show={}", tab.key())
            },
            count: match tab {
                Section::Parts => held.parts.len(),
                Section::Facts => held.facts.len(),
                Section::Ideas => held.ideas.len(),
                Section::Followups => held.followups.len(),
                Section::Proposals => held.proposals.len(),
                Section::Entries => held.entries.len(),
                Section::Claims => claimed,
            },
            current: tab == section,
        });
        let id = document.document.to_string();
        let under = |place: Place| with_query(place.route(), &[("topic", Some(&id))]);
        TopicPage {
            layout: Layout::at(Some(Place::Topics)),
            document: Sheet {
                stats: Some(under(Place::Stats)),
                ..Sheet::from(document)
            },
            tabs: tabs.collect(),
            section: section.name(),
            listing: section.listing().map(under),
            body,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::testing::version;
    use worklog_app::testing::NOW;

    #[test]
    fn a_head_links_its_version_its_machine_and_each_document_a_field_refers_to() {
        let shown = version(b"left");
        let head = Head::from(&shown);
        let stamp = &head.stamp;
        assert_eq!(stamp.version.text, shown.version.short());
        assert_eq!(stamp.version.href, format!("/doc/{}", shown.version));
        assert_eq!(stamp.machine.href, "/doc/09090909090909090909090909090909");
        assert_eq!(stamp.written, "2026-10-09T18:22:41.118+01:00");
        assert_eq!(stamp.written_full, NOW);
        let values: Vec<Vec<(&str, Option<&str>)>> = (head.fields.iter())
            .map(|field| {
                (field.values.iter())
                    .map(|value| (value.words(), value.link().map(|link| link.href.as_str())))
                    .collect()
            })
            .collect();
        assert_eq!(
            values,
            [
                vec![("lantern", None)],
                vec![
                    ("atlas", Some("/doc/04040404040404040404040404040404")),
                    ("phone", Some("/doc/05050505050505050505050505050505"))
                ],
            ]
        );
        assert_eq!(head.body.to_string(), "<p>Lit.</p>\n");
    }
}

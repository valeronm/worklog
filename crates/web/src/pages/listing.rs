//! The pages that are a list of documents, a row each.

use askama::Template;

use super::links::{Layout, Line, Link, Place, Text, doc_links, ended_switch};
use super::versions::document_link;
use crate::markdown::{Markup, marked, summary_marked};
use worklog_app::check::{Check, Finding};
use worklog_app::list::{EntryRow, FactRow};
use worklog_app::search::{Hit, Query};
use worklog_app::show::Shown;
use worklog_app::{FollowupRow, ProposalRow, Reference, Row, TriggerShown, counted};
use worklog_render::{check_summary, hit_lines, trigger_state};

pub struct Item {
    pub line: Line,
    pub lead: Vec<Text>,
    pub topics: Vec<Link>,
    pub details: Vec<Vec<Text>>,
    pub lines: Vec<Markup>,
    pub more: Option<String>,
    pub due: bool,
}

impl Item {
    pub(super) fn new(row: &Row, lead: &str) -> Item {
        Item {
            line: Line::from(row),
            lead: vec![Text::plain(lead)],
            topics: doc_links(&row.topics),
            details: Vec::new(),
            lines: Vec::new(),
            more: None,
            due: false,
        }
    }
}

impl From<&FollowupRow> for Item {
    fn from(followup: &FollowupRow) -> Item {
        let state = trigger_state(followup);
        let why = match &followup.trigger {
            Some(TriggerShown::LookAgain { why, .. }) => Some(vec![Text::plain(why)]),
            Some(TriggerShown::Touching { .. }) | None => None,
        };
        let naming =
            |word: &str, document: &Reference| vec![Text::plain(word), Text::naming(document)];
        let entry = (followup.entry.as_ref()).map(|entry| naming("in", entry));
        let about = (followup.about.as_ref()).map(|about| naming("about", about));
        let mut item = Item::new(&followup.row, &state.words);
        item.lead.extend(state.touching.map(Text::naming));
        Item {
            details: [why, entry, about].into_iter().flatten().collect(),
            due: followup.due,
            ..item
        }
    }
}

impl From<&ProposalRow> for Item {
    fn from(proposal: &ProposalRow) -> Item {
        let note = (proposal.note.as_deref()).map(|note| vec![Text::plain(note)]);
        let about =
            (proposal.about.as_ref()).map(|about| vec![Text::plain("about"), Text::naming(about)]);
        Item {
            details: [note, about].into_iter().flatten().collect(),
            ..Item::new(&proposal.row, proposal.job.word())
        }
    }
}

pub(super) fn leave_out(rows: &mut [Item], href: &str) {
    for row in rows {
        row.topics.retain(|chip| chip.href != href);
    }
}

pub(super) fn fact_items(rows: &[FactRow]) -> Vec<Item> {
    (rows.iter())
        .map(|fact| Item::new(&fact.row, &format!("confirmed {}", fact.confirmed)))
        .collect()
}

pub(super) fn entry_items(rows: &[EntryRow]) -> Vec<Item> {
    (rows.iter())
        .map(|entry| Item::new(&entry.row, &entry.date.to_string()))
        .collect()
}

pub(super) fn followup_items(rows: &[FollowupRow]) -> Vec<Item> {
    rows.iter().map(Item::from).collect()
}

pub(super) fn proposal_items(rows: &[ProposalRow]) -> Vec<Item> {
    rows.iter().map(Item::from).collect()
}

pub struct Scope<'q> {
    pub topic: Option<&'q str>,
    // The document `topic` names.
    pub under: Option<Link>,
    pub on: Option<&'q str>,
    pub ended: bool,
}

pub fn shown_link(shown: &Shown) -> Link {
    match shown {
        Shown::Document(document) => Link::to(
            &document.document,
            &document.label,
            document.ended.as_deref(),
        ),
        Shown::Version(compared) => document_link(compared),
    }
}

#[derive(Template)]
#[template(path = "listing.html")]
pub struct Listing {
    pub layout: Layout,
    pub title: &'static str,
    pub count: String,
    pub on: Option<String>,
    pub under: Option<Link>,
    pub ended_switch: Link,
    pub rows: Vec<Item>,
}

impl Listing {
    fn new(
        place: Place,
        (one, several): (&str, &str),
        scope: Scope,
        mut rows: Vec<Item>,
    ) -> Listing {
        if let Some(under) = &scope.under {
            leave_out(&mut rows, &under.href);
        }
        let parameters = [("topic", scope.topic), ("on", scope.on)];
        Listing {
            layout: Layout::at(Some(place)),
            title: place.title(),
            count: counted(rows.len(), one, several),
            on: scope.on.map(str::to_owned),
            under: scope.under,
            ended_switch: ended_switch(place.route(), &parameters, scope.ended),
            rows,
        }
    }

    pub fn facts(rows: &[FactRow], scope: Scope) -> Listing {
        let nouns = ("fact", "facts");
        Listing::new(Place::Facts, nouns, scope, fact_items(rows))
    }

    pub fn ideas(rows: &[FactRow], scope: Scope) -> Listing {
        let nouns = ("idea", "ideas");
        Listing::new(Place::Ideas, nouns, scope, fact_items(rows))
    }

    pub fn entries(rows: &[EntryRow], scope: Scope) -> Listing {
        let nouns = ("entry", "entries");
        Listing::new(Place::Entries, nouns, scope, entry_items(rows))
    }

    pub fn followups(rows: &[FollowupRow], scope: Scope) -> Listing {
        let nouns = ("follow-up", "follow-ups");
        Listing::new(Place::Followups, nouns, scope, followup_items(rows))
    }

    pub fn proposals(rows: &[ProposalRow], scope: Scope) -> Listing {
        let nouns = ("proposal", "proposals");
        Listing::new(Place::Proposals, nouns, scope, proposal_items(rows))
    }
}

#[derive(Template)]
#[template(path = "search.html")]
pub struct SearchPage<'q> {
    pub layout: Layout,
    pub asked: &'q Query<'q>,
    pub problem: Option<String>,
    pub count: Option<String>,
    pub rows: Vec<Item>,
}

impl<'q> SearchPage<'q> {
    pub fn form(asked: &'q Query<'q>) -> SearchPage<'q> {
        SearchPage {
            layout: Layout::at(None),
            asked,
            problem: None,
            count: None,
            rows: Vec::new(),
        }
    }

    pub fn found(asked: &'q Query<'q>, hits: &[Hit], under: Option<&str>) -> SearchPage<'q> {
        let rows = hits.iter().map(|hit| {
            let summary = hit.row.summary.trim();
            let (shown, more) = hit_lines(&hit.lines);
            let lines = (shown.iter())
                .map(|line| {
                    if line.text == summary {
                        summary_marked(&line.text, &line.spans)
                    } else {
                        marked(&line.text, &line.spans)
                    }
                })
                .collect();
            let mut item = Item::new(&hit.row, hit.row.kind.word());
            item.line.label = marked(&hit.row.label, &hit.label_spans);
            Item {
                lines,
                more,
                ..item
            }
        });
        let mut rows: Vec<Item> = rows.collect();
        if let Some(under) = under {
            leave_out(&mut rows, under);
        }
        SearchPage {
            count: Some(counted(hits.len(), "document matches", "documents match")),
            rows,
            ..SearchPage::form(asked)
        }
    }

    pub fn failed(asked: &'q Query<'q>, why: String) -> SearchPage<'q> {
        SearchPage {
            problem: Some(why),
            ..SearchPage::form(asked)
        }
    }
}

pub struct Found {
    pub title: Text,
    pub what: String,
}

fn findings(found: &[Finding]) -> Vec<Found> {
    (found.iter())
        .map(|finding| Found {
            title: match &finding.document {
                Some(document) => {
                    Text::Link(Link::to(document, &finding.label, finding.ended.as_deref()))
                }
                None => Text::plain(&finding.label),
            },
            what: finding.what.clone(),
        })
        .collect()
}

#[derive(Template)]
#[template(path = "check.html")]
pub struct CheckPage {
    pub layout: Layout,
    pub problem_count: String,
    pub notice_count: String,
    pub forks: Link,
    pub problems: Vec<Found>,
    pub notices: Vec<Found>,
}

impl CheckPage {
    pub fn new(check: &Check) -> CheckPage {
        let summary = check_summary(check);
        CheckPage {
            layout: Layout::at(Some(Place::Check)),
            problem_count: summary.problems,
            notice_count: summary.notices,
            forks: Link::plain(summary.forks, Place::Forks.route().to_owned()),
            problems: findings(&check.problems),
            notices: findings(&check.notices),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use worklog_domain::id::DocumentId;

    #[test]
    fn a_finding_links_its_label_when_it_has_a_document_and_escapes_it() {
        let finding = |document: Option<DocumentId>| Finding {
            document,
            label: "<b>lamp</b>".to_owned(),
            ended: None,
            what: "holds <i>this</i>".to_owned(),
        };
        let lamp = DocumentId::from_bytes([7; 16]);
        let html = CheckPage::new(&Check {
            problems: vec![finding(Some(lamp.clone()))],
            notices: vec![finding(None)],
            fork_count: 0,
        })
        .render()
        .expect("a page");
        assert!(
            html.contains(&format!(
                "<li><a class=\"title\" href=\"/doc/{lamp}\">&#60;b&#62;lamp&#60;/b&#62;</a> \
                 <span class=\"problem\">holds &#60;i&#62;this&#60;/i&#62;</span></li>"
            )),
            "{html}"
        );
        assert!(
            html.contains(
                "<li><span class=\"title\">&#60;b&#62;lamp&#60;/b&#62;</span> \
                 <span class=\"notice\">holds &#60;i&#62;this&#60;/i&#62;</span></li>"
            ),
            "{html}"
        );
        assert!(!html.contains("<b>"), "{html}");
    }
}

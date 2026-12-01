use alloc::borrow::ToOwned;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cmp::Reverse;

use serde::Serialize;

use crate::heads::{holding_heads, kind_of, texts};
use crate::index::Topics;
use crate::lookup::Lookup;
use crate::rows::{self, Row};
use crate::{Failure, ReadDeps};
use worklog_domain::document::Document;
use worklog_domain::id::DocumentId;
use worklog_domain::version::Header;
use worklog_schema::{Content, KindOf};

/// A document whose heads, as `holding_heads` picks them, link the one shown or hold its id
/// under one of its kind's `pointing_keys`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Linker {
    pub row: Row,
    /// `link` for a `[[link]]`, then each key holding the id, each once.
    pub by: Vec<String>,
}

const LINK: &str = "link";

impl Linker {
    /// Whether it holds the document's id under a field, and not only in a link.
    pub(crate) fn refers(&self) -> bool {
        self.by.iter().any(|way| way != LINK)
    }
}

fn linked(lookup: &Lookup, heads: &[&Header]) -> Result<BTreeSet<DocumentId>, Failure> {
    let mut linked = BTreeSet::new();
    for head in heads {
        for (text, stored) in &head.links.0 {
            linked.extend(lookup.linked_now(text, stored.as_ref())?);
        }
    }
    Ok(linked)
}

fn pointing(
    heads: &[&Header],
    linked: &BTreeSet<DocumentId>,
    kind: KindOf,
    target: &DocumentId,
) -> Vec<String> {
    let mut by = Vec::new();
    if linked.contains(target) {
        by.push(LINK.to_owned());
    }
    let holds =
        |key: &str| (heads.iter()).any(|head| texts(&head.fields, key).contains(&target.as_str()));
    by.extend(
        kind.pointing_keys()
            .filter(|key| holds(key))
            .map(str::to_owned),
    );
    by
}

/// The documents linking `target`, the ended ones too when `ended`: entries last and the
/// newest first, the rest by label.
pub fn linked_from(
    deps: &ReadDeps,
    target: &DocumentId,
    ended: bool,
) -> Result<Vec<Linker>, Failure> {
    linkers(&Lookup::new(deps.store), target, ended)
}

pub(crate) fn linkers(
    lookup: &Lookup,
    target: &DocumentId,
    ended: bool,
) -> Result<Vec<Linker>, Failure> {
    let targets = BTreeSet::from([target.clone()]);
    let mut linkers = linkers_of_each(lookup, &targets, ended)?;
    Ok(linkers.remove(target).unwrap_or_default())
}

type Linking = (Vec<Rc<Document>>, BTreeMap<DocumentId, Vec<String>>);

// Every document's heads are read once, whatever the number of targets.
pub(super) fn linkers_of_each(
    lookup: &Lookup,
    targets: &BTreeSet<DocumentId>,
    ended: bool,
) -> Result<BTreeMap<DocumentId, Vec<Linker>>, Failure> {
    let topics = Topics::load(lookup)?;
    let mut linking: BTreeMap<&DocumentId, Linking> =
        (targets.iter().map(|target| (target, Linking::default()))).collect();
    for document in lookup.everything()? {
        let Some(kind) = kind_of(&document) else {
            continue;
        };
        let heads = holding_heads(&document, kind, ended);
        let linked = linked(lookup, &heads)?;
        for (target, (matched, ways)) in &mut linking {
            let by = pointing(&heads, &linked, kind, target);
            if document.id() != *target && !by.is_empty() {
                ways.insert(document.id().clone(), by);
                matched.push(Rc::clone(&document));
            }
        }
    }
    let ordered = (linking.into_iter())
        .map(|(target, (matched, ways))| (target.clone(), ordered(&topics, &matched, ways, ended)));
    Ok(ordered.collect())
}

fn ordered(
    topics: &Topics,
    matched: &[Rc<Document>],
    mut ways: BTreeMap<DocumentId, Vec<String>>,
    ended: bool,
) -> Vec<Linker> {
    let (mut rest, mut entries) = (Vec::new(), Vec::new());
    for shown in rows::shown(topics, matched, ended) {
        let by = ways.remove(&shown.row.document).unwrap_or_default();
        let linker = Linker { row: shown.row, by };
        match shown.record.content {
            Content::Entry(entry) => entries.push((entry.date, linker)),
            _ => rest.push(linker),
        }
    }
    rows::by_label(&mut rest, |linker| &linker.row);
    entries.sort_by(|(a, first), (b, second)| {
        (Reverse(*a), &first.row.label).cmp(&(Reverse(*b), &second.row.label))
    });
    rest.extend(entries.into_iter().map(|(_, linker)| linker));
    rest
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read::show::{Shown, ShownDocument, show};
    use crate::testing::{
        ENDED, ENDED_FACT, World, entry, entry_fields, fact, fact_fields, followup, head, part_of,
        topic, topic_fields, world,
    };
    use alloc::format;
    use worklog_domain::ports::Store;
    use worklog_domain::testing::after;

    fn shown_document(world: &World, address: &str) -> ShownDocument {
        match show(&world.deps().read(), address).unwrap() {
            Shown::Document(document) => document,
            Shown::Version(_) => panic!("expected a document"),
        }
    }

    fn linkers_of(world: &World, address: &str, ended: bool) -> Vec<Linker> {
        let target = shown_document(world, address).document;
        linked_from(&world.deps().read(), &target, ended).unwrap()
    }

    fn linkers(world: &World, address: &str) -> Vec<(String, Vec<String>)> {
        (linkers_of(world, address, false).into_iter())
            .map(|linker| (linker.row.label, linker.by))
            .collect()
    }

    fn linking_fact(
        world: &World,
        topic: &DocumentId,
        name: &str,
        rest: &str,
        target: (&str, Option<&DocumentId>),
    ) -> DocumentId {
        let id = fact(world, topic, name, "");
        let body = format!("See [[{}]].\n", target.0);
        world.amend_linking(&id, &fact_fields(topic, name, "s", rest), &body, &[target]);
        id
    }

    fn by(how: &[&str]) -> Vec<String> {
        how.iter().map(|how| (*how).to_owned()).collect()
    }

    fn linking_entry(world: &World, date: &str, name: &str, target: &DocumentId) -> DocumentId {
        let id = entry(world, date, name, &[]);
        let fields = entry_fields(world, date, name, &[]);
        world.amend_linking(&id, &fields, "See [[it]].\n", &[("it", Some(target))]);
        id
    }

    #[test]
    fn a_document_is_linked_from_what_links_it_or_is_about_it_and_not_from_what_is_filed_on_it() {
        let (world, lantern) = world();
        let atlas = topic(&world, "atlas", &part_of(&[&lantern]));
        linking_fact(
            &world,
            &lantern,
            "relay-pin",
            "",
            ("lantern", Some(&lantern)),
        );
        linking_fact(&world, &atlas, "spare", "", ("lantern", None));
        let fields = topic_fields("lantern", "");
        world.amend_linking(
            &lantern,
            &fields,
            "See [[lantern]].\n",
            &[("lantern", Some(&lantern))],
        );
        let about = followup(
            &world,
            &[&atlas],
            "check",
            &format!("about = \"{lantern}\"\ntouching = \"{atlas}\"\n"),
        );
        entry(&world, "2026-09-05", "filed", &[&lantern]);
        linking_entry(&world, "2026-09-06", "cited", &lantern);
        let found: BTreeMap<_, _> = linkers(&world, "lantern").into_iter().collect();
        assert_eq!(
            found,
            [
                ("atlas".to_owned(), by(&["part_of"])),
                (about.short().to_owned(), by(&["about"])),
                ("lantern/relay-pin".to_owned(), by(&["link"])),
                ("atlas/spare".to_owned(), by(&["link"])),
                ("2026-09-06-cited".to_owned(), by(&["link"])),
            ]
            .into_iter()
            .collect()
        );
        assert_eq!(
            linkers(&world, "atlas"),
            [(about.short().to_owned(), by(&["touching"]))]
        );
        assert_eq!(linkers(&world, "desk"), []);
        assert_eq!(shown_document(&world, "lantern").linked_from, []);
    }

    #[test]
    fn an_ended_document_linking_one_is_listed_only_with_the_ended_ones() {
        let (world, lantern) = world();
        linking_fact(
            &world,
            &lantern,
            "relay-pin",
            ENDED_FACT,
            ("lantern", Some(&lantern)),
        );
        assert_eq!(linkers(&world, "lantern"), []);
        let linked = linkers_of(&world, "lantern", true);
        assert_eq!(linked.len(), 1);
        assert_eq!(linked[0].row.label, "lantern/relay-pin");
        assert_eq!(linked[0].row.ended.as_deref(), Some("false"));
    }

    fn forked_topic(world: &World, name: &str, left: &str, right: &str) {
        let root = head(world, &topic(world, name, ""));
        for (rest, body) in [(left, "left\n"), (right, "right\n")] {
            let version = after(&[&root], &topic_fields(name, rest), body);
            world.store.put(&version).unwrap();
        }
    }

    #[test]
    fn a_fork_links_a_document_through_its_unended_heads_alone() {
        let (world, lantern) = world();
        let linking = part_of(&[&lantern]);
        forked_topic(&world, "atlas", &format!("{linking}{ENDED}"), "");
        assert_eq!(linkers_of(&world, "lantern", true), []);
        forked_topic(&world, "compass", &linking, "");
        assert_eq!(
            linkers(&world, "lantern"),
            [("compass".to_owned(), by(&["part_of"]))]
        );
    }

    #[test]
    fn entries_come_after_the_rest_the_newest_first_and_by_name_within_a_day() {
        let (world, lantern) = world();
        linking_entry(&world, "2026-09-05", "older", &lantern);
        linking_entry(&world, "2026-09-07", "wired", &lantern);
        linking_entry(&world, "2026-09-07", "cut", &lantern);
        linking_fact(&world, &lantern, "spare", "", ("lantern", Some(&lantern)));
        let labels: Vec<String> = (linkers(&world, "lantern").into_iter())
            .map(|(label, _)| label)
            .collect();
        assert_eq!(
            labels,
            [
                "lantern/spare",
                "2026-09-07-cut",
                "2026-09-07-wired",
                "2026-09-05-older"
            ]
        );
    }
}

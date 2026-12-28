use alloc::borrow::ToOwned;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::borrow::Borrow;
use core::fmt;

use serde::Serialize;

use crate::heads::{all_ended, kind_of, readable_heads, unended_heads};
use crate::lookup::{Lookup, no_such_document, not_a};
use crate::{Failure, rows};
use worklog_domain::document::{Document, State};
use worklog_domain::id::DocumentId;
use worklog_schema::graph::{Edges, closes_cycle};
use worklog_schema::kind::{Reference, Role};
use worklog_schema::{Claim, Content, KindOf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Misfit {
    Missing,
    NotA(KindOf),
    Unread,
    Ended,
}

impl fmt::Display for Misfit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Misfit::Missing => f.write_str("is no document"),
            Misfit::NotA(kind) => f.write_str(&not_a(*kind)),
            Misfit::Unread => f.write_str("does not read"),
            Misfit::Ended => f.write_str("is ended"),
        }
    }
}

/// Printed as the line `check` reports the link with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StaleLink {
    /// The target between the brackets with the spaces around it trimmed and its case kept.
    text: String,
    /// `None` when the link resolves to nothing.
    target: Option<rows::Reference>,
    /// The rest of the line.
    what: String,
}

impl StaleLink {
    pub(crate) fn new(text: &str, unfit: Option<(rows::Reference, Misfit)>) -> StaleLink {
        let (target, what) = match unfit {
            Some((target, misfit)) => (Some(target), misfit.to_string()),
            None => (None, "resolves to nothing".to_owned()),
        };
        StaleLink {
            text: text.to_owned(),
            target,
            what,
        }
    }
}

impl fmt::Display for StaleLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "link {}: ", self.text)?;
        if let Some(target) = &self.target {
            write!(f, "{} ", target.label)?;
        }
        f.write_str(&self.what)
    }
}

pub(crate) fn stale_link(
    lookup: &Lookup,
    text: &str,
    found: Option<&DocumentId>,
    misfit: impl FnOnce(&DocumentId) -> Result<Option<Misfit>, Failure>,
) -> Result<Option<StaleLink>, Failure> {
    let unfit = match found {
        None => None,
        Some(id) => match misfit(id)? {
            None => return Ok(None),
            Some(Misfit::Missing) => None,
            Some(misfit) => Some((lookup.reference(id)?, misfit)),
        },
    };
    Ok(Some(StaleLink::new(text, unfit)))
}

// An entry's links cite what was true on its day, a proposal's the evidence it was made on,
// and a claim holds none.
pub(crate) fn links_are_checked(kind: KindOf) -> bool {
    match kind {
        KindOf::Topic | KindOf::Fact | KindOf::Followup => true,
        KindOf::Entry | KindOf::Proposal | KindOf::Claim => false,
    }
}

pub(crate) fn holds_topic_open(reference: &Reference) -> bool {
    reference.holds_open && reference.target == Some(KindOf::Topic)
}

pub(crate) fn closing_edge<E: Borrow<Edges>>(
    topic: &DocumentId,
    edges: &Edges,
    edges_of: impl Fn(&DocumentId) -> Option<E> + Copy,
) -> Option<&'static str> {
    let closes = |part_of: &[DocumentId], uses: &[DocumentId]| {
        let through = Edges {
            part_of: part_of.to_vec(),
            uses: uses.to_vec(),
        };
        closes_cycle(topic, &through, edges_of)
    };
    if closes(&edges.part_of, &[]) {
        Some("part_of")
    } else if closes(&[], &edges.uses) {
        Some("uses")
    } else {
        None
    }
}

fn same_scope(one: &Content, other: &Content) -> bool {
    match (one, other) {
        (Content::Topic(_), Content::Topic(_)) => true,
        (Content::Fact(one), Content::Fact(other)) => one.topic == other.topic,
        (Content::Entry(one), Content::Entry(other)) => one.date == other.date,
        _ => false,
    }
}

pub(crate) fn referencable(lookup: &Lookup, address: &str) -> Result<DocumentId, Failure> {
    let id = lookup.one(address)?;
    match fits(lookup, &id, Some(KindOf::Topic), true)? {
        None => Ok(id),
        Some(Misfit::Missing) => Err(no_such_document(address)),
        Some(misfit) => Err(Failure::at(address, misfit)),
    }
}

pub(crate) fn fits(
    lookup: &Lookup,
    id: &DocumentId,
    kind: Option<KindOf>,
    unended: bool,
) -> Result<Option<Misfit>, Failure> {
    let document = lookup.headers(id)?;
    if document.reads_nothing() {
        return Ok(Some(Misfit::Unread));
    }
    if matches!(document.state(), State::Absent) {
        return Ok(Some(Misfit::Missing));
    }
    if let Some(kind) = kind
        && kind_of(&document) != Some(kind)
    {
        return Ok(Some(Misfit::NotA(kind)));
    }
    let heads = readable_heads(&document);
    if heads.is_empty() {
        return Ok(Some(Misfit::Unread));
    }
    if unended && all_ended(&heads) {
        return Ok(Some(Misfit::Ended));
    }
    Ok(None)
}

pub(crate) fn other_holders<'i>(
    lookup: &Lookup,
    id: &DocumentId,
    content: &Content,
    candidates: impl IntoIterator<Item = &'i DocumentId>,
) -> Result<Vec<DocumentId>, Failure> {
    let mut holders = Vec::new();
    for candidate in candidates {
        if candidate != id && holds_name_of(lookup, candidate, content)? {
            holders.push(candidate.clone());
        }
    }
    Ok(holders)
}

fn holds_name_of(lookup: &Lookup, holder: &DocumentId, content: &Content) -> Result<bool, Failure> {
    let name = content.naming().map(|(name, _)| name);
    let document = lookup.headers(holder)?;
    Ok(unended_heads(&document).iter().any(|(_, other)| {
        same_scope(content, &other.content) && other.content.naming().map(|(name, _)| name) == name
    }))
}

pub(crate) fn name_is_free(
    lookup: &Lookup,
    id: &DocumentId,
    content: &Content,
) -> Result<(), Failure> {
    let what = match lookup.address(id)? {
        Some(address) => address,
        None => lookup.label_of(content, id)?,
    };
    name_is_free_as(lookup, id, &what, content)
}

pub(crate) fn name_is_free_as(
    lookup: &Lookup,
    id: &DocumentId,
    what: &str,
    content: &Content,
) -> Result<(), Failure> {
    let Some((name, _)) = content.naming() else {
        return Ok(());
    };
    let candidates = lookup.holders(content.kind(), "name", &[name.as_str()], false)?;
    let candidates = candidates.iter().map(|candidate| candidate.id());
    match other_holders(lookup, id, content, candidates)?.first() {
        Some(holder) => Err(Failure::at(
            what,
            format!("name: {name} is taken by {}", lookup.label(holder)?),
        )),
        None => Ok(()),
    }
}

pub(crate) fn claims_of(
    lookup: &Lookup,
    machine: &DocumentId,
) -> Result<Vec<(Rc<Document>, Claim)>, Failure> {
    claims_naming(lookup, Role::Machine, |claim| &claim.machine, machine)
}

pub(crate) fn claims_placing(
    lookup: &Lookup,
    topic: &DocumentId,
) -> Result<Vec<(Rc<Document>, Claim)>, Failure> {
    claims_naming(lookup, Role::Filed, |claim| &claim.topic, topic)
}

// A forked claim is given once for each distinct topic and directory its unended heads hold.
fn claims_naming(
    lookup: &Lookup,
    role: Role,
    side: fn(&Claim) -> &DocumentId,
    id: &DocumentId,
) -> Result<Vec<(Rc<Document>, Claim)>, Failure> {
    let Some(key) = KindOf::Claim.key_where(|reference: &Reference| reference.role == role) else {
        return Ok(Vec::new());
    };
    let mut claims = Vec::new();
    for document in lookup.holders(KindOf::Claim, key, &[id], false)? {
        let mut held: Vec<Claim> = Vec::new();
        for (_, record) in unended_heads(&document) {
            if let Content::Claim(claim) = record.content
                && side(&claim) == id
                && !held.contains(&claim)
            {
                held.push(claim);
            }
        }
        claims.extend(held.into_iter().map(|claim| (Rc::clone(&document), claim)));
    }
    Ok(claims)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{ENDED, World, entry, head, topic, topic_fields};
    use worklog_domain::ports::Store;
    use worklog_domain::testing::after;

    #[test]
    fn a_referencable_document_is_a_topic_with_a_head_that_is_not_ended() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let lantern = topic(&world, "lantern", "");
        topic(&world, "atlas", ENDED);
        entry(&world, "2026-10-09", "lamp-driver", &[]);
        let lookup = world.lookup();
        let topic_of = |address| referencable(&lookup, address);
        assert_eq!(topic_of("lantern"), Ok(lantern.clone()));
        let Err(Failure::Refused(text)) = topic_of("2026-10-09-lamp-driver") else {
            panic!("an entry is no topic");
        };
        assert!(text.contains("is not a topic"), "{text}");
        let Err(Failure::Refused(text)) = topic_of("atlas") else {
            panic!("an ended topic must be refused");
        };
        assert!(text.contains("atlas: is ended"), "{text}");
        let Err(Failure::Refused(text)) = topic_of("phone") else {
            panic!("a name held by nothing must be refused");
        };
        assert!(text.contains("phone: names no document"), "{text}");
    }

    #[test]
    fn a_document_is_referencable_by_the_heads_that_read() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let lantern = topic(&world, "lantern", "");
        let root = head(&world, &lantern);
        let live = after(&[&root], &topic_fields("lantern", ""), "live\n");
        world.store.put(&live).unwrap();
        world
            .store
            .put(&after(&[&root], "name = \"lantern\"\n", "unread\n"))
            .unwrap();
        assert_eq!(
            referencable(&world.lookup(), "lantern"),
            Ok(lantern.clone())
        );

        let ended = after(&[&live], &topic_fields("lantern", ENDED), "live\n");
        world.store.put(&ended).unwrap();
        let Err(Failure::Refused(text)) = referencable(&world.lookup(), "lantern") else {
            panic!("a document whose readable heads are all ended must be refused");
        };
        assert_eq!(text, "lantern: is ended");

        let broken = world.put("topic", "name = \"atlas\"\n", "\n");
        let Err(Failure::Refused(text)) = referencable(&world.lookup(), broken.as_str()) else {
            panic!("a document no head of which reads must be refused");
        };
        assert_eq!(text, format!("{broken}: does not read"));
    }

    #[test]
    fn a_forked_document_is_referencable_while_a_head_is_not_ended() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let lantern = topic(&world, "lantern", "");
        let root = head(&world, &lantern);
        let left = after(&[&root], &topic_fields("lantern", ""), "left\n");
        let right = after(&[&root], &topic_fields("lantern", ENDED), "right\n");
        world.store.put(&left).unwrap();
        world.store.put(&right).unwrap();
        assert_eq!(
            referencable(&world.lookup(), "lantern"),
            Ok(lantern.clone())
        );

        let last = after(&[&left], &topic_fields("lantern", ENDED), "left\n");
        world.store.put(&last).unwrap();
        let Err(Failure::Refused(text)) = referencable(&world.lookup(), "lantern") else {
            panic!("a fork whose heads are all ended must be refused");
        };
        assert!(text.contains("lantern: is ended"), "{text}");
    }
}

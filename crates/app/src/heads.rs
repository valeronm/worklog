use alloc::borrow::ToOwned;
use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use toml::Value;

use worklog_domain::document::{Document, State};
use worklog_domain::id::DocumentId;
use worklog_domain::version::{Fields, Header};
use worklog_schema::address::displayed;
use worklog_schema::graph::Edges;
use worklog_schema::{Content, Directory, KindOf, Name, Record, SchemaError};

pub(crate) fn read_or_skip(head: &Header) -> Option<Record> {
    Record::read(&head.envelope.kind, &head.fields).ok()
}

pub(crate) fn is_forked(document: &Document) -> bool {
    matches!(document.state(), State::Forked(_))
}

pub(crate) fn unread_heads(document: &Document) -> Vec<(&Header, SchemaError)> {
    document
        .heads()
        .into_iter()
        .filter_map(|head| {
            Record::read(&head.envelope.kind, &head.fields)
                .err()
                .map(|error| (head, error))
        })
        .collect()
}

pub(crate) type Read<'d> = (&'d Header, Record);

pub(crate) fn readable_heads(document: &Document) -> Vec<Read<'_>> {
    document
        .heads()
        .into_iter()
        .filter_map(|head| read_or_skip(head).map(|record| (head, record)))
        .collect()
}

pub(crate) fn edges_of(heads: &[Read]) -> Edges {
    let mut edges = Edges::default();
    for (_, record) in heads {
        if let Content::Topic(topic) = &record.content
            && record.ending.is_none()
        {
            for (into, ids) in [
                (&mut edges.part_of, &topic.part_of),
                (&mut edges.uses, &topic.uses),
            ] {
                for id in ids {
                    if !into.contains(id) {
                        into.push(id.clone());
                    }
                }
            }
        }
    }
    edges
}

pub(crate) fn topic_edges(document: &Document) -> Edges {
    edges_of(&readable_heads(document))
}

pub(crate) fn kind_of(document: &Document) -> Option<KindOf> {
    document.kind().and_then(|kind| KindOf::of(kind).ok())
}

pub(crate) fn unended_heads(document: &Document) -> Vec<Read<'_>> {
    let mut heads = readable_heads(document);
    heads.retain(|(_, record)| record.ending.is_none());
    heads
}

pub(crate) fn heads_not_ended(document: &Document) -> Vec<&Header> {
    let mut heads = document.heads();
    heads.retain(|head| !version_is_ended(head));
    heads
}

pub(crate) fn all_ended(heads: &[Read]) -> bool {
    heads.iter().all(|(_, record)| record.ending.is_some())
}

// A version that does not read as a record counts as not ended.
pub(crate) fn version_is_ended(version: &Header) -> bool {
    read_or_skip(version).is_some_and(|record| record.ending.is_some())
}

pub(crate) fn ended_for(record: &Record) -> Option<String> {
    let ending = record.ending.as_ref()?;
    Some(ending.reason.word().to_owned())
}

pub(crate) fn ended_of(version: &Header) -> Option<String> {
    ended_for(&read_or_skip(version)?)
}

fn row_head_at(heads: &[Read]) -> Option<usize> {
    let ended = all_ended(heads);
    (0..heads.len())
        .filter(|at| ended || heads[*at].1.ending.is_none())
        .max_by_key(|at| {
            let (head, _) = &heads[*at];
            (head.envelope.written.instant(), &head.id)
        })
}

pub(crate) fn row_head_of<'h, 'd>(heads: &'h [Read<'d>]) -> Option<&'h Read<'d>> {
    row_head_at(heads).map(|at| &heads[at])
}

pub(crate) fn row_head(document: &Document) -> Option<Read<'_>> {
    let mut heads = readable_heads(document);
    let at = row_head_at(&heads)?;
    Some(heads.swap_remove(at))
}

pub(crate) fn label_or_short(label: Option<String>, id: &DocumentId) -> String {
    label.unwrap_or_else(|| id.short().to_owned())
}

pub(crate) fn place(topic: &str, directory: Option<&Directory>) -> String {
    match directory {
        Some(directory) => format!("{topic} at {directory}"),
        None => format!("{topic} anywhere"),
    }
}

pub(crate) fn filed_on(content: &Content) -> &[DocumentId] {
    match content {
        Content::Topic(_) => &[],
        Content::Fact(fact) => core::slice::from_ref(&fact.topic),
        Content::Entry(entry) => &entry.topics,
        Content::Followup(followup) => &followup.topics,
        Content::Proposal(proposal) => &proposal.topics,
        Content::Claim(claim) => core::slice::from_ref(&claim.topic),
    }
}

pub(crate) fn labeling_topic(content: &Content) -> Option<&DocumentId> {
    match content {
        Content::Fact(fact) => Some(&fact.topic),
        Content::Claim(claim) => Some(&claim.topic),
        Content::Topic(_) | Content::Entry(_) | Content::Followup(_) | Content::Proposal(_) => None,
    }
}

// A label is not an address: a claim has one and is still named by its id.
pub(crate) fn label_of(content: &Content, topic_name: Option<&Name>, id: &DocumentId) -> String {
    match content {
        Content::Claim(claim) => {
            let topic = label_or_short(topic_name.map(ToString::to_string), &claim.topic);
            place(&topic, claim.directory.as_ref())
        }
        _ => label_or_short(displayed(content, topic_name), id),
    }
}

// A fork's unended heads hold what it holds; an ended document holds what its row head does.
pub(crate) fn holding_heads(document: &Document, kind: KindOf, ended: bool) -> Vec<&Header> {
    let heads = readable_heads(document);
    let holding: Vec<&Read> = if !all_ended(&heads) {
        (heads.iter())
            .filter(|(_, record)| record.ending.is_none())
            .collect()
    } else if ended {
        row_head_of(&heads).into_iter().collect()
    } else {
        Vec::new()
    };
    (holding.into_iter())
        .filter(|(_, record)| record.content.kind() == kind)
        .map(|(head, _)| *head)
        .collect()
}

pub(crate) fn held_under<'d>(
    document: &'d Document,
    kind: KindOf,
    key: &str,
    ended: bool,
) -> Vec<&'d str> {
    (holding_heads(document, kind, ended).into_iter())
        .flat_map(|head| texts(&head.fields, key))
        .collect()
}

pub(crate) fn is_holder(
    document: &Document,
    kind: KindOf,
    key: &str,
    values: &BTreeSet<&str>,
    ended: bool,
) -> bool {
    held_under(document, kind, key, ended)
        .iter()
        .any(|text| values.contains(text))
}

pub(crate) fn texts<'f>(fields: &'f Fields, key: &str) -> Vec<&'f str> {
    match fields.get(key) {
        Some(Value::String(text)) => vec![text],
        Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

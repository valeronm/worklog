mod diff;
mod document;
mod history;
mod links;

pub use diff::{Diff, diff};
pub use document::{Compared, Linkers, Shown, ShownDocument, show, show_each};
pub use history::{History, HistoryRow, history};
pub(crate) use links::linkers;
pub use links::{Linker, linked_from};

use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use serde::Serialize;
use toml::Value;

use crate::Failure;
use crate::drafts::shown_as;
use crate::heads::ended_of;
use crate::lookup::{Lookup, held_by_several, names_no_document};
use crate::rows::Reference;
use worklog_domain::document::{Document, Unreadable};
use worklog_domain::draft::Draft;
use worklog_domain::id::{DocumentId, VersionId, is_id_prefix};
use worklog_domain::ports::NotRead;
use worklog_domain::version::{Header, ReadError, Stamp, Version};
use worklog_schema::KindOf;
use worklog_schema::address::Found;
use worklog_schema::translate::referred;

/// A file of the document that does not read as a version, or with no `version` the
/// document's directory, which did not list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Unread {
    pub version: Option<VersionId>,
    pub why: Why,
}

/// `text` is the reason as a person reads it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Why {
    Corrupt { text: String },
    Newer { format: u32, text: String },
    Malformed { text: String },
    Io { text: String },
    Missing { text: String },
}

impl Why {
    #[must_use]
    pub fn text(&self) -> &str {
        match self {
            Why::Corrupt { text }
            | Why::Newer { text, .. }
            | Why::Malformed { text }
            | Why::Io { text }
            | Why::Missing { text } => text,
        }
    }
}

impl From<&ReadError> for Why {
    fn from(error: &ReadError) -> Why {
        let text = error.to_string();
        match error {
            ReadError::Corrupt => Why::Corrupt { text },
            ReadError::Newer { format } => Why::Newer {
                format: *format,
                text,
            },
            ReadError::Malformed(_) => Why::Malformed { text },
            ReadError::Io(_) => Why::Io { text },
        }
    }
}

impl From<&NotRead> for Why {
    fn from(not_read: &NotRead) -> Why {
        match not_read {
            NotRead::Missing => Why::Missing {
                text: not_read.to_string(),
            },
            NotRead::Unreadable(error) => Why::from(error),
        }
    }
}

impl Unread {
    pub(crate) fn of(version: &VersionId, why: &NotRead) -> Unread {
        Unread {
            version: Some(version.clone()),
            why: Why::from(why),
        }
    }

    #[must_use]
    pub fn note(&self) -> String {
        let why = self.why.text();
        match &self.version {
            Some(version) => format!("version {} does not read: {why}", version.short()),
            None => format!("its directory does not list: {why}"),
        }
    }

    /// What `check` reports of it under its document.
    #[must_use]
    pub(crate) fn finding(&self) -> String {
        match &self.version {
            Some(version) => format!("{}: {}", version.short(), self.why.text()),
            None => self.note(),
        }
    }
}

impl From<&Unreadable> for Unread {
    fn from(file: &Unreadable) -> Unread {
        Unread {
            version: file.version.clone(),
            why: Why::from(&file.why),
        }
    }
}

pub(super) fn unread(document: &Document) -> Vec<Unread> {
    document.unreadable().iter().map(Unread::from).collect()
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ShownVersion {
    pub version: VersionId,
    pub written: Stamp,
    pub machine: Reference,
    pub change: String,
    pub parents: Vec<VersionId>,
    pub head: bool,
    /// The reason; `None` too for a version that does not read as a record.
    pub ended: Option<String>,
    /// Every field the version holds, tool-owned ones included, references as labels.
    pub text: String,
    /// The fields `text` shows, in its order.
    pub fields: Vec<ShownField>,
    /// What follows the fields in `text`.
    pub body: String,
    /// The `[[text]]` links of its summary and body, by text.
    pub links: Vec<Linked>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ShownField {
    pub name: String,
    /// One for a field that holds one value, and one for each item of a list.
    pub values: Vec<FieldItem>,
}

/// An id held where a kind this worklog knows holds another document's id is a reference.
/// Anything else is the text it holds, a value that is no text as TOML writes it, and so is
/// every field of an unknown kind.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FieldItem {
    Text { text: String },
    Reference { reference: Reference },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Linked {
    /// The target between the brackets with the spaces around it trimmed and its case kept.
    pub text: String,
    /// What the link resolved to when the version was saved, or what its text names now when
    /// that was nothing; `None` when it names nothing or several documents.
    pub target: Option<Reference>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Side {
    /// The version compared against; `None` when there is nothing before `after`.
    pub against: Option<VersionId>,
    /// False only when `against` is a version that is not held; true when there is nothing to
    /// compare against.
    pub held: bool,
    pub before: String,
}

pub(super) enum Resolved {
    Document(DocumentId),
    Version {
        document: DocumentId,
        version: VersionId,
    },
}

pub(super) fn resolved(lookup: &Lookup, address: &str) -> Result<Option<Resolved>, Failure> {
    match lookup.find(address)? {
        Found::One(id) => Ok(Some(Resolved::Document(id))),
        Found::Collision(ids) => Err(held_by_several(address, &ids)),
        Found::None if is_id_prefix(address) => {
            let mut held = lookup.versions_under(address)?;
            match held.len() {
                0 => Ok(None),
                1 => {
                    let (document, version) = held.remove(0);
                    if let Some(broken) = lookup
                        .headers(&document)?
                        .unreadable()
                        .iter()
                        .find(|broken| broken.version.as_ref() == Some(&version))
                    {
                        return Err(Failure::at(address, Unread::from(broken).note()));
                    }
                    Ok(Some(Resolved::Version { document, version }))
                }
                _ => {
                    let shorts: Vec<&str> =
                        held.iter().map(|(_, version)| version.short()).collect();
                    Err(Failure::at(
                        address,
                        format!("is held by several versions: {}", shorts.join(", ")),
                    ))
                }
            }
        }
        Found::None => Ok(None),
    }
}

pub(super) fn resolve(lookup: &Lookup, address: &str) -> Result<Resolved, Failure> {
    resolved(lookup, address)?.ok_or_else(|| names_no_document(address))
}

pub(crate) fn render(draft: &Draft, what: &str) -> Result<String, Failure> {
    draft.text().map_err(|error| Failure::at(what, error))
}

pub(super) fn shown_text(lookup: &Lookup, version: &Version) -> Result<String, Failure> {
    let mut draft = Draft::of(version);
    if let Ok(kind) = KindOf::of(&version.envelope.kind) {
        draft.fields = shown_as(&version.fields, kind, |id| lookup.label(id).map(Some))?;
    }
    render(&draft, version.envelope.document.short())
}

fn written(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn item(lookup: &Lookup, value: &Value, refers: bool) -> Result<FieldItem, Failure> {
    let referred = if refers {
        value.as_str().and_then(referred)
    } else {
        None
    };
    Ok(match referred {
        Some(id) => FieldItem::Reference {
            reference: lookup.reference(&id)?,
        },
        None => FieldItem::Text {
            text: written(value),
        },
    })
}

fn shown_fields(lookup: &Lookup, version: &Version) -> Result<Vec<ShownField>, Failure> {
    let references: Vec<&str> = match KindOf::of(&version.envelope.kind) {
        Ok(kind) => kind.reference_keys().collect(),
        Err(_) => Vec::new(),
    };
    (version.fields.iter())
        .map(|(name, value)| {
            let refers = references.contains(&name.as_str());
            let items = match value {
                Value::Array(items) => items.as_slice(),
                one => core::slice::from_ref(one),
            };
            Ok(ShownField {
                name: name.clone(),
                values: (items.iter())
                    .map(|value| item(lookup, value, refers))
                    .collect::<Result<_, _>>()?,
            })
        })
        .collect()
}

fn links(lookup: &Lookup, version: &Version) -> Result<Vec<Linked>, Failure> {
    (version.links.0.iter())
        .map(|(text, stored)| {
            let target = lookup.linked_now(text, stored.as_ref())?;
            Ok(Linked {
                text: text.clone(),
                target: (target.as_ref())
                    .map(|id| lookup.reference(id))
                    .transpose()?,
            })
        })
        .collect()
}

pub(super) fn shown_version(
    lookup: &Lookup,
    version: &Version,
    head: bool,
) -> Result<ShownVersion, Failure> {
    Ok(ShownVersion {
        version: version.id.clone(),
        written: version.envelope.written.clone(),
        machine: lookup.topic_reference(&version.envelope.machine)?,
        change: version.envelope.change.clone(),
        parents: version.envelope.parents.clone(),
        head,
        ended: ended_of(version),
        text: shown_text(lookup, version)?,
        fields: shown_fields(lookup, version)?,
        body: version.body.clone(),
        links: links(lookup, version)?,
    })
}

pub(super) fn is_head(document: &Document, version: &Header) -> bool {
    document.heads().iter().any(|head| head.id == version.id)
}

// A version the reading of the tree did not record names nothing, whatever file is there.
pub(super) fn held(
    lookup: &Lookup,
    document: &Document,
    version: &VersionId,
    address: &str,
) -> Result<Rc<Version>, Failure> {
    if document.get(version).is_none() {
        return Err(names_no_document(address));
    }
    lookup.version(document.id(), version, address)
}

pub(super) fn sides(
    lookup: &Lookup,
    document: &Document,
    parents: &[VersionId],
    address: &str,
    before: impl Fn(&Version) -> Result<String, Failure>,
) -> Result<Vec<Side>, Failure> {
    if parents.is_empty() {
        return Ok(vec![Side {
            against: None,
            held: true,
            before: String::new(),
        }]);
    }
    parents
        .iter()
        .map(|parent| match document.get(parent) {
            Some(_) => Ok(Side {
                against: Some(parent.clone()),
                held: true,
                before: before(&*lookup.version(document.id(), parent, address)?)?,
            }),
            None => Ok(Side {
                against: Some(parent.clone()),
                held: false,
                before: String::new(),
            }),
        })
        .collect()
}

pub(super) fn against_parents(
    lookup: &Lookup,
    document: &Document,
    version: &Version,
    address: &str,
) -> Result<Vec<Side>, Failure> {
    sides(
        lookup,
        document,
        &version.envelope.parents,
        address,
        |parent| shown_text(lookup, parent),
    )
}

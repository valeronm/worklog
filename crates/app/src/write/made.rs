use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use serde::{Serialize, Serializer};
use toml::Value;

use crate::draft::{named, open_draft};
use crate::lookup::Lookup;
use crate::save::stepped;
use crate::{Deps, DraftRef, Failure, Partly, Written, kind_named, text};
use worklog_domain::draft::Draft;
use worklog_domain::id::DocumentId;
use worklog_domain::version::Fields;
use worklog_schema::KindOf;
use worklog_schema::step::summary_past_limit;

#[derive(Debug)]
pub enum Made {
    Written(Written),
    Draft(DraftRef),
}

impl Serialize for Made {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Made::Written(written) => written.serialize(serializer),
            Made::Draft(draft) => draft.serialize(serializer),
        }
    }
}

/// A first version of `kind` on its topics: stored at once when a summary is given, otherwise
/// shown as a draft, as it is when the summary is past the limit. A draft writes each
/// reference by its name, a stored version by its id.
pub(crate) struct Opening<'a> {
    pub(crate) lookup: Lookup<'a>,
    pub(crate) topics: Vec<DocumentId>,
    kind: KindOf,
    summary: Option<&'a str>,
    body: Option<&'a str>,
    past_limit: Option<String>,
    shown: bool,
}

impl<'a> Opening<'a> {
    pub(crate) fn new(
        deps: &Deps<'a>,
        kind: KindOf,
        topics: &[&str],
        summary: Option<&'a str>,
        body: Option<&'a str>,
    ) -> Result<Opening<'a>, Failure> {
        if topics.is_empty() {
            return Err(Failure::Usage(format!("a {} names a topic", kind.word())));
        }
        if body.is_some() && summary.is_none() {
            return Err(Failure::Usage(
                "a body is given with a summary; without one it is written in the draft".to_owned(),
            ));
        }
        let lookup = Lookup::new(deps.read().store);
        let topics = (topics.iter())
            .map(|topic| lookup.one(topic))
            .collect::<Result<Vec<_>, _>>()?;
        let past_limit = summary.and_then(summary_past_limit);
        Ok(Opening {
            lookup,
            topics,
            kind,
            summary,
            body,
            shown: summary.is_none() || past_limit.is_some(),
            past_limit: past_limit.map(|limit| limit.to_string()),
        })
    }

    pub(crate) fn shown(&self) -> bool {
        self.shown
    }

    pub(crate) fn reference(&self, id: &DocumentId) -> Result<String, Failure> {
        if self.shown {
            named(&self.lookup, id)
        } else {
            Ok(id.to_string())
        }
    }

    /// The fields with the topics alone, for the kind's own to follow.
    pub(crate) fn fields(&self) -> Result<Fields, Failure> {
        let held = (self.topics.iter())
            .map(|topic| self.reference(topic))
            .collect::<Result<Vec<_>, _>>()?;
        let mut fields = Fields::new();
        fields.insert(
            "topics".to_owned(),
            Value::Array(held.into_iter().map(text).collect()),
        );
        Ok(fields)
    }

    /// Past the limit, the draft is kept and the failure says nothing was stored.
    pub(crate) fn make(self, deps: &Deps, mut fields: Fields) -> Result<Made, Partly<Made>> {
        fields.insert("summary".to_owned(), text(self.summary.unwrap_or_default()));
        let kind = kind_named(self.kind);
        let id = deps.ids.mint().map_err(Failure::from)?;
        let body = match self.body.map(str::trim) {
            Some(body) if !body.is_empty() => format!("\n{body}\n"),
            _ => "\n".to_owned(),
        };
        if self.shown {
            let label = format!("new {kind}");
            let draft = open_draft(deps, Draft::first(id, kind, fields, body))?;
            let Some(past_limit) = self.past_limit else {
                return Ok(Made::Draft(draft));
            };
            let kept = format!("{past_limit}; nothing is stored, and a draft holds what was given");
            return Err(Partly {
                done: Some(Box::new(Made::Draft(draft))),
                failure: Failure::at(label, kept),
            });
        }
        let admitted = stepped(deps, &self.lookup, &id, &kind, &fields, &body, "new")?;
        Ok(Made::Written(admitted.store(deps)?))
    }
}

use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;

use serde::{Serialize, Serializer};

use crate::draft::open_draft;
use crate::lookup::Lookup;
use crate::save::stepped;
use crate::{Deps, DraftRef, Failure, Partly, Written, kind_named};
use worklog_domain::draft::Draft;
use worklog_domain::version::Fields;
use worklog_schema::KindOf;

pub(crate) const BODY_ALONE: &str =
    "a body is given with a summary; without one it is written in the draft";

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

/// Stores a first version of `kind` at once, or opens it as a draft when `shown`. With
/// `past_limit`, the draft is kept and the failure says nothing was stored.
pub(crate) fn make(
    deps: &Deps,
    lookup: &Lookup,
    kind: KindOf,
    fields: Fields,
    body: Option<&str>,
    past_limit: Option<String>,
    shown: bool,
) -> Result<Made, Partly<Made>> {
    let kind = kind_named(kind);
    let id = deps.ids.mint().map_err(Failure::from)?;
    let body = match body.map(str::trim) {
        Some(body) if !body.is_empty() => format!("\n{body}\n"),
        _ => "\n".to_owned(),
    };
    if shown {
        let label = format!("new {kind}");
        let draft = open_draft(deps, Draft::first(id, kind, fields, body))?;
        let Some(past_limit) = past_limit else {
            return Ok(Made::Draft(draft));
        };
        let kept = format!("{past_limit}; nothing is stored, and a draft holds what was given");
        return Err(Partly {
            done: Some(Box::new(Made::Draft(draft))),
            failure: Failure::at(label, kept),
        });
    }
    let admitted = stepped(deps, lookup, &id, &kind, &fields, &body, "new")?;
    Ok(Made::Written(admitted.store(deps)?))
}

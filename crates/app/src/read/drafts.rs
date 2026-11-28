use alloc::borrow::ToOwned;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use serde::Serialize;
use toml::Value;

use crate::heads::label_or_short;
use crate::lookup::{Lookup, draft_open, held_by_several};
use crate::{Failed, Failure, ReadDeps};
use worklog_domain::draft::{Draft, Listed};
use worklog_domain::id::{DocumentId, is_id_prefix};
use worklog_domain::ports::BrokenDraft;
use worklog_domain::session::Session;
use worklog_domain::version::{Fields, Kind, Stamp, Version};
use worklog_schema::address::Found;
use worklog_schema::{KindOf, step, translate};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DraftRow {
    Open(OpenDraft),
    Broken(BrokenRow),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BrokenRow {
    pub document: DocumentId,
    #[serde(rename = "path")]
    pub location: String,
    pub error: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OpenDraft {
    pub document: DocumentId,
    pub kind: String,
    pub label: String,
    #[serde(rename = "path")]
    pub location: String,
    pub opener: Opener,
    pub touched: Stamp,
    /// Whole seconds from `touched` to now; 0 for a draft touched after now.
    pub age_seconds: u64,
}

/// Whose a draft is, by the agent session it was opened in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Opener {
    ThisSession,
    OtherSession { agent: String, session: String },
    NoSession,
}

pub fn drafts(deps: &ReadDeps) -> Result<Vec<DraftRow>, Failure> {
    let held = deps.drafts.list()?;
    let now = deps.clock.now().instant();
    let this = deps.host.session();
    let row = |held: Result<Listed, BrokenDraft>| {
        let Listed { draft, touched } = match held {
            Ok(listed) => listed,
            Err(BrokenDraft { document, error }) => {
                return DraftRow::Broken(BrokenRow {
                    location: deps.drafts.location(&document),
                    document,
                    error: error.to_string(),
                });
            }
        };
        let (label, location) = (draft_label(&draft), deps.drafts.location(&draft.document));
        let opener = match draft.opened_in {
            None => Opener::NoSession,
            Some(session) if this.as_ref() == Some(&session) => Opener::ThisSession,
            Some(Session { agent, id }) => Opener::OtherSession { agent, session: id },
        };
        let age_seconds = u64::try_from((now - touched.instant()) / 1_000_000_000).unwrap_or(0);
        DraftRow::Open(OpenDraft {
            document: draft.document,
            kind: draft.kind.to_string(),
            label,
            location,
            opener,
            touched,
            age_seconds,
        })
    };
    Ok(held.into_iter().map(row).collect())
}

pub(crate) fn is_drafted(deps: &ReadDeps, id: &DocumentId) -> Result<bool, Failure> {
    Ok(deps.drafts.documents()?.contains(id))
}

pub(crate) fn refuse_open(deps: &ReadDeps, id: &DocumentId, label: &str) -> Result<(), Failure> {
    if is_drafted(deps, id)? {
        return Err(draft_open(label));
    }
    Ok(())
}

pub(crate) fn opened(lookup: &Lookup, version: &Version, kind: KindOf) -> Result<Draft, Failure> {
    let mut draft = Draft::of(version);
    draft.fields = names(lookup, &step::shown(&version.fields), kind)?;
    Ok(draft)
}

pub(crate) fn names(lookup: &Lookup, fields: &Fields, kind: KindOf) -> Result<Fields, Failure> {
    shown_as(fields, kind, |id| lookup.address(id))
}

pub(crate) fn shown_as(
    fields: &Fields,
    kind: KindOf,
    name_of: impl Fn(&DocumentId) -> Result<Option<String>, Failure>,
) -> Result<Fields, Failure> {
    let failed = Failed::default();
    let shown = translate::to_names(fields, kind, |id| {
        name_of(id).unwrap_or_else(|failure| {
            failed.keep(failure);
            None
        })
    });
    failed.done()?;
    Ok(shown)
}

/// Refuses an address that finds no draft or several, and one whose draft does not read.
pub(crate) fn draft_for(deps: &ReadDeps, lookup: &Lookup, address: &str) -> Result<Draft, Failure> {
    found_draft(deps, lookup, address)?.ok_or_else(|| no_draft(address))
}

/// `None` where no draft answers to `address`; several that do are refused.
pub(crate) fn found_draft(
    deps: &ReadDeps,
    lookup: &Lookup,
    address: &str,
) -> Result<Option<Draft>, Failure> {
    let Some(document) = drafted_document(deps, lookup, address)? else {
        return Ok(None);
    };
    Ok(deps.drafts.read(&document)?)
}

pub(crate) fn no_draft(address: &str) -> Failure {
    Failure::at(address, "no draft")
}

// The draft of a stored document the address finds is tried before a draft whose document's
// id starts with the address or whose fields spell it. A draft that does not read has no fields
// to spell an address.
pub(crate) fn drafted_document(
    deps: &ReadDeps,
    lookup: &Lookup,
    address: &str,
) -> Result<Option<DocumentId>, Failure> {
    match lookup.find(address) {
        Ok(Found::One(id)) => {
            if deps.drafts.documents()?.contains(&id) {
                return Ok(Some(id));
            }
        }
        Ok(Found::Collision(ids)) => return Err(held_by_several(address, &ids)),
        Ok(Found::None) | Err(Failure::Usage(_)) => {}
        Err(other) => return Err(other),
    }
    let by_id =
        |document: &DocumentId| is_id_prefix(address) && document.as_str().starts_with(address);
    let mut matching: Vec<DocumentId> = (deps.drafts.list()?.into_iter())
        .filter_map(|held| match held {
            Ok(Listed { draft, .. }) => (by_id(&draft.document)
                || spelled(&draft.kind, &draft.fields).as_deref() == Some(address))
            .then_some(draft.document),
            Err(broken) => by_id(&broken.document).then_some(broken.document),
        })
        .collect();
    match matching.len() {
        0 => Ok(None),
        1 => Ok(Some(matching.remove(0))),
        _ => Err(Failure::at(address, "several drafts")),
    }
}

pub(crate) fn draft_label(draft: &Draft) -> String {
    label_or_short(spelled(&draft.kind, &draft.fields), &draft.document)
}

pub(crate) fn spelled(kind: &Kind, fields: &Fields) -> Option<String> {
    let field = |key: &str| fields.get(key);
    let name = field("name")?.as_str()?;
    match kind.as_str() {
        "topic" => Some(name.to_owned()),
        "fact" => Some(format!("{}/{name}", field("topic")?.as_str()?)),
        "entry" => match field("date")? {
            Value::Datetime(date) => Some(format!("{date}-{name}")),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draft::{New, checkout, discard, new};
    use crate::testing::{fact, open_row, refused, topic, world};
    use alloc::vec;
    use worklog_domain::ports::{Drafts, DraftsRead};
    use worklog_domain::version::Kind;

    #[test]
    fn an_address_means_a_draft_by_document_by_id_or_by_what_it_spells() {
        let (world, lantern) = world();
        let deps = world.deps();
        let lookup = world.lookup();
        let relay = fact(&world, &lantern, "relay-pin", "");
        checkout(&deps, "lantern/relay-pin").unwrap();
        let fresh = new(&deps, &New::Topic { name: "phone" }).unwrap();

        let by_address = draft_for(&deps.read(), &lookup, "lantern/relay-pin").unwrap();
        assert_eq!(by_address.document, relay);
        let remote = Draft::first(
            DocumentId::from_bytes([0xab; 16]),
            Kind::parse("followup").unwrap(),
            Fields::new(),
            String::new(),
        );
        world.drafts.write(&remote).unwrap();
        let by_id = draft_for(&deps.read(), &lookup, remote.document.short()).unwrap();
        assert_eq!(by_id.document, remote.document);
        let by_spelling = draft_for(&deps.read(), &lookup, "phone").unwrap();
        assert_eq!(by_spelling.document, fresh.document);

        let text = refused(draft_for(&deps.read(), &lookup, "unknown"));
        assert!(text.contains("no draft"), "{text}");
        let other = Draft::first(
            DocumentId::from_bytes([0x77; 16]),
            by_spelling.kind.clone(),
            by_spelling.fields.clone(),
            String::new(),
        );
        world.drafts.write(&other).unwrap();
        let text = refused(draft_for(&deps.read(), &lookup, "phone"));
        assert!(text.contains("several drafts"), "{text}");
    }

    #[test]
    fn a_name_held_by_several_documents_is_a_collision_not_a_scan() {
        let (world, _) = world();
        topic(&world, "lantern", "");
        let deps = world.deps();
        let lookup = world.lookup();
        let text = refused(draft_for(&deps.read(), &lookup, "lantern"));
        assert!(text.contains("several documents"), "{text}");
    }

    #[test]
    fn a_stored_document_without_a_draft_is_no_draft() {
        let (world, _) = world();
        let deps = world.deps();
        let lookup = world.lookup();
        let text = refused(draft_for(&deps.read(), &lookup, "lantern"));
        assert!(text.contains("no draft"), "{text}");
    }

    #[test]
    fn a_draft_that_does_not_read_is_listed_counted_and_discarded_by_id_and_by_its_document() {
        let (world, lantern) = world();
        let deps = world.deps();
        checkout(&deps, "lantern").unwrap();
        world.drafts.break_draft(&lantern);
        let phone = new(&deps, &New::Topic { name: "phone" }).unwrap();
        world.drafts.break_draft(&phone.document);
        new(&deps, &New::Topic { name: "atlas" }).unwrap();

        let rows = drafts(&deps.read()).unwrap();
        let broken: Vec<&DocumentId> = (rows.iter())
            .filter_map(|row| match row {
                DraftRow::Broken(broken) => Some(&broken.document),
                DraftRow::Open(_) => None,
            })
            .collect();
        let mut expected = vec![&lantern, &phone.document];
        expected.sort();
        assert_eq!(broken, expected);
        let opened = crate::context::context(&deps.read(), "/work").unwrap();
        assert_eq!(opened.draft_count, 3);
        let text = refused(checkout(&deps, "lantern"));
        assert!(text.contains("a draft of lantern is open"), "{text}");
        let Err(failure) = crate::save::save(&deps, "lantern") else {
            panic!("a draft that does not read must not save");
        };
        assert!(
            failure.to_string().contains("no opening fence"),
            "{failure}"
        );

        discard(&deps, "lantern").unwrap();
        discard(&deps, phone.document.short()).unwrap();
        assert_eq!(world.drafts.documents().unwrap().len(), 1);
    }

    #[test]
    fn drafts_are_listed_by_document_id_with_their_labels() {
        let (world, lantern) = world();
        let deps = world.deps();
        fact(&world, &lantern, "relay-pin", "");
        let phone = new(&deps, &New::Topic { name: "phone" }).unwrap();
        let relay = checkout(&deps, "lantern/relay-pin").unwrap();
        let nameless = Draft::first(
            DocumentId::from_bytes([0xab; 16]),
            Kind::parse("followup").unwrap(),
            Fields::new(),
            String::new(),
        );
        world.drafts.write(&nameless).unwrap();
        let rows = drafts(&deps.read()).unwrap();
        let mut expected = vec![
            (phone.document.clone(), "topic", "phone".to_owned()),
            (
                relay.document.clone(),
                "fact",
                "lantern/relay-pin".to_owned(),
            ),
            (
                nameless.document.clone(),
                "followup",
                nameless.document.short().to_owned(),
            ),
        ];
        expected.sort();
        let got: Vec<_> = rows
            .iter()
            .map(open_row)
            .map(|row| (row.document.clone(), row.kind.as_str(), row.label.clone()))
            .collect();
        assert_eq!(got, expected);
        for row in rows.iter().map(open_row) {
            assert_eq!(row.location, world.drafts.location(&row.document));
        }
    }

    #[test]
    fn a_listed_draft_s_age_runs_from_its_last_touch_to_now() {
        let (world, _) = world();
        let opened = checkout(&world.deps(), "lantern").unwrap();
        let age = || open_row(&drafts(&world.deps().read()).unwrap()[0]).age_seconds;
        assert_eq!(age(), 12 * 60 + 41);
        world
            .drafts
            .touch(&opened.document, "2026-10-09T18:30:00+01:00");
        assert_eq!(age(), 0);
    }
}

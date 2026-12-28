use alloc::borrow::ToOwned;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use serde::Serialize;

use super::{Resolved, Unread, is_head, resolve, unread};
use crate::heads::ended_of;
use crate::lookup::Lookup;
use crate::rows::Reference;
use crate::{Failure, ReadDeps};
use worklog_domain::id::{DocumentId, VersionId};
use worklog_domain::version::Stamp;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct History {
    pub document: DocumentId,
    pub label: String,
    /// The reason when the document is ended, as `ShownDocument::ended` is.
    pub ended: Option<String>,
    /// The one with the most behind it first.
    pub versions: Vec<HistoryRow>,
    pub unreadable: Vec<Unread>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HistoryRow {
    pub version: VersionId,
    pub written: Stamp,
    pub machine: Reference,
    pub change: String,
    pub parents: Vec<VersionId>,
    pub head: bool,
    /// The reason; `None` too for a version that does not read as a record.
    pub ended: Option<String>,
}

/// Takes a document only; a version's hash is a usage failure.
pub fn history(deps: &ReadDeps, address: &str) -> Result<History, Failure> {
    let lookup = Lookup::new(deps.store);
    let id = match resolve(&lookup, address)? {
        Resolved::Document(id) => id,
        Resolved::Version { .. } => {
            return Err(Failure::Usage(format!(
                "{address}: names a version; a history is of a document"
            )));
        }
    };
    let document = lookup.headers(&id)?;
    let of = lookup.reference(&id)?;
    let versions = document
        .history()
        .into_iter()
        .map(|version| {
            Ok(HistoryRow {
                version: version.id.clone(),
                written: version.envelope.written.clone(),
                machine: lookup.topic_reference(&version.envelope.machine)?,
                change: version.envelope.change.clone(),
                parents: version.envelope.parents.clone(),
                head: is_head(&document, version),
                ended: ended_of(version),
            })
        })
        .collect::<Result<_, Failure>>()?;
    Ok(History {
        unreadable: unread(&document),
        document: id,
        ended: of.ended().map(str::to_owned),
        label: of.label,
        versions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{
        ENDED, fact, fact_fields, fork, head, refused, to, topic_fields, world, world_with_atlas,
    };
    use alloc::vec;
    use worklog_domain::ports::Clock;
    use worklog_domain::version::ReadError;

    #[test]
    fn a_history_is_newest_first_and_marks_the_head() {
        let (world, lantern) = world();
        let second = world.amend(&lantern, &topic_fields("lantern", ""), "second\n");
        let third = world.amend(&lantern, &topic_fields("lantern", ""), "third\n");
        let history = history(&world.deps().read(), "lantern").unwrap();
        assert_eq!(history.document, lantern);
        assert_eq!(history.label, "lantern");
        let ids: Vec<&VersionId> = history.versions.iter().map(|v| &v.version).collect();
        assert_eq!(ids[..2], [&third, &second]);
        assert_eq!(ids.len(), 3);
        let heads: Vec<bool> = history.versions.iter().map(|v| v.head).collect();
        assert_eq!(heads, [true, false, false]);

        let text = refused(super::history(&world.deps().read(), "nobody"));
        assert!(text.contains("names no document"), "{text}");
        let by_version = super::history(&world.deps().read(), &third.as_str()[3..12]);
        assert!(
            matches!(by_version, Err(Failure::Usage(_))),
            "{by_version:?}"
        );
    }

    fn history_questions(versions: usize) -> usize {
        let (world, lantern, atlas) = world_with_atlas();
        let relay = fact(&world, &lantern, "relay-pin", "");
        for round in 1..versions {
            world.amend_linking(
                &relay,
                &fact_fields(&lantern, "relay-pin", "s", ""),
                &format!("{round} [[atlas]]\n"),
                &[("atlas", Some(&atlas))],
            );
        }
        let world = world.counted();
        let deps = world.deps();
        let history = history(&deps.read(), relay.as_str()).unwrap();
        assert_eq!(history.versions.len(), versions);
        assert_eq!(history.label, "lantern/relay-pin");
        assert_eq!(history.versions[0].machine.label, "desk");
        assert_eq!(world.store.scans(), 1);
        world.store.questions()
    }

    #[test]
    fn a_history_asks_the_store_no_more_for_a_document_of_many_versions() {
        assert_eq!(history_questions(1), 3);
        assert_eq!(history_questions(50), 3);
    }

    #[test]
    fn a_history_row_is_what_names_a_version_and_nothing_it_holds() {
        let (world, lantern) = world();
        let root = head(&world, &lantern);
        let ended = world.amend(&lantern, &topic_fields("lantern", ENDED), "gone\n");
        let history = history(&world.deps().read(), "lantern").unwrap();
        assert_eq!(
            history.versions,
            [
                HistoryRow {
                    version: ended,
                    written: world.clock.now(),
                    machine: to(&world.machine(), "desk"),
                    change: "save".to_owned(),
                    parents: vec![root.id.clone()],
                    head: true,
                    ended: Some("retired".to_owned()),
                },
                HistoryRow {
                    version: root.id.clone(),
                    written: root.envelope.written.clone(),
                    machine: to(&world.machine(), "desk"),
                    change: "new".to_owned(),
                    parents: Vec::new(),
                    head: false,
                    ended: None,
                },
            ]
        );
    }

    #[test]
    fn the_history_of_a_fork_and_of_an_unreadable_document() {
        let (world, lantern) = world();
        let heads = fork(&world, &lantern, &topic_fields("lantern", ""));
        let shown = history(&world.deps().read(), "lantern").unwrap();
        assert_eq!(shown.versions.len(), 3);
        let flagged: Vec<&VersionId> = shown
            .versions
            .iter()
            .filter(|version| version.head)
            .map(|version| &version.version)
            .collect();
        assert_eq!(flagged.len(), 2);
        assert!(heads.iter().all(|head| flagged.contains(&head)));

        let stray = DocumentId::from_bytes([0xc4; 16]);
        let version = VersionId::of(b"x");
        world
            .store
            .plant_unreadable(&stray, version.clone(), ReadError::Corrupt);
        let shown = history(&world.deps().read(), stray.as_str()).unwrap();
        assert_eq!(shown.label, stray.short());
        assert!(shown.versions.is_empty());
        assert_eq!(shown.unreadable[0].version, Some(version));
    }
}

use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};

use super::links::linkers_of_each;
use super::{
    Resolved, ShownVersion, Side, Unread, against_parents, held, is_head, resolve, shown_version,
    unread,
};
use crate::heads::{ended_for, is_forked, kind_of, row_head};
use crate::lookup::Lookup;
use crate::show::Linker;
use crate::{Failure, ReadDeps};
use worklog_domain::id::DocumentId;
use worklog_schema::KindOf;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Shown {
    Document(ShownDocument),
    Version(Box<Compared>),
}

/// A version beside what it changed. Its JSON is `document`, `label` and `document_ended`,
/// the version's own keys and `sides` after them.
#[derive(Clone, Debug, PartialEq)]
pub struct Compared {
    pub document: DocumentId,
    pub label: String,
    /// The reason when the document is ended, as `ShownDocument::ended` is.
    pub document_ended: Option<String>,
    pub version: ShownVersion,
    /// One for each parent in the order the version lists them, or one against nothing for a
    /// first version; `before` is the parent's text as `version.text` is the version's.
    pub sides: Vec<Side>,
}

impl Serialize for Compared {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let ShownVersion {
            version,
            written,
            machine,
            change,
            parents,
            head,
            ended,
            text,
            fields,
            body,
            links,
        } = &self.version;
        let mut keyed = serializer.serialize_struct("Compared", 15)?;
        keyed.serialize_field("document", &self.document)?;
        keyed.serialize_field("label", &self.label)?;
        keyed.serialize_field("document_ended", &self.document_ended)?;
        keyed.serialize_field("version", version)?;
        keyed.serialize_field("written", written)?;
        keyed.serialize_field("machine", machine)?;
        keyed.serialize_field("change", change)?;
        keyed.serialize_field("parents", parents)?;
        keyed.serialize_field("head", head)?;
        keyed.serialize_field("ended", ended)?;
        keyed.serialize_field("text", text)?;
        keyed.serialize_field("fields", fields)?;
        keyed.serialize_field("body", body)?;
        keyed.serialize_field("links", links)?;
        keyed.serialize_field("sides", &self.sides)?;
        keyed.end()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ShownDocument {
    pub document: DocumentId,
    /// As stored, also for a kind this worklog does not know; `None` when no version reads.
    pub kind: Option<String>,
    /// The kind the document's row head reads as; `None` when no head reads as a record,
    /// which none of an unknown kind does, and when that kind is not the one `kind` holds.
    pub reads_as: Option<KindOf>,
    pub label: String,
    pub former: Vec<String>,
    pub forked: bool,
    /// The reason when the document is ended, which a fork with a head that is not ended is
    /// not.
    pub ended: Option<String>,
    /// One when live, several when forked, in head order.
    pub heads: Vec<ShownVersion>,
    pub unreadable: Vec<Unread>,
    /// What `linked_from` gives; `show` leaves it empty.
    pub linked_from: Vec<Linker>,
}

/// Resolves a document by name, id prefix or former name, and a version by the start of its
/// hash with or without `b3-`; a name wins over a prefix. Refuses an address that names
/// nothing or several documents or versions, and a version whose file does not read. An ended
/// or unreadable document is shown too.
pub fn show(deps: &ReadDeps, address: &str) -> Result<Shown, Failure> {
    shown(&Lookup::new(deps.store), address)
}

/// Which documents linking a shown one `show_each` gives with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Linkers {
    None,
    Live,
    EndedToo,
}

/// Each of `targets` as `show` gives it, or the failure that kept it from being shown, in the
/// order given, and unless `linkers` is `None` with what links each document as `linked_from`
/// gives it. A store problem fails the whole call.
pub fn show_each(
    deps: &ReadDeps,
    targets: &[&str],
    linkers: Linkers,
) -> Result<Vec<Result<Shown, Failure>>, Failure> {
    let lookup = Lookup::new(deps.store);
    let mut each = Vec::new();
    for target in targets {
        match shown(&lookup, target) {
            Err(failure @ Failure::Store(_)) => return Err(failure),
            shown => each.push(shown),
        }
    }
    if linkers == Linkers::None {
        return Ok(each);
    }
    let mut documents: Vec<&mut ShownDocument> = (each.iter_mut())
        .filter_map(|shown| match shown {
            Ok(Shown::Document(document)) => Some(document),
            _ => None,
        })
        .collect();
    let targets = (documents.iter().map(|document| document.document.clone())).collect();
    let linking = linkers_of_each(&lookup, &targets, linkers == Linkers::EndedToo)?;
    for document in &mut documents {
        document.linked_from = linking.get(&document.document).cloned().unwrap_or_default();
    }
    Ok(each)
}

fn shown(lookup: &Lookup, address: &str) -> Result<Shown, Failure> {
    let resolved = resolve(lookup, address)?;
    match resolved {
        Resolved::Document(id) => {
            let document = lookup.headers(&id)?;
            let label = lookup.label(&id)?;
            let heads = document
                .heads()
                .into_iter()
                .map(|head| {
                    let head = lookup.version(&id, &head.id, address)?;
                    shown_version(lookup, &head, true)
                })
                .collect::<Result<_, _>>()?;
            let speaking = row_head(&document).map(|(_, record)| record);
            Ok(Shown::Document(ShownDocument {
                kind: document.kind().map(ToString::to_string),
                reads_as: (speaking.as_ref())
                    .map(|record| record.content.kind())
                    .filter(|kind| kind_of(&document) == Some(*kind)),
                forked: is_forked(&document),
                ended: speaking.as_ref().and_then(ended_for),
                former: lookup.former_addresses(&id)?,
                unreadable: unread(&document),
                linked_from: Vec::new(),
                document: id,
                label,
                heads,
            }))
        }
        Resolved::Version { document, version } => {
            let held_document = lookup.headers(&document)?;
            let version = held(lookup, &held_document, &version, address)?;
            let head = is_head(&held_document, &version);
            let of = lookup.reference(&document)?;
            Ok(Shown::Version(Box::new(Compared {
                document_ended: of.ended().map(str::to_owned),
                label: of.label,
                sides: against_parents(lookup, &held_document, &version, address)?,
                version: shown_version(lookup, &version, head)?,
                document,
            })))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draft::checkout;
    use crate::lookup::Stored;
    use crate::read::show::{FieldItem, Linked, ShownField, diff, history, linked_from};
    use crate::testing::{
        ENDED, ENDED_FACT, REMOVED, TOPIC, World, fact, fact_fields, fork, head, head_id, refused,
        to, to_ended, topic, topic_fields, world, world_with_atlas, written_at,
    };
    use alloc::format;
    use alloc::vec;
    use worklog_domain::id::VersionId;
    use worklog_domain::ports::{Drafts, DraftsRead, Store, StoreRead};
    use worklog_domain::testing::{FailingStore, after, first, lantern};
    use worklog_domain::version::ReadError;

    fn shown_document(world: &World, address: &str) -> ShownDocument {
        match show(&world.deps().read(), address).unwrap() {
            Shown::Document(document) => document,
            Shown::Version(_) => panic!("expected a document"),
        }
    }

    #[test]
    fn a_document_whose_speaking_head_is_of_another_kind_than_it_is_stored_as_reads_as_none() {
        let (world, _) = world();
        let mixed = DocumentId::from_bytes([0x5a; 16]);
        let as_topic = first(&mixed, "topic", &topic_fields("compass", ""), "\n");
        let as_fact = (0..64)
            .map(|round| {
                first(
                    &mixed,
                    "fact",
                    "name = \"compass\"\n",
                    &format!("{round}\n"),
                )
            })
            .find(|version| version.id < as_topic.id)
            .expect("a version that sorts before the topic's");
        world.store.put(&as_topic).unwrap();
        world.store.put(&as_fact).unwrap();

        let shown = shown_document(&world, mixed.as_str());
        assert_eq!(shown.kind.as_deref(), Some("fact"));
        assert_eq!(shown.label, "compass");
        assert_eq!(shown.reads_as, None);
    }

    #[test]
    fn a_shown_document_reads_as_the_kind_its_listing_row_has_and_as_none_when_no_head_reads() {
        let (world, lantern, atlas) = world_with_atlas();
        let relay = fact(&world, &lantern, "relay-pin", "");
        world.amend(&atlas, &topic_fields("atlas", ENDED), "\n");
        let gadget = world.put("gadget", "size = 4\n", "\n");
        let deps = world.deps();

        let listed = crate::list::topics(&deps.read(), None, true).unwrap();
        for (address, id) in [("lantern", &lantern), ("atlas", &atlas)] {
            let row = (listed.iter().map(|topic| &topic.row)).find(|row| row.document == *id);
            let shown = shown_document(&world, address);
            assert_eq!(shown.reads_as, row.map(|row| row.kind), "{address}");
            assert_eq!(shown.reads_as, Some(KindOf::Topic), "{address}");
        }

        let facts = crate::list::facts(&deps.read(), None, false).unwrap();
        assert_eq!(facts[0].row.document, relay);
        assert_eq!(
            shown_document(&world, "lantern/relay-pin").reads_as,
            Some(facts[0].row.kind)
        );

        let unknown = shown_document(&world, gadget.short());
        assert_eq!(
            (unknown.kind.as_deref(), unknown.reads_as),
            (Some("gadget"), None)
        );
        let unread = world.put("topic", "name = 4\n", "\n");
        let unread = shown_document(&world, unread.as_str());
        assert_eq!(
            (unread.kind.as_deref(), unread.reads_as),
            (Some("topic"), None)
        );
    }

    fn walks_and_lookups(address: &dyn Fn(&DocumentId) -> String) -> (usize, usize) {
        let (world, lantern) = world();
        let world = world.counted();
        let deps = world.deps();
        show(&deps.read(), &address(&lantern)).unwrap();
        let lookups = world.store.prefixes.get();
        (world.store.scans() - lookups, lookups)
    }

    #[test]
    fn a_document_shown_by_its_whole_id_is_found_by_one_lookup_and_no_walk_of_the_store() {
        assert_eq!(walks_and_lookups(&ToString::to_string), (0, 1));
        let (walks, _) = walks_and_lookups(&|_| "lantern".to_owned());
        assert!(walks > 0);
    }

    fn compared(world: &World, address: &str) -> Compared {
        match show(&world.deps().read(), address).unwrap() {
            Shown::Version(compared) => *compared,
            Shown::Document(_) => panic!("expected a version"),
        }
    }

    fn shown_version(world: &World, address: &str) -> ShownVersion {
        compared(world, address).version
    }

    #[test]
    fn a_document_is_shown_by_name_id_prefix_or_former_name() {
        let world = World::new();
        topic(&world, "desk", "");
        let lantern = lantern();
        world
            .store
            .put(&first(
                &lantern,
                "topic",
                &topic_fields("lantern", ""),
                "\n",
            ))
            .unwrap();
        world.amend(
            &lantern,
            &topic_fields("lantern", "former_names = [\"lamp\"]\n"),
            "\n",
        );
        for address in ["lantern", "lamp", "7f3a91"] {
            let shown = shown_document(&world, address);
            assert_eq!(shown.document, lantern);
            assert_eq!(shown.label, "lantern");
            assert_eq!(shown.kind.as_deref(), Some("topic"));
            assert_eq!(shown.former, vec!["lamp".to_owned()]);
            assert_eq!((shown.heads.len(), shown.forked), (1, false));
            let head = &shown.heads[0];
            assert!(head.head && head.ended.is_none());
            assert_eq!(head.machine, to(&world.machine(), "desk"));
            assert_eq!(head.change, "save");
            assert!(
                head.text.starts_with("+++\nname = \"lantern\"\n"),
                "{}",
                head.text
            );
            assert!(
                head.text.contains("former_names = [\"lamp\"]"),
                "{}",
                head.text
            );
            assert!(head.text.contains("created = 2026-09-04"), "{}", head.text);
        }
        let text = refused(show(&world.deps().read(), "unknown"));
        assert!(text.contains("unknown: names no document"), "{text}");
    }

    #[test]
    fn a_machine_that_is_no_topic_is_shown_as_its_short_id() {
        let (world, lantern) = world();
        let relay = fact(&world, &lantern, "relay-pin", "");
        let root = head(&world, &lantern);
        let written = written_at(
            &world,
            &root,
            &topic_fields("lantern", ""),
            "2026-10-09T10:00:00+01:00",
            "\n",
            Some(&relay),
        );
        let absent = DocumentId::from_bytes([0xb8; 16]);
        let newest = written_at(
            &world,
            &written,
            &topic_fields("lantern", ""),
            "2026-10-09T11:00:00+01:00",
            "\n",
            Some(&absent),
        );
        assert_eq!(
            shown_version(&world, written.id.as_str()).machine,
            to(&relay, relay.short())
        );
        assert_eq!(
            shown_document(&world, "lantern").heads[0].machine,
            to(&absent, absent.short())
        );
        let history = history(&world.deps().read(), "lantern").unwrap();
        let machines: Vec<&str> = history
            .versions
            .iter()
            .map(|version| version.machine.label.as_str())
            .collect();
        assert_eq!(machines, [absent.short(), relay.short(), "desk"]);
        assert_eq!(history.versions[0].version, newest.id);
    }

    #[test]
    fn an_ended_document_is_shown() {
        let (world, lantern) = world();
        let root = head_id(&world, &lantern);
        assert_eq!(compared(&world, root.short()).document_ended, None);
        assert_eq!(
            history(&world.deps().read(), "lantern").unwrap().ended,
            None
        );

        world.amend(&lantern, &topic_fields("lantern", ENDED), "\n");
        let shown = shown_document(&world, "lantern");
        assert_eq!(shown.heads[0].ended.as_deref(), Some("retired"));
        assert!(shown.heads[0].text.contains("ended = \"retired\""));
        let old = compared(&world, root.short());
        assert_eq!(old.document_ended.as_deref(), Some("retired"));
        assert_eq!(old.version.ended, None);
        let history = history(&world.deps().read(), "lantern").unwrap();
        assert_eq!(history.ended.as_deref(), Some("retired"));
    }

    #[test]
    fn a_fork_shows_both_heads_and_a_collision_is_refused() {
        let (world, lantern) = world();
        let heads = fork(&world, &lantern, &topic_fields("lantern", ""));
        let shown = shown_document(&world, "lantern");
        let shown_heads: Vec<&VersionId> = shown.heads.iter().map(|head| &head.version).collect();
        assert_eq!(shown_heads, heads.iter().collect::<Vec<_>>());
        assert!(shown.heads.iter().all(|head| head.head));
        assert!(shown.forked);

        topic(&world, "phone", "");
        topic(&world, "phone", "");
        let text = refused(show(&world.deps().read(), "phone"));
        assert!(text.contains("is held by several documents"), "{text}");
    }

    #[test]
    fn a_version_is_shown_by_prefix_with_or_without_the_algorithm() {
        let (world, lantern) = world();
        let second = world.amend(&lantern, &topic_fields("lantern", ""), "second\n");
        for prefix in [
            &second.as_str()[3..11],
            &second.as_str()[..11],
            second.as_str(),
        ] {
            let compared = compared(&world, prefix);
            assert_eq!(compared.document, lantern);
            assert_eq!(compared.label, "lantern");
            let shown = compared.version;
            assert_eq!(shown.version, second);
            assert!(shown.head);
            assert_eq!(shown.parents.len(), 1);
            assert!(shown.text.ends_with("+++\nsecond\n"), "{}", shown.text);
        }
        let root = &shown_version(
            &world,
            &shown_version(&world, second.as_str()).parents[0].to_string(),
        );
        assert!(!root.head);
    }

    #[test]
    fn an_ambiguous_version_prefix_is_refused_and_a_name_wins_over_a_prefix() {
        let (world, lantern) = world();
        let mut ids = Vec::new();
        for round in 0..24 {
            ids.push(world.amend(
                &lantern,
                &topic_fields("lantern", ""),
                &format!("{round}\n"),
            ));
        }
        let shared = ids
            .iter()
            .map(|id| id.as_str().as_bytes()[3] as char)
            .filter(|c| *c != '0')
            .find(|c| {
                ids.iter()
                    .filter(|id| id.as_str().as_bytes()[3] as char == *c)
                    .count()
                    > 1
            })
            .expect("two versions share a first digit");
        let shared = shared.to_string();
        assert!(world.store.documents_under(&shared).unwrap().is_empty());
        let text = refused(show(&world.deps().read(), &shared));
        assert!(text.contains("is held by several versions"), "{text}");

        let named = ids
            .iter()
            .map(|id| id.as_str()[3..6].to_owned())
            .find(|prefix| {
                prefix.bytes().any(|b| b.is_ascii_lowercase()) && !prefix.starts_with('0')
            })
            .expect("a prefix that could be a name");
        assert!(world.store.documents_under(&named).unwrap().is_empty());
        let version = ids
            .iter()
            .find(|id| id.as_str()[3..].starts_with(&named))
            .unwrap();
        assert_eq!(shown_version(&world, &named).version, *version);
        let wins = topic(&world, &named, "");
        assert_eq!(shown_document(&world, &named).document, wins);
    }

    #[test]
    fn references_are_shown_as_labels_and_an_absent_target_as_a_short_id() {
        let (world, lantern) = world();
        let relay = fact(&world, &lantern, "relay-pin", "");
        let shown = shown_document(&world, "lantern/relay-pin");
        assert_eq!(shown.document, relay);
        assert_eq!(shown.label, "lantern/relay-pin");
        assert!(shown.heads[0].text.contains("topic = \"lantern\""));

        let absent = DocumentId::from_bytes([0xb8; 16]);
        let atlas = topic(&world, "atlas", "");
        world.amend(
            &atlas,
            &format!(
                "name = \"atlas\"\n{TOPIC}{ENDED}ended_by = \"{relay}\"\npart_of = [\"{absent}\", \"{lantern}\"]\n"
            ),
            "\n",
        );
        let text = &shown_document(&world, "atlas").heads[0].text;
        assert!(text.contains("ended_by = \"lantern/relay-pin\""), "{text}");
        assert!(
            text.contains(&format!("part_of = [\"{}\", \"lantern\"]", absent.short())),
            "{text}"
        );
    }

    fn text(text: &str) -> FieldItem {
        FieldItem::Text {
            text: text.to_owned(),
        }
    }

    fn reference(document: &DocumentId, label: &str) -> FieldItem {
        FieldItem::Reference {
            reference: to(document, label),
        }
    }

    fn field(name: &str, value: FieldItem) -> ShownField {
        items(name, vec![value])
    }

    fn items(name: &str, values: Vec<FieldItem>) -> ShownField {
        ShownField {
            name: name.to_owned(),
            values,
        }
    }

    #[test]
    fn a_version_carries_its_fields_in_stored_order_and_its_body_apart_from_them() {
        let (world, lantern) = world();
        fact(&world, &lantern, "relay-pin", "idea = true\n");
        let shown = shown_document(&world, "lantern/relay-pin");
        let head = &shown.heads[0];
        assert_eq!(head.body, "The relay.\n");
        assert_eq!(
            head.fields,
            [
                field("name", text("relay-pin")),
                field("topic", reference(&lantern, "lantern")),
                field("created", text("2026-09-04")),
                field("confirmed", text("2026-09-04")),
                field("summary", text("s")),
                field("idea", text("true")),
            ]
        );
        assert!(head.text.ends_with("idea = true\n+++\nThe relay.\n"));
    }

    #[test]
    fn a_field_that_refers_to_documents_carries_each_by_id_with_the_label_the_text_shows() {
        let (world, lantern) = world();
        let relay = fact(&world, &lantern, "relay-pin", "");
        let absent = DocumentId::from_bytes([0xb8; 16]);
        let atlas = topic(&world, "atlas", "");
        let saved = world.amend(
            &atlas,
            &format!(
                "name = \"atlas\"\nformer_names = [\"map\", \"chart\"]\n{TOPIC}{ENDED}\
                 ended_by = \"{relay}\"\npart_of = [\"{absent}\", \"{lantern}\"]\nuses = []\n"
            ),
            "\n",
        );
        let shown = shown_version(&world, saved.as_str());
        assert_eq!(
            shown.fields,
            [
                field("name", text("atlas")),
                items("former_names", vec![text("map"), text("chart")]),
                field("created", text("2026-09-04")),
                field("summary", text("s")),
                field("ended", text("retired")),
                field("ended_on", text("2026-10-09")),
                field("note", text("n")),
                field("ended_by", reference(&relay, "lantern/relay-pin")),
                items(
                    "part_of",
                    vec![
                        reference(&absent, absent.short()),
                        reference(&lantern, "lantern")
                    ]
                ),
                items("uses", Vec::new()),
            ]
        );
        assert!(
            shown.text.contains("ended_by = \"lantern/relay-pin\""),
            "{}",
            shown.text
        );
        assert_eq!(shown.body, "\n");
    }

    #[test]
    fn an_item_is_a_reference_only_where_the_kind_holds_ids_and_the_item_is_an_id() {
        let (world, lantern) = world();
        let gadget = world.put(
            "gadget",
            &format!("size = 4\ntopic = \"{lantern}\"\n"),
            "\n",
        );
        assert_eq!(
            shown_document(&world, gadget.as_str()).heads[0].fields,
            [
                field("size", text("4")),
                field("topic", text(lantern.as_str()))
            ]
        );

        let loose = world.put(
            "topic",
            &format!(
                "name = \"loose\"\n{TOPIC}part_of = [\"{lantern}\", \"loose\", 4]\n\
                 uses = \"lantern\"\nended_by = 4\n"
            ),
            "\n",
        );
        let fields = shown_document(&world, loose.as_str()).heads[0]
            .fields
            .clone();
        assert_eq!(
            fields[3..],
            [
                items(
                    "part_of",
                    vec![reference(&lantern, "lantern"), text("loose"), text("4")]
                ),
                field("uses", text("lantern")),
                field("ended_by", text("4")),
            ]
        );
        let shown = &shown_document(&world, loose.as_str()).heads[0];
        assert!(
            shown.text.contains("part_of = [\"lantern\", \"loose\", 4]"),
            "{}",
            shown.text
        );
    }

    fn linked(text: &str, target: Option<(&DocumentId, &str)>) -> Linked {
        Linked {
            text: text.to_owned(),
            target: target.map(|(document, label)| to(document, label)),
        }
    }

    fn linked_ended(text: &str, document: &DocumentId, label: &str, reason: &str) -> Linked {
        Linked {
            text: text.to_owned(),
            target: Some(to_ended(document, label, reason)),
        }
    }

    #[test]
    fn a_link_carries_the_reason_its_target_ended_with() {
        let (world, lantern, atlas) = world_with_atlas();
        let relay = fact(&world, &lantern, "relay-pin", "");
        let fuse = fact(&world, &lantern, "fuse", ENDED_FACT);
        let phone = topic(&world, "phone", ENDED);
        let unheld = DocumentId::from_bytes([0x42; 16]);
        world.amend_linking(
            &atlas,
            &topic_fields("atlas", ""),
            "\n",
            &[
                ("compass", Some(&unheld)),
                ("lantern/fuse", Some(&fuse)),
                ("lantern/relay-pin", Some(&relay)),
                ("phone", None),
                ("unknown", None),
            ],
        );
        assert_eq!(
            shown_document(&world, "atlas").heads[0].links,
            [
                linked("compass", Some((&unheld, unheld.short()))),
                linked_ended("lantern/fuse", &fuse, "lantern/fuse", "false"),
                linked("lantern/relay-pin", Some((&relay, "lantern/relay-pin"))),
                linked_ended("phone", &phone, "phone", "retired"),
                linked("unknown", None),
            ]
        );
    }

    #[test]
    fn a_link_to_a_fork_is_ended_when_check_says_its_target_is() {
        let (world, lantern, atlas) = world_with_atlas();
        world.amend_linking(
            &lantern,
            &topic_fields("lantern", ""),
            "\n",
            &[("atlas", Some(&atlas))],
        );
        let noticed = |world: &World| -> Vec<String> {
            let found = crate::check::check(&world.deps().read()).unwrap();
            (found.notices.into_iter())
                .map(|finding| finding.what)
                .collect()
        };
        let link = |world: &World| shown_document(world, "lantern").heads[0].links[0].clone();

        let root = head(&world, &atlas);
        let live = after(&[&root], &topic_fields("atlas", ""), "live\n");
        let removed = after(&[&root], &topic_fields("atlas", REMOVED), "gone\n");
        world.store.put(&live).unwrap();
        world.store.put(&removed).unwrap();
        assert_eq!(link(&world), linked("atlas", Some((&atlas, "atlas"))));
        assert!(noticed(&world).is_empty());

        let stamp = "2026-10-09T20:00:00+01:00";
        written_at(
            &world,
            &live,
            &topic_fields("atlas", ENDED),
            stamp,
            "\n",
            None,
        );
        assert_eq!(
            link(&world),
            linked_ended("atlas", &atlas, "atlas", "retired")
        );
        assert_eq!(noticed(&world), ["link atlas: atlas is ended"]);
    }

    #[test]
    fn a_version_carries_its_links_by_text_with_the_label_each_document_has_now() {
        let (world, lantern) = world();
        let relay = fact(&world, &lantern, "relay-pin", "");
        let atlas = topic(&world, "atlas", "");
        let unheld = DocumentId::from_bytes([0x42; 16]);
        let root = head_id(&world, &atlas);
        let saved = world.amend_linking(
            &atlas,
            &topic_fields("atlas", ""),
            "See [[lantern/relay-pin]], [[unknown]], [[Not A Name]] and [[phone]].\n",
            &[
                ("unknown", None),
                ("phone", Some(&unheld)),
                ("lantern/relay-pin", Some(&relay)),
                ("Not A Name", None),
            ],
        );
        let stored = [
            linked("Not A Name", None),
            linked("lantern/relay-pin", Some((&relay, "lantern/relay-pin"))),
            linked("phone", Some((&unheld, unheld.short()))),
            linked("unknown", None),
        ];
        assert_eq!(shown_document(&world, "atlas").heads[0].links, stored);
        assert_eq!(shown_version(&world, saved.as_str()).links, stored);
        assert_eq!(shown_version(&world, root.as_str()).links, []);

        world.amend(
            &relay,
            &fact_fields(
                &lantern,
                "relay-coil",
                "s",
                "former_names = [\"relay-pin\"]\n",
            ),
            "\n",
        );
        let renamed = linked("lantern/relay-pin", Some((&relay, "lantern/relay-coil")));
        assert_eq!(shown_document(&world, "atlas").heads[0].links[1], renamed);
    }

    #[test]
    fn the_text_of_a_link_is_its_target_without_the_spaces_around_it() {
        let (world, lantern) = world();
        let atlas = topic(&world, "atlas", "");
        checkout(&world.deps(), "lantern").unwrap();
        let mut draft = world.drafts.read(&lantern).unwrap().unwrap();
        "See [[ atlas ]] and [[  Not A Name ]].\n".clone_into(&mut draft.body);
        world.drafts.write(&draft).unwrap();
        crate::save::save(&world.deps(), "lantern").unwrap();
        assert_eq!(
            shown_document(&world, "lantern").heads[0].links,
            [
                linked("Not A Name", None),
                linked("atlas", Some((&atlas, "atlas")))
            ]
        );
    }

    #[test]
    fn a_link_to_a_document_with_no_version_that_reads_is_labeled_by_its_short_id() {
        let (world, lantern) = world();
        let stray = DocumentId::from_bytes([0xc4; 16]);
        world
            .store
            .plant_unreadable(&stray, VersionId::of(b"x"), ReadError::Corrupt);
        world.amend_linking(
            &lantern,
            &topic_fields("lantern", ""),
            "[[phone]]\n",
            &[("phone", Some(&stray))],
        );
        assert_eq!(
            shown_document(&world, "lantern").heads[0].links,
            [linked("phone", Some((&stray, stray.short()))),]
        );
    }

    #[test]
    fn a_link_to_a_document_with_a_head_that_does_not_read_is_ended_by_the_heads_that_do() {
        let (world, lantern) = world();
        let atlas = world.put("topic", "name = \"atlas\"\n", "\n");
        world.amend_linking(
            &lantern,
            &topic_fields("lantern", ""),
            "\n",
            &[("atlas", Some(&atlas))],
        );
        let link = |world: &World| shown_document(world, "lantern").heads[0].links[0].clone();
        assert_eq!(link(&world), linked("atlas", Some((&atlas, atlas.short()))));

        let unread = head(&world, &atlas);
        let retired = after(&[&unread], &topic_fields("atlas", ENDED), "\n");
        world.store.put(&retired).unwrap();
        world
            .store
            .put(&after(&[&unread], "name = \"atlas\"\n", "unread\n"))
            .unwrap();
        assert_eq!(
            link(&world),
            linked_ended("atlas", &atlas, "atlas", "retired")
        );
    }

    fn questions_showing(links: &[(&str, bool)]) -> (usize, usize) {
        let (world, lantern, atlas) = world_with_atlas();
        let links: Vec<(&str, Option<&DocumentId>)> = (links.iter())
            .map(|(text, stored)| (*text, stored.then_some(&atlas)))
            .collect();
        world.amend_linking(&lantern, &topic_fields("lantern", ""), "\n", &links);
        let world = world.counted();
        let deps = world.deps();
        show(&deps.read(), lantern.as_str()).unwrap();
        (world.store.scans(), world.store.questions())
    }

    #[test]
    fn a_shown_document_asks_the_store_about_a_link_only_where_none_was_stored() {
        let plain = questions_showing(&[]);
        assert_eq!(
            questions_showing(&[("atlas", true)]),
            (plain.0, plain.1 + 1)
        );
        let (scans, questions) = questions_showing(&[("atlas", false), ("unknown", true)]);
        assert_eq!((scans, questions), (plain.0 + 1, plain.1 + 1));
    }

    #[test]
    fn a_document_with_no_readable_head_is_shown_with_what_is_wrong() {
        let (world, _) = world();
        let stray = DocumentId::from_bytes([0xc4; 16]);
        let version = VersionId::of(b"x");
        world
            .store
            .plant_unreadable(&stray, version.clone(), ReadError::Corrupt);
        let shown = shown_document(&world, stray.as_str());
        assert_eq!(shown.kind, None);
        assert_eq!(shown.label, stray.short());
        assert!(shown.heads.is_empty());
        assert_eq!(shown.unreadable.len(), 1);
        assert_eq!(shown.unreadable[0].version, Some(version));
    }

    #[test]
    fn a_document_whose_directory_did_not_list_is_shown_by_its_id_with_the_reason() {
        let (world, _) = world();
        let stray = DocumentId::from_bytes([0xc4; 16]);
        (world.store).plant_unlisted(&stray, "Permission denied (os error 13)");
        let shown = shown_document(&world, stray.short());
        assert!(shown.heads.is_empty());
        let [directory] = &shown.unreadable[..] else {
            panic!("{:?}", shown.unreadable);
        };
        assert_eq!(directory.version, None);
        assert_eq!(
            directory.note(),
            "its directory does not list: Permission denied (os error 13)"
        );
    }

    #[test]
    fn a_document_is_ended_when_the_head_that_speaks_for_it_is() {
        let (world, lantern) = world();
        assert_eq!(shown_document(&world, "lantern").ended, None);
        let root = head(&world, &lantern);
        let at = |hour: &str, rest: &str| {
            written_at(
                &world,
                &root,
                &topic_fields("lantern", rest),
                &format!("2026-10-09T{hour}:00:00+01:00"),
                "\n",
                None,
            )
        };
        at("10", "");
        at("11", ENDED);
        let forked = shown_document(&world, "lantern");
        assert!(forked.forked);
        assert_eq!(forked.ended, None);
        let ended: Vec<Option<&str>> = (forked.heads.iter())
            .map(|head| head.ended.as_deref())
            .collect();
        assert!(ended.contains(&Some("retired")) && ended.contains(&None));

        let atlas = topic(&world, "atlas", "");
        let root = head(&world, &atlas);
        for (hour, reason) in [("10", "retired"), ("11", "merged")] {
            written_at(
                &world,
                &root,
                &topic_fields(
                    "atlas",
                    &format!("ended = \"{reason}\"\nended_on = 2026-10-09\nnote = \"n\"\n"),
                ),
                &format!("2026-10-09T{hour}:00:00+01:00"),
                "\n",
                None,
            );
        }
        let closed = shown_document(&world, "atlas");
        assert!(closed.forked);
        assert_eq!(closed.ended.as_deref(), Some("merged"));

        let phone = topic(&world, "phone", "");
        world.amend(&phone, &topic_fields("phone", ENDED), "\n");
        assert_eq!(
            shown_document(&world, "phone").ended.as_deref(),
            Some("retired")
        );
    }

    #[test]
    fn a_version_shown_carries_what_a_diff_of_it_gives() {
        let (world, lantern) = world();
        let root = head(&world, &lantern);
        let heads = fork(&world, &lantern, &topic_fields("lantern", ""));
        let joined = world.amend(&lantern, &topic_fields("lantern", ""), "joined\n");
        for version in [&root.id, &heads[0], &joined] {
            let Shown::Version(compared) = show(&world.deps().read(), version.as_str()).unwrap()
            else {
                panic!("expected a version");
            };
            let diff = diff(&world.deps().read(), version.as_str(), None).unwrap();
            assert_eq!(compared.sides, diff.sides);
            assert_eq!(compared.version.text, diff.after);
        }
        let Shown::Version(compared) = show(&world.deps().read(), joined.as_str()).unwrap() else {
            panic!("expected a version");
        };
        let against: Vec<Option<&VersionId>> = (compared.sides.iter())
            .map(|side| side.against.as_ref())
            .collect();
        assert_eq!(against, [Some(&heads[0]), Some(&heads[1])]);
        assert_eq!(compared.version.parents, heads);
    }

    #[test]
    fn a_version_that_does_not_read_is_refused_with_why() {
        let (world, lantern) = world();
        let broken = VersionId::of(b"broken");
        world
            .store
            .plant_unreadable(&lantern, broken.clone(), ReadError::Corrupt);
        for address in [broken.as_str(), &broken.as_str()[3..12]] {
            let text = refused(show(&world.deps().read(), address));
            assert!(
                text.contains(&format!("version {} does not read", broken.short())),
                "{text}"
            );
            assert!(text.contains(&ReadError::Corrupt.to_string()), "{text}");
        }
        let text = refused(diff(&world.deps().read(), &broken.as_str()[3..12], None));
        assert!(text.contains("does not read"), "{text}");
    }

    fn linkers_of(world: &World, address: &str, ended: bool) -> Vec<Linker> {
        let target = shown_document(world, address).document;
        linked_from(&world.deps().read(), &target, ended).unwrap()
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

    #[test]
    fn several_targets_are_each_shown_or_refused_with_what_links_each() {
        let (world, lantern) = world();
        let atlas = topic(&world, "atlas", "");
        linking_fact(&world, &lantern, "relay-pin", "", ("atlas", Some(&atlas)));
        linking_fact(&world, &lantern, "fuse", "", ("lantern", Some(&lantern)));
        let ended = fact(&world, &lantern, "wick", ENDED_FACT);
        let fields = fact_fields(&lantern, "wick", "s", ENDED_FACT);
        world.amend_linking(
            &ended,
            &fields,
            "See [[atlas]].\n",
            &[("atlas", Some(&atlas))],
        );
        let deps = world.deps();
        let targets = ["atlas", "phone", "lantern", "atlas"];
        let linked = |shown: &Result<Shown, Failure>| match shown {
            Ok(Shown::Document(document)) => document.linked_from.clone(),
            other => panic!("expected a document, got {other:?}"),
        };

        for (linkers, ended) in [(Linkers::Live, false), (Linkers::EndedToo, true)] {
            let each = show_each(&deps.read(), &targets, linkers).unwrap();
            assert_eq!(each.len(), 4);
            assert_eq!(linked(&each[0]), linkers_of(&world, "atlas", ended));
            assert_eq!(linked(&each[0]).len(), if ended { 2 } else { 1 });
            assert_eq!(linked(&each[2]), linkers_of(&world, "lantern", ended));
            assert_eq!(linked(&each[3]), linked(&each[0]));
            let Err(Failure::Refused(text)) = &each[1] else {
                panic!("a target naming nothing is refused alone: {:?}", each[1]);
            };
            assert!(text.contains("phone"), "{text}");
        }
        let bare = show_each(&deps.read(), &targets, Linkers::None).unwrap();
        assert_eq!(linked(&bare[0]), []);
        assert_eq!(bare[0], show(&deps.read(), "atlas"));
    }

    #[test]
    fn a_store_problem_fails_every_target() {
        let (world, _) = world();
        let deps = ReadDeps {
            store: Stored::new(&FailingStore),
            ..world.deps().read()
        };
        let each = show_each(&deps, &["lantern", "phone"], Linkers::Live);
        assert!(matches!(each, Err(Failure::Store(_))), "{each:?}");
    }
}

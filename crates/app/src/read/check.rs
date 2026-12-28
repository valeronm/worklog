use alloc::borrow::ToOwned;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use serde::Serialize;

use crate::heads::{kind_of, texts, unended_heads, unread_heads};
use crate::index::Topics;
use crate::lookup::Lookup;
use crate::rules::{
    Misfit, closing_edge, fits, holds_topic_open, links_are_checked, other_holders, stale_link,
};
use crate::unread::Unread;
use crate::{Failure, ReadDeps, counted};
use worklog_domain::document::Document;
use worklog_domain::id::DocumentId;
use worklog_domain::version::{Header, ReadError};
use worklog_schema::{Content, Directory, KindOf};

/// What a store holds that a write would have refused to make, and what a person may want
/// to look at.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Check {
    pub problems: Vec<Finding>,
    pub notices: Vec<Finding>,
    /// The documents with more than one head, of the kinds this worklog knows.
    pub fork_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// None for a finding about no one document.
    pub document: Option<DocumentId>,
    /// Of the document the finding is about, or the kind's word for a kind this worklog does
    /// not know.
    pub label: String,
    /// The reason when the document the finding is about is ended.
    pub ended: Option<String>,
    pub what: String,
}

type Reported = BTreeSet<(DocumentId, String)>;

// Many references in one store share a target.
#[derive(Default)]
struct Fits(BTreeMap<(DocumentId, Option<&'static str>, bool), Option<Misfit>>);

impl Fits {
    fn of(
        &mut self,
        lookup: &Lookup,
        id: &DocumentId,
        kind: Option<KindOf>,
        unended: bool,
    ) -> Result<Option<Misfit>, Failure> {
        let question = (id.clone(), kind.map(KindOf::word), unended);
        if let Some(answer) = self.0.get(&question) {
            return Ok(*answer);
        }
        let answer = fits(lookup, id, kind, unended)?;
        self.0.insert(question, answer);
        Ok(answer)
    }
}

/// Problems and notices each come by document label, then text.
///
/// A document is checked in each of its heads that reads as a record and is not ended, and a
/// head that does not read as a record is a problem; a file that does not read as a version,
/// or a directory that does not list, is reported whatever its document. A kind this worklog
/// does not know is one notice under the kind's word, counting its documents, whose heads are
/// not checked. A claim of this host's machine whose directory this host's home would fold is
/// a notice; a host with no machine topic or no home has none. An open proposal about an ended
/// document is a notice.
pub fn check(deps: &ReadDeps) -> Result<Check, Failure> {
    // A reading that trusts what the host remembers of the store answers for a file
    // rewritten in place.
    deps.store.reread()?;
    let lookup = Lookup::new(deps.store);
    let here = deps.host.machine()?.zip(deps.home()?);
    let (problems, notices) = found(&lookup, here.as_ref())?;
    let mut notices = labeled(&lookup, notices)?;
    for unknown in lookup.unknown()? {
        let documents = counted(unknown.documents.len(), "document", "documents");
        notices.push(Finding {
            document: None,
            label: unknown.kind.to_string(),
            ended: None,
            what: format!("{documents} of a kind this worklog does not know"),
        });
    }
    Ok(Check {
        problems: sorted(labeled(&lookup, problems)?),
        notices: sorted(notices),
        fork_count: lookup.forks()?.len(),
    })
}

type Here = (DocumentId, String);

fn found(lookup: &Lookup, here: Option<&Here>) -> Result<(Reported, Reported), Failure> {
    let topics = Topics::load(lookup)?;
    let mut seen: BTreeMap<DocumentId, Rc<Document>> = BTreeMap::new();
    for document in lookup.everything()? {
        seen.insert(document.id().clone(), document);
    }
    for document in lookup.holding_unreadable()? {
        seen.insert(document.id().clone(), document);
    }
    let named = named(&seen);
    let (mut problems, mut notices) = (Reported::new(), Reported::new());
    let mut fits = Fits::default();
    for (id, document) in &seen {
        for file in document.unreadable() {
            let what = Unread::from(file).finding();
            match file.why {
                ReadError::Newer { .. } => notices.insert((id.clone(), what)),
                _ => problems.insert((id.clone(), what)),
            };
        }
        if kind_of(document).is_none() {
            continue;
        }
        for (head, error) in unread_heads(document) {
            problems.insert((id.clone(), format!("{}: {error}", head.id.short())));
        }
        for (head, record) in unended_heads(document) {
            let mut wrong = references(lookup, &mut fits, head, record.content.kind())?;
            wrong.extend(name_held_twice(lookup, id, &record.content, &named)?);
            problems.extend(wrong.into_iter().map(|what| (id.clone(), what)));
            if let Some(what) = here.and_then(|here| unfolded(&record.content, here)) {
                notices.insert((id.clone(), what));
            }
            if let Some(what) = moot(lookup, &mut fits, &record.content)? {
                notices.insert((id.clone(), what));
            }
            if links_are_checked(record.content.kind()) {
                let stale = links(lookup, &mut fits, head)?;
                notices.extend(stale.into_iter().map(|what| (id.clone(), what)));
            }
        }
        if let Some(what) = cycle(&topics, id) {
            problems.insert((id.clone(), what));
        }
    }
    Ok((problems, notices))
}

fn sorted(mut findings: Vec<Finding>) -> Vec<Finding> {
    findings.sort_by(|a, b| (&a.label, &a.what).cmp(&(&b.label, &b.what)));
    findings
}

fn moot(lookup: &Lookup, fits: &mut Fits, content: &Content) -> Result<Option<String>, Failure> {
    let Content::Proposal(proposal) = content else {
        return Ok(None);
    };
    let Some(about) = &proposal.about else {
        return Ok(None);
    };
    Ok(match fits.of(lookup, about, None, true)? {
        Some(Misfit::Ended) => Some(format!("about: {}", unfit(lookup, about, Misfit::Ended)?)),
        _ => None,
    })
}

fn unfolded(content: &Content, (machine, home): &Here) -> Option<String> {
    let Content::Claim(claim) = content else {
        return None;
    };
    let stored = claim.directory.as_ref()?;
    let folded = Directory::on_host(stored.as_str(), Some(home)).ok()?;
    (claim.machine == *machine && folded != *stored).then(|| {
        format!(
            "directory: {stored} is under this machine's home; end this claim and claim {folded}"
        )
    })
}

fn labeled(lookup: &Lookup, found: Reported) -> Result<Vec<Finding>, Failure> {
    let mut findings = Vec::new();
    for (id, what) in found {
        let of = lookup.reference(&id)?;
        findings.push(Finding {
            ended: of.ended().map(str::to_owned),
            label: of.label,
            document: Some(id),
            what,
        });
    }
    Ok(findings)
}

fn named(seen: &BTreeMap<DocumentId, Rc<Document>>) -> BTreeMap<String, BTreeSet<DocumentId>> {
    let mut named: BTreeMap<String, BTreeSet<DocumentId>> = BTreeMap::new();
    for (id, document) in seen {
        for (_, record) in unended_heads(document) {
            if let Some((name, _)) = record.content.naming() {
                named
                    .entry(name.to_string())
                    .or_default()
                    .insert(id.clone());
            }
        }
    }
    named
}

fn unfit(lookup: &Lookup, id: &DocumentId, misfit: Misfit) -> Result<String, Failure> {
    Ok(match misfit {
        Misfit::Missing => format!("{} is missing", id.short()),
        other => format!("{} {other}", lookup.label(id)?),
    })
}

fn references(
    lookup: &Lookup,
    fits: &mut Fits,
    head: &Header,
    kind: KindOf,
) -> Result<Vec<String>, Failure> {
    let mut wrong = Vec::new();
    for reference in kind.references() {
        let key = reference.key;
        for text in texts(&head.fields, key) {
            let Ok(id) = DocumentId::parse(text) else {
                continue;
            };
            let unended = holds_topic_open(reference);
            if let Some(misfit) = fits.of(lookup, &id, reference.target, unended)? {
                wrong.push(format!("{key}: {}", unfit(lookup, &id, misfit)?));
            }
        }
    }
    Ok(wrong)
}

fn name_held_twice(
    lookup: &Lookup,
    id: &DocumentId,
    content: &Content,
    named: &BTreeMap<String, BTreeSet<DocumentId>>,
) -> Result<Vec<String>, Failure> {
    let Some((name, _)) = content.naming() else {
        return Ok(Vec::new());
    };
    let candidates = named.get(name.as_str()).into_iter().flatten();
    Ok(other_holders(lookup, id, content, candidates)?
        .iter()
        .map(|other| format!("name: {name} is also held by {}", other.short()))
        .collect())
}

fn links(lookup: &Lookup, fits: &mut Fits, head: &Header) -> Result<Vec<String>, Failure> {
    let mut stale = Vec::new();
    for (name, stored) in &head.links.0 {
        let found = lookup.linked_now(name, stored.as_ref())?;
        let link = stale_link(lookup, name, found.as_ref(), |id| {
            fits.of(lookup, id, None, true)
        })?;
        stale.extend(link.map(|link| link.to_string()));
    }
    Ok(stale)
}

fn cycle(topics: &Topics, id: &DocumentId) -> Option<String> {
    let name = topics.name(id)?;
    let key = closing_edge(id, topics.edges(id)?, |topic| topics.edges(topic))?;
    Some(format!("{key}: makes {name} part of itself"))
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use toml::Value;

    use super::*;
    use crate::save::save;
    use crate::show::{Linked, Shown, show};
    use crate::testing::{
        ENDED, ENDED_FACT, REJECTED, World, claim_fields, entry, fact, fact_fields, followup, fork,
        head, list, proposal, refused, to, to_ended, topic, topic_fields, world, world_with_atlas,
    };
    use crate::{amend, draft, fork as forks};
    use worklog_domain::id::{DocumentId, VersionId};
    use worklog_domain::ports::{Clock, Drafts, DraftsRead, Ids, Store, StoreRead};
    use worklog_domain::testing::{after, first};
    use worklog_domain::version::{Envelope, Kind, Links, ReadError, Version};
    use worklog_schema::{KindOf, Record};

    fn labeled_only(findings: Vec<Finding>) -> Vec<Finding> {
        let labeled = |found: Finding| Finding {
            document: None,
            ended: None,
            ..found
        };
        findings.into_iter().map(labeled).collect()
    }

    fn checked(world: &World) -> Check {
        let found = check(&world.deps().read()).unwrap();
        Check {
            problems: labeled_only(found.problems),
            notices: labeled_only(found.notices),
            fork_count: found.fork_count,
        }
    }

    fn finding(label: &str, what: &str) -> Finding {
        Finding {
            document: None,
            label: label.to_owned(),
            ended: None,
            what: what.to_owned(),
        }
    }

    #[test]
    fn a_finding_holds_the_reason_the_document_it_is_about_ended_with() {
        let (world, lantern, atlas) = world_with_atlas();
        for topic in [&lantern, &atlas] {
            let lost = version_id(topic.short());
            world
                .store
                .plant_unreadable(topic, lost, ReadError::Corrupt);
        }
        world.amend(&atlas, &topic_fields("atlas", ENDED), "\n");
        let found = check(&world.deps().read()).unwrap();
        let ended: Vec<(&str, Option<&str>)> = (found.problems.iter())
            .map(|found| (found.label.as_str(), found.ended.as_deref()))
            .collect();
        assert_eq!(ended, [("atlas", Some("retired")), ("lantern", None)]);
    }

    #[test]
    fn a_finding_holds_the_document_it_is_about_and_none_for_a_kind_not_known() {
        let (world, lantern) = world();
        let lost = version_id("lost");
        world
            .store
            .plant_unreadable(&lantern, lost.clone(), ReadError::Corrupt);
        let newer = version_id("newer");
        world
            .store
            .plant_unreadable(&lantern, newer, ReadError::Newer { format: 2 });
        world.put("gadget", "size = 4\n", "\n");
        let found = check(&world.deps().read()).unwrap();
        let documents = |findings: &[Finding]| -> Vec<(String, Option<DocumentId>)> {
            (findings.iter())
                .map(|found| (found.label.clone(), found.document.clone()))
                .collect()
        };
        assert_eq!(
            documents(&found.problems),
            [("lantern".to_owned(), Some(lantern.clone()))]
        );
        assert_eq!(
            documents(&found.notices),
            [
                ("gadget".to_owned(), None),
                ("lantern".to_owned(), Some(lantern)),
            ]
        );
    }

    fn linking(
        world: &World,
        kind: &str,
        fields: &str,
        links: &[(&str, Option<&DocumentId>)],
    ) -> DocumentId {
        let id = world.ids.mint().unwrap();
        let envelope = Envelope::first(
            id.clone(),
            Kind::parse(kind).unwrap(),
            world.clock.now(),
            world.machine(),
            "new",
        );
        let links: BTreeMap<String, Option<DocumentId>> = links
            .iter()
            .map(|(name, target)| ((*name).to_owned(), target.cloned()))
            .collect();
        let names: Vec<&str> = links.keys().map(String::as_str).collect();
        let body = format!("[[{}]]\n", names.join("]]\n[["));
        let version =
            Version::compose(envelope, fields.parse().unwrap(), Links(links), body).unwrap();
        world.store.put(&version).unwrap();
        id
    }

    fn version_id(seed: &str) -> VersionId {
        VersionId::of(seed.as_bytes())
    }

    #[test]
    fn a_clean_store_gives_no_findings() {
        let (world, lantern, atlas) = world_with_atlas();
        let desk = world.machine();
        topic(
            &world,
            "phone",
            &format!(
                "{}{}",
                list("part_of", &[&lantern]),
                list("uses", &[&atlas, &desk])
            ),
        );
        let relay = fact(&world, &lantern, "relay-pin", "");
        let driver = entry(&world, "2026-10-08", "lamp-driver", &[&lantern, &atlas]);
        followup(
            &world,
            &[],
            "s",
            &format!(
                "{}entry = \"{driver}\"\nabout = \"{relay}\"\n",
                list("topics", &[&lantern])
            ),
        );
        world.put(
            "claim",
            &claim_fields(&world.machine(), &lantern, "/work/lantern"),
            "\n",
        );
        linking(
            &world,
            "topic",
            &topic_fields("map", ""),
            &[("lantern/relay-pin", Some(&relay))],
        );
        assert_eq!(checked(&world), Check::default());
    }

    #[test]
    fn a_reference_to_a_document_the_store_lacks_is_a_problem() {
        let (world, _) = world();
        let nowhere = DocumentId::from_bytes([0xab; 16]);
        let orphan = fact(&world, &nowhere, "relay-pin", "");
        fact(&world, &nowhere, "old-pin", ENDED_FACT);
        let found = checked(&world);
        assert_eq!(
            found.problems,
            [finding(orphan.short(), "topic: abababab is missing")]
        );
        assert!(found.notices.is_empty());
    }

    #[test]
    fn a_directory_the_host_failed_to_list_is_a_problem_on_its_document() {
        let (world, _) = world();
        let stray = DocumentId::from_bytes([0xab; 16]);
        (world.store).plant_unlisted(&stray, "Permission denied (os error 13)");
        assert_eq!(
            checked(&world).problems,
            [finding(
                "abababab",
                "its directory does not list: Permission denied (os error 13)"
            )]
        );
    }

    #[test]
    fn a_reference_to_a_document_of_another_kind_is_a_problem() {
        let (world, lantern) = world();
        let relay = fact(&world, &lantern, "relay-pin", "");
        let wrong = followup(
            &world,
            &[],
            "s",
            &format!("{}entry = \"{relay}\"\n", list("topics", &[&lantern])),
        );
        followup(
            &world,
            &[],
            "s",
            &format!("{}about = \"{relay}\"\n", list("topics", &[&lantern])),
        );
        let misfiled = fact(&world, &relay, "spare", "");
        let (problems, _) = found(&world.lookup(), None).unwrap();
        let on: Vec<&DocumentId> = problems.iter().map(|(id, _)| id).collect();
        assert_eq!(on, [&wrong, &misfiled]);
        assert_eq!(
            checked(&world).problems,
            [
                finding(wrong.short(), "entry: lantern/relay-pin is not an entry"),
                finding(misfiled.short(), "topic: lantern/relay-pin is not a topic"),
            ]
        );
    }

    #[test]
    fn an_ended_target_is_a_problem_only_for_a_reference_that_holds_it_open() {
        let (world, _) = world();
        let atlas = topic(&world, "atlas", ENDED);
        fact(&world, &atlas, "relay-pin", "");
        fact(&world, &atlas, "old-pin", ENDED_FACT);
        entry(&world, "2026-10-08", "lamp-driver", &[&atlas]);
        let held = followup(
            &world,
            &[],
            "s",
            &format!("{}touching = \"{atlas}\"\n", list("topics", &[&atlas])),
        );
        let found = checked(&world);
        assert_eq!(
            found.problems,
            [
                finding(held.short(), "topics: atlas is ended"),
                finding(held.short(), "touching: atlas is ended"),
                finding("atlas/relay-pin", "topic: atlas is ended"),
            ]
        );
        assert!(found.notices.is_empty());
    }

    #[test]
    fn a_fork_s_target_is_ended_only_when_every_head_of_it_is() {
        let (world, _, atlas) = world_with_atlas();
        fact(&world, &atlas, "relay-pin", "");
        let root = head(&world, &atlas);
        let ended = after(
            &[&root],
            &format!("{}{ENDED}", topic_fields("atlas", "")),
            "\n",
        );
        let live = after(&[&root], &topic_fields("atlas", ""), "live\n");
        world.store.put(&ended).unwrap();
        world.store.put(&live).unwrap();
        let found = checked(&world);
        assert_eq!(found.problems, []);
        assert_eq!(found.fork_count, 1);

        let last = after(
            &[&live],
            &format!("{}{ENDED}", topic_fields("atlas", "")),
            "\n",
        );
        world.store.put(&last).unwrap();
        let found = checked(&world);
        assert_eq!(
            found.problems,
            [finding("atlas/relay-pin", "topic: atlas is ended")]
        );
        assert_eq!(found.fork_count, 1);
    }

    #[test]
    fn a_head_that_does_not_read_as_a_record_is_a_problem_and_does_not_end_its_document() {
        let (world, _, atlas) = world_with_atlas();
        fact(&world, &atlas, "relay-pin", "");
        let root = head(&world, &atlas);
        let unread = after(&[&root], "name = \"atlas\"\n", "\n");
        let live = after(&[&root], &topic_fields("atlas", ""), "live\n");
        world.store.put(&unread).unwrap();
        world.store.put(&live).unwrap();
        let why = Record::read(&unread.envelope.kind, &unread.fields).unwrap_err();
        let unread = finding("atlas", &format!("{}: {why}", unread.id.short()));
        let found = checked(&world);
        assert_eq!(found.problems, core::slice::from_ref(&unread));
        assert_eq!(found.fork_count, 1);

        let ended = after(
            &[&live],
            &format!("{}{ENDED}", topic_fields("atlas", "")),
            "\n",
        );
        world.store.put(&ended).unwrap();
        assert_eq!(
            checked(&world).problems,
            [unread, finding("atlas/relay-pin", "topic: atlas is ended")]
        );
    }

    #[test]
    fn a_target_no_head_of_which_reads_as_a_record_does_not_read() {
        let (world, _) = world();
        let phone = DocumentId::from_bytes([0xab; 16]);
        let broken = first(&phone, "topic", "name = \"phone\"\n", "\n");
        world.store.put(&broken).unwrap();
        let why = Record::read(&broken.envelope.kind, &broken.fields).unwrap_err();
        let orphan = fact(&world, &phone, "relay-pin", "");
        linking(
            &world,
            "topic",
            &topic_fields("atlas", ""),
            &[("phone", Some(&phone))],
        );
        let found = checked(&world);
        assert_eq!(
            found.problems,
            [
                finding(orphan.short(), "topic: abababab does not read"),
                finding("abababab", &format!("{}: {why}", broken.id.short())),
            ]
        );
        assert_eq!(
            found.notices,
            [finding("atlas", "link phone: abababab does not read")]
        );
    }

    #[test]
    fn a_write_refuses_a_target_that_does_not_read_in_the_words_of_the_check() {
        let (world, _) = world();
        let deps = world.deps();
        let phone = DocumentId::from_bytes([0xab; 16]);
        let broken = first(&phone, "topic", "name = \"phone\"\n", "\n");
        world.store.put(&broken).unwrap();
        let orphan = fact(&world, &phone, "relay-pin", "");
        let what = "topic: abababab does not read";
        assert_eq!(checked(&world).problems[0], finding(orphan.short(), what));

        let new = draft::New::Fact {
            address: "lantern/spare",
            idea: false,
        };
        let spare = draft::new(&deps, &new).unwrap().document;
        let mut draft = world.drafts.read(&spare).unwrap().unwrap();
        draft.fields.insert("summary".to_owned(), Value::from("s"));
        draft
            .fields
            .insert("topic".to_owned(), Value::from(phone.as_str()));
        world.drafts.write(&draft).unwrap();
        let text = refused(save(&deps, spare.as_str()));
        assert!(text.ends_with(&format!(": {what}")), "{text}");
    }

    #[test]
    fn an_edge_only_an_ended_head_holds_closes_no_cycle() {
        let (world, lantern, atlas) = world_with_atlas();
        let deps = world.deps();
        let root = head(&world, &atlas);
        let ended = format!(
            "{}{}{ENDED}",
            topic_fields("atlas", ""),
            list("part_of", &[&lantern])
        );
        world.store.put(&after(&[&root], &ended, "\n")).unwrap();
        world
            .store
            .put(&after(&[&root], &topic_fields("atlas", ""), "live\n"))
            .unwrap();

        draft::checkout(&deps, "lantern").unwrap();
        let mut draft = world.drafts.read(&lantern).unwrap().unwrap();
        let part_of = Value::Array(vec![Value::from("atlas")]);
        draft.fields.insert("part_of".to_owned(), part_of);
        world.drafts.write(&draft).unwrap();
        save(&deps, "lantern").unwrap();

        let found = checked(&world);
        assert_eq!(found.problems, []);
        assert_eq!(found.fork_count, 1);
    }

    #[test]
    fn each_unended_head_of_a_fork_is_checked_on_its_own() {
        let (world, lantern) = world();
        let nowhere = DocumentId::from_bytes([0xab; 16]);
        let gone = DocumentId::from_bytes([0xcd; 16]);
        let relay = fact(&world, &lantern, "relay-pin", "");
        let root = head(&world, &relay);
        for (topic, rest) in [(&lantern, ""), (&nowhere, ""), (&gone, ENDED_FACT)] {
            let fields = format!("{}{rest}", fact_fields(topic, "relay-pin", "s", ""));
            world
                .store
                .put(&after(&[&root], &fields, topic.as_str()))
                .unwrap();
        }
        let found = checked(&world);
        assert_eq!(found.fork_count, 1);
        let whats: Vec<&str> = found.problems.iter().map(|f| f.what.as_str()).collect();
        assert_eq!(whats, ["topic: abababab is missing"]);
    }

    #[test]
    fn a_current_name_held_twice_in_one_scope_is_a_problem_on_each_holder() {
        let world = World::new();
        topic(&world, "desk", "");
        let (lantern, twin) = (
            DocumentId::from_bytes([0xab; 16]),
            DocumentId::from_bytes([0xcd; 16]),
        );
        for id in [&lantern, &twin] {
            let version = first(id, "topic", &topic_fields("lantern", ""), "\n");
            world.store.put(&version).unwrap();
        }
        let atlas = topic(&world, "atlas", "");
        topic(&world, "lantern", ENDED);
        topic(&world, "phone", "former_names = [\"atlas\"]\n");
        let stored = |byte: u8, kind: &str, fields: &str| {
            let id = DocumentId::from_bytes([byte; 16]);
            world.store.put(&first(&id, kind, fields, "\n")).unwrap();
            id
        };
        let relay = stored(0x11, "fact", &fact_fields(&lantern, "relay-pin", "s", ""));
        let spare = stored(0x22, "fact", &fact_fields(&lantern, "relay-pin", "s", ""));
        fact(&world, &lantern, "relay-pin", ENDED_FACT);
        fact(&world, &atlas, "relay-pin", "");
        fact(&world, &twin, "relay-pin", "");
        let desk = world.machine();
        let entry_fields = |date: &str| {
            format!(
                "name = \"lamp-driver\"\ndate = {date}\nmachine = \"{desk}\"\nsummary = \"s\"\n"
            )
        };
        let driver = stored(0x33, "entry", &entry_fields("2026-10-08"));
        let again = stored(0x44, "entry", &entry_fields("2026-10-08"));
        world.put("entry", &entry_fields("2026-10-07"), "\n");
        let held_by = |name: &str, other: &DocumentId| {
            format!("name: {name} is also held by {}", other.short())
        };

        let (problems, _) = found(&world.lookup(), None).unwrap();
        let expected: Reported = [
            (lantern.clone(), held_by("lantern", &twin)),
            (twin.clone(), held_by("lantern", &lantern)),
            (relay.clone(), held_by("relay-pin", &spare)),
            (spare.clone(), held_by("relay-pin", &relay)),
            (driver.clone(), held_by("lamp-driver", &again)),
            (again.clone(), held_by("lamp-driver", &driver)),
        ]
        .into();
        assert_eq!(problems, expected);
        assert_eq!(
            checked(&world).problems,
            [
                finding("2026-10-08-lamp-driver", &held_by("lamp-driver", &driver)),
                finding("2026-10-08-lamp-driver", &held_by("lamp-driver", &again)),
                finding("lantern", &held_by("lantern", &lantern)),
                finding("lantern", &held_by("lantern", &twin)),
                finding("lantern/relay-pin", &held_by("relay-pin", &relay)),
                finding("lantern/relay-pin", &held_by("relay-pin", &spare)),
            ]
        );
    }

    #[test]
    fn unended_topics_in_a_cycle_are_each_a_problem() {
        let (world, lantern, atlas) = world_with_atlas();
        let phone = topic(&world, "phone", &list("uses", &[&atlas]));
        topic(&world, "map", &list("part_of", &[&phone]));
        world.amend(
            &atlas,
            &format!(
                "{}{}",
                topic_fields("atlas", ""),
                list("part_of", &[&lantern])
            ),
            "\n",
        );
        assert_eq!(checked(&world).problems, []);

        world.amend(
            &lantern,
            &format!(
                "{}{}",
                topic_fields("lantern", ""),
                list("part_of", &[&phone])
            ),
            "\n",
        );
        assert_eq!(
            checked(&world).problems,
            [
                finding("atlas", "part_of: makes atlas part of itself"),
                finding("lantern", "part_of: makes lantern part of itself"),
                finding("phone", "uses: makes phone part of itself"),
            ]
        );
    }

    #[test]
    fn a_file_that_does_not_read_is_a_problem_and_a_newer_one_a_notice() {
        let (world, lantern) = world();
        let stray = DocumentId::from_bytes([0xab; 16]);
        let (damaged, torn, newer) = (version_id("damaged"), version_id("torn"), version_id("new"));
        world
            .store
            .plant_unreadable(&lantern, damaged.clone(), ReadError::Corrupt);
        world.store.plant_unreadable(
            &stray,
            torn.clone(),
            ReadError::Malformed("no header".to_owned()),
        );
        world
            .store
            .plant_unreadable(&lantern, newer.clone(), ReadError::Newer { format: 9 });
        let found = checked(&world);
        assert_eq!(
            found.problems,
            [
                finding("abababab", &format!("{}: no header", torn.short())),
                finding(
                    "lantern",
                    &format!("{}: {}", damaged.short(), ReadError::Corrupt)
                ),
            ]
        );
        assert_eq!(
            found.notices,
            [finding(
                "lantern",
                &format!("{}: written in format 9, a newer one", newer.short())
            )]
        );
    }

    #[test]
    fn a_file_the_host_failed_to_read_is_a_problem() {
        let (world, lantern) = world();
        let unopened = version_id("unopened");
        let denied = ReadError::Io("Permission denied (os error 13)".to_owned());
        (world.store).plant_unreadable(&lantern, unopened.clone(), denied.clone());
        let found = checked(&world);
        assert_eq!(
            found.problems,
            [finding(
                "lantern",
                &format!("{}: {denied}", unopened.short())
            )]
        );
        assert!(found.notices.is_empty());
    }

    #[test]
    fn a_stored_body_with_a_bracket_after_a_character_of_several_bytes_is_checked() {
        let (world, lantern) = world();
        world.put(
            "fact",
            &fact_fields(&lantern, "relay-pin", "Реле [[тема[черновик]]", ""),
            "См. [[тема[черновик]] и [[é[x]].\n",
        );
        let found = checked(&world);
        assert_eq!(found.problems, []);
        assert_eq!(found.notices, []);
    }

    #[test]
    fn a_link_to_an_ended_document_or_to_nothing_is_a_notice_except_from_an_entry() {
        let (world, lantern) = world();
        let nowhere = DocumentId::from_bytes([0xab; 16]);
        let old = fact(&world, &lantern, "old-pin", ENDED_FACT);
        let relay = fact(&world, &lantern, "relay-pin", "");
        let links = [
            ("lantern/old-pin", Some(&old)),
            ("lantern/relay-pin", Some(&relay)),
            ("lantern/spare", Some(&nowhere)),
            ("unknown", None),
        ];
        linking(&world, "topic", &topic_fields("atlas", ""), &links);
        linking(
            &world,
            "entry",
            &format!(
                "name = \"lamp-driver\"\ndate = 2026-10-08\nmachine = \"{}\"\nsummary = \"s\"\n",
                world.machine()
            ),
            &links,
        );
        linking(
            &world,
            "topic",
            &format!("{}{ENDED}", topic_fields("phone", "")),
            &links,
        );
        let found = checked(&world);
        assert_eq!(found.problems, []);
        assert_eq!(
            found.notices,
            [
                finding("atlas", "link lantern/old-pin: lantern/old-pin is ended"),
                finding("atlas", "link lantern/spare: resolves to nothing"),
                finding("atlas", "link unknown: resolves to nothing"),
            ]
        );

        let world = World::new();
        let desk = topic(&world, "desk", "");
        let lantern = topic(&world, "lantern", ENDED);
        let noted = linking(
            &world,
            "followup",
            &format!(
                "created = 2026-09-04\n{}summary = \"s\"\n",
                list("topics", &[&desk])
            ),
            &[("lantern", Some(&lantern))],
        );
        linking(
            &world,
            "fact",
            &fact_fields(&lantern, "relay-pin", "s", ""),
            &[("lantern", Some(&lantern))],
        );
        let found = checked(&world);
        assert_eq!(
            found.notices,
            [
                finding(noted.short(), "link lantern: lantern is ended"),
                finding("lantern/relay-pin", "link lantern: lantern is ended"),
            ]
        );
        assert_eq!(
            found.problems,
            [finding("lantern/relay-pin", "topic: lantern is ended")]
        );
    }

    fn forward(world: &World) -> DocumentId {
        let deps = world.deps();
        let new = draft::New::Topic { name: "phone" };
        let phone = draft::new(&deps, &new).unwrap().document;
        let mut draft = world.drafts.read(&phone).unwrap().unwrap();
        draft.fields.insert("summary".to_owned(), Value::from("s"));
        "See [[lantern/relay-pin]] and [[atlas]].\n".clone_into(&mut draft.body);
        world.drafts.write(&draft).unwrap();
        save(&deps, phone.as_str()).unwrap();
        phone
    }

    fn shown_links(world: &World, address: &str) -> Vec<Linked> {
        match show(&world.deps().read(), address).unwrap() {
            Shown::Document(mut document) => document.heads.remove(0).links,
            Shown::Version(_) => panic!("expected a document"),
        }
    }

    fn linked(text: &str, target: Option<(&DocumentId, &str)>) -> Linked {
        Linked {
            text: text.to_owned(),
            target: target.map(|(document, label)| to(document, label)),
        }
    }

    #[test]
    fn a_link_saved_before_its_target_exists_resolves_once_the_target_does() {
        let (world, lantern) = world();
        let phone = forward(&world);
        assert_eq!(
            shown_links(&world, "phone"),
            [linked("atlas", None), linked("lantern/relay-pin", None)]
        );
        assert_eq!(
            checked(&world).notices,
            [
                finding("phone", "link atlas: resolves to nothing"),
                finding("phone", "link lantern/relay-pin: resolves to nothing"),
            ]
        );

        let relay = fact(&world, &lantern, "relay-pin", "");
        let atlas = topic(&world, "atlas", "");
        assert_eq!(
            shown_links(&world, "phone"),
            [
                linked("atlas", Some((&atlas, "atlas"))),
                linked("lantern/relay-pin", Some((&relay, "lantern/relay-pin"))),
            ]
        );
        assert_eq!(checked(&world), Check::default());
        let stored = head(&world, &phone).links.0.clone();
        assert_eq!(stored.len(), 2);
        assert!(stored.values().all(Option::is_none), "{stored:?}");
    }

    #[test]
    fn a_link_resolved_when_saved_keeps_its_document_whatever_takes_its_name_since() {
        let (world, lantern, atlas) = world_with_atlas();
        let deps = world.deps();
        draft::checkout(&deps, "lantern").unwrap();
        let mut draft = world.drafts.read(&lantern).unwrap().unwrap();
        "See [[atlas]].\n".clone_into(&mut draft.body);
        world.drafts.write(&draft).unwrap();
        save(&deps, "lantern").unwrap();

        world.amend(&atlas, &topic_fields("map", ""), "\n");
        let taker = topic(&world, "atlas", "");
        assert_ne!(taker, atlas);
        assert_eq!(
            shown_links(&world, "lantern"),
            [linked("atlas", Some((&atlas, "map")))]
        );
        assert_eq!(checked(&world), Check::default());
    }

    #[test]
    fn a_link_several_documents_answer_to_stays_unresolved() {
        let (world, _) = world();
        forward(&world);
        topic(&world, "atlas", "");
        topic(&world, "atlas", "");
        assert_eq!(shown_links(&world, "phone")[0], linked("atlas", None));
        let nothing = finding("phone", "link atlas: resolves to nothing");
        assert!(checked(&world).notices.contains(&nothing));
    }

    #[test]
    fn a_link_resolved_when_read_to_an_ended_document_is_a_notice() {
        let (world, lantern) = world();
        forward(&world);
        fact(&world, &lantern, "relay-pin", "");
        let atlas = topic(&world, "atlas", ENDED);
        assert_eq!(
            shown_links(&world, "phone")[0],
            Linked {
                text: "atlas".to_owned(),
                target: Some(to_ended(&atlas, "atlas", "retired")),
            }
        );
        let found = checked(&world);
        assert_eq!(found.problems, []);
        assert_eq!(
            found.notices,
            [finding("phone", "link atlas: atlas is ended")]
        );
    }

    fn link_scans(holders: usize) -> usize {
        let (world, lantern) = world();
        fact(&world, &lantern, "relay-pin", "");
        for index in 0..holders {
            linking(
                &world,
                "topic",
                &topic_fields(&format!("part-{index}"), ""),
                &[
                    ("atlas", None),
                    ("lantern/relay-pin", None),
                    ("lantern/spare", None),
                    ("0f3a91c0", None),
                ],
            );
        }
        let world = world.counted();
        let deps = world.deps();
        let found = check(&deps.read()).unwrap();
        assert_eq!(found.problems, []);
        assert_eq!(found.notices.len(), 3 * holders, "{:?}", found.notices);
        world.store.scans() - (KindOf::ALL.len() + 3)
    }

    #[test]
    fn check_scans_for_an_unresolved_link_once_however_many_documents_hold_its_text() {
        assert_eq!(link_scans(0), 0);
        assert_eq!(link_scans(1), 9);
        assert_eq!(link_scans(25), 9);
    }

    #[test]
    fn findings_come_by_label_then_text() {
        let (world, _) = world();
        let nowhere = DocumentId::from_bytes([0xab; 16]);
        let gone = DocumentId::from_bytes([0xcd; 16]);
        topic(&world, "phone", &list("uses", &[&nowhere]));
        topic(
            &world,
            "atlas",
            &format!(
                "{}{}",
                list("part_of", &[&gone]),
                list("uses", &[&nowhere, &gone])
            ),
        );
        assert_eq!(
            checked(&world).problems,
            [
                finding("atlas", "part_of: cdcdcdcd is missing"),
                finding("atlas", "uses: abababab is missing"),
                finding("atlas", "uses: cdcdcdcd is missing"),
                finding("phone", "uses: abababab is missing"),
            ]
        );
    }

    #[test]
    fn a_reference_to_a_document_none_of_whose_files_read_is_not_called_missing() {
        let (world, _) = world();
        let unlisted = DocumentId::from_bytes([0xab; 16]);
        let torn = DocumentId::from_bytes([0xcd; 16]);
        (world.store).plant_unlisted(&unlisted, "Permission denied (os error 13)");
        (world.store).plant_unreadable(&torn, version_id("torn"), ReadError::Corrupt);
        topic(&world, "phone", &list("uses", &[&unlisted, &torn]));
        let problems = checked(&world).problems;
        for said in [
            "uses: abababab does not read",
            "uses: cdcdcdcd does not read",
        ] {
            assert!(problems.contains(&finding("phone", said)), "{problems:?}");
        }
    }

    #[test]
    fn the_store_is_scanned_once_per_kind_and_once_for_what_does_not_read() {
        let (world, lantern, atlas) = world_with_atlas();
        let nowhere = DocumentId::from_bytes([0xab; 16]);
        let gone = DocumentId::from_bytes([0xcd; 16]);
        for name in ["relay-pin", "lamp-pin", "spare"] {
            fact(&world, &lantern, name, "");
            fact(&world, &atlas, name, "");
        }
        fact(&world, &nowhere, "relay-pin", "");
        fact(&world, &nowhere, "lamp-pin", "");
        entry(&world, "2026-10-08", "lamp-driver", &[&lantern, &gone]);
        followup(&world, &[], "s", &list("topics", &[&atlas, &nowhere]));
        world.put(
            "claim",
            &claim_fields(&world.machine(), &lantern, "/work/lantern"),
            "\n",
        );
        linking(
            &world,
            "topic",
            &topic_fields("phone", ""),
            &[("lantern", Some(&lantern)), ("gone", Some(&gone))],
        );
        world
            .store
            .plant_unreadable(&lantern, version_id("damaged"), ReadError::Corrupt);
        let world = world.counted();
        let deps = world.deps();
        let found = check(&deps.read()).unwrap();
        assert_eq!(found.problems.len(), 5, "{:?}", found.problems);
        assert_eq!(found.notices.len(), 1, "{:?}", found.notices);
        assert_eq!(world.store.kinds.get(), KindOf::ALL.len());
        assert_eq!(world.store.kind_lists.get(), 1);
        assert_eq!(world.store.holdings.get(), 0);
        assert_eq!(world.store.unreadables.get(), 1);
        assert_eq!(world.store.forks.get(), 1);
        assert_eq!(world.store.scans(), KindOf::ALL.len() + 3);
        assert_eq!(world.store.headers.get(), 2);
    }

    #[test]
    fn a_claim_of_this_machine_stored_in_a_form_this_host_would_fold_is_a_notice() {
        let (mut world, lantern) = world();
        let desk = world.machine();
        let phone = topic(&world, "phone", "");
        let claim = |machine: &DocumentId, directory: &str, rest: &str| {
            let fields = format!(
                "machine = \"{machine}\"\ntopic = \"{lantern}\"\ndirectory = \"{directory}\"\n{rest}"
            );
            world.put("claim", &fields, "\n")
        };
        claim(&desk, "/home/desk/lantern", "");
        claim(&phone, "/home/desk/lantern", "");
        claim(
            &desk,
            "/home/desk/atlas",
            "ended = \"removed\"\nended_on = 2026-10-09\nnote = \"n\"\n",
        );
        claim(&desk, "~/lantern", "");
        claim(&desk, "/srv/lantern", "");
        claim(&desk, "/home/desktop/lantern", "");
        assert_eq!(checked(&world), Check::default());

        world.host.set_home(Some("/home/desk".to_owned()));
        let found = checked(&world);
        assert_eq!(found.problems, []);
        assert_eq!(
            found.notices,
            [finding(
                "lantern at /home/desk/lantern",
                "directory: /home/desk/lantern is under this machine's home; \
                 end this claim and claim ~/lantern"
            )]
        );

        world.host.set_home(Some("/home/link".to_owned()));
        assert_eq!(checked(&world), Check::default());
        world.host.link("/home/link", "/home/desk");
        assert_eq!(checked(&world), found);

        world.host.set_machine(None);
        assert_eq!(checked(&world), Check::default());
    }

    #[test]
    fn a_kind_this_worklog_does_not_know_is_a_notice_counting_its_documents() {
        let (world, _) = world();
        world.put("sketch", "name = \"one\"\n", "\n");
        world.put("sketch", "name = \"two\"\n", "\n");
        world.put("blueprint", "name = \"one\"\n", "\n");
        let unknown = |counted: &str| format!("{counted} of a kind this worklog does not know");
        let world = world.counted();
        let deps = world.deps();
        let found = check(&deps.read()).unwrap();
        assert_eq!(found.problems, []);
        assert_eq!(
            found.notices,
            [
                finding("blueprint", &unknown("1 document")),
                finding("sketch", &unknown("2 documents")),
            ]
        );
        assert_eq!(found.fork_count, 0);
        assert_eq!(world.store.kind_lists.get(), 1);
        assert_eq!(world.store.kinds.get(), KindOf::ALL.len() + 2);
    }

    #[test]
    fn a_document_of_a_kind_this_worklog_does_not_know_is_checked_in_its_files_alone() {
        let (world, _) = world();
        let sketch = world.put("sketch", "name = \"one\"\n", "\n");
        let damaged = version_id("damaged");
        world
            .store
            .plant_unreadable(&sketch, damaged.clone(), ReadError::Corrupt);
        let found = checked(&world);
        assert_eq!(
            found.problems,
            [finding(
                sketch.short(),
                &format!("{}: {}", damaged.short(), ReadError::Corrupt)
            )]
        );
        assert_eq!(
            found.notices,
            [finding(
                "sketch",
                "1 document of a kind this worklog does not know"
            )]
        );
    }

    #[test]
    fn resolving_a_forked_claim_stores_one_head_and_the_fork_is_no_longer_counted() {
        let (world, lantern) = world();
        let deps = world.deps();
        let fields = claim_fields(&world.machine(), &lantern, "/work/lantern");
        let claim = world.put("claim", &fields, "\n");
        fork(&world, &claim, &fields);
        let before = checked(&world);
        assert_eq!(before.fork_count, 1);
        assert_eq!(before.problems, []);

        forks::resolve(&deps, claim.as_str()).unwrap();
        let written = save(&deps, claim.as_str()).unwrap();
        let document = world.store.headers(&claim).unwrap();
        assert_eq!(document.heads().len(), 1);
        assert_eq!(document.heads()[0].id, written.version);
        assert_eq!(checked(&world), Check::default());
    }

    #[test]
    fn a_cycle_two_machines_made_is_reported_and_a_member_of_it_is_not_reopened() {
        let (world, lantern) = world();
        let deps = world.deps();
        let atlas = topic(&world, "atlas", &list("part_of", &[&lantern]));
        world.amend(
            &lantern,
            &format!(
                "{}{}",
                topic_fields("lantern", ""),
                list("part_of", &[&atlas])
            ),
            "\n",
        );
        assert_eq!(
            checked(&world).problems,
            [
                finding("atlas", "part_of: makes atlas part of itself"),
                finding("lantern", "part_of: makes lantern part of itself"),
            ]
        );

        world.amend(
            &atlas,
            &format!(
                "{}{}{ENDED}",
                topic_fields("atlas", ""),
                list("part_of", &[&lantern])
            ),
            "\n",
        );
        assert_eq!(
            checked(&world).problems,
            [finding("lantern", "part_of: atlas is ended")]
        );
        let text = refused(amend::reopen(&deps, "atlas"));
        assert!(
            text.contains("atlas: part_of: would make atlas part of itself"),
            "{text}"
        );
    }

    #[test]
    fn an_open_proposal_about_an_ended_document_is_a_notice() {
        let (world, lantern) = world();
        let gone = fact(&world, &lantern, "relay", ENDED_FACT);
        let live = fact(&world, &lantern, "fuse", "");
        let moot = proposal(
            &world,
            &[&lantern],
            "End the relay fact",
            &format!("about = \"{gone}\"\n"),
        );
        proposal(
            &world,
            &[&lantern],
            "Confirm the fuse fact",
            &format!("about = \"{live}\"\n"),
        );
        proposal(
            &world,
            &[&lantern],
            "Reword the relay fact",
            &format!("about = \"{gone}\"\n{REJECTED}"),
        );
        let found = check(&world.deps().read()).unwrap();
        assert_eq!(found.problems, []);
        let notices: Vec<_> = (found.notices.iter())
            .map(|notice| (notice.document.clone(), notice.what.as_str()))
            .collect();
        assert_eq!(notices, [(Some(moot), "about: lantern/relay is ended")]);
    }
}

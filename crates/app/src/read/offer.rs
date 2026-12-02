//! What a shell offers for an argument that takes a document.

use alloc::borrow::ToOwned;
use alloc::collections::BTreeSet;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cmp::Reverse;

use crate::heads::{ended_for, kind_of, row_head};
use crate::index::Topics;
use crate::lookup::{Lookup, Names, write_gate};
use crate::machines::machine_topics;
use crate::rows::{Shown, row_at, urgency};
use crate::{Failure, ReadDeps};
use worklog_domain::document::Document;
use worklog_domain::id::DocumentId;
use worklog_schema::{Content, Date, KindOf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    Live,
    /// Live, and passing `write_gate`.
    Writable,
    /// Ended, and passing `write_gate`.
    Reopenable,
    /// Live, or ended and of these kinds, with a head that reads.
    LiveOrEnded(&'static [KindOf]),
    /// Ended or not, and with a head that reads or with none.
    Forked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offered {
    pub document: DocumentId,
    /// The label, or the short id where the label finds another document, several or none,
    /// or the whole id where the short id does too.
    pub address: String,
    /// Empty for a claim and for a document no head of which reads.
    pub summary: String,
    pub ended: bool,
}

/// The documents of `kinds` that are as `wanted`, each with an address its command resolves
/// to it and to no other document. The live ones come kind by kind in the order of `kinds`,
/// each kind as its listing orders it, then the ended by label; the forked by label.
pub fn offered(deps: &ReadDeps, kinds: &[KindOf], wanted: Wanted) -> Result<Vec<Offered>, Failure> {
    offered_from(deps, &Lookup::new(deps.store), kinds, wanted)
}

/// The live topics a stored version carries as its machine, ordered as `offered` orders
/// topics. Reads every version of the store.
pub fn machines(deps: &ReadDeps) -> Result<Vec<Offered>, Failure> {
    let lookup = Lookup::new(deps.store);
    let machines = machine_topics(&lookup)?;
    let mut topics = offered_from(deps, &lookup, &[KindOf::Topic], Wanted::Live)?;
    topics.retain(|topic| machines.contains(&topic.document));
    Ok(topics)
}

fn offered_from(
    deps: &ReadDeps,
    lookup: &Lookup,
    kinds: &[KindOf],
    wanted: Wanted,
) -> Result<Vec<Offered>, Failure> {
    let topics = Topics::load(lookup)?;
    let names = Names::of(lookup);
    let today = deps.today()?;
    let drafted = match wanted {
        Wanted::Writable | Wanted::Reopenable => deps.drafts.documents()?,
        Wanted::Live | Wanted::LiveOrEnded(_) | Wanted::Forked => BTreeSet::new(),
    };
    let mut found = Vec::new();
    for (at, document) in gathered(lookup, kinds, wanted)? {
        let head = row_head(&document);
        let reads = head.is_some();
        let ended = (head.as_ref()).is_some_and(|(_, record)| ended_for(record).is_some());
        let writable = || write_gate(&document, drafted.contains(document.id()), "").is_ok();
        let kept = match wanted {
            Wanted::Live => reads && !ended,
            Wanted::Writable => reads && !ended && writable(),
            Wanted::Reopenable => ended && writable(),
            Wanted::LiveOrEnded(ended_kinds) => {
                reads && (!ended || ended_kinds.contains(&kinds[at]))
            }
            Wanted::Forked => true,
        };
        if !kept {
            continue;
        }
        let shown = head.map(|head| row_at(&topics, &document, head));
        let id = document.id();
        let (label, summary) = match &shown {
            Some(shown) => (shown.row.label.as_str(), shown.row.summary.as_str()),
            None => (id.short(), ""),
        };
        let by_kind = wanted != Wanted::Forked;
        let place = match &shown {
            Some(shown) if by_kind && !ended => (false, at, listed(shown, today)),
            _ => (by_kind && ended, 0, (0, None, None, label.to_owned())),
        };
        let offered = Offered {
            document: id.clone(),
            address: names.address(id, label)?,
            summary: summary.to_owned(),
            ended,
        };
        found.push((place, offered));
    }
    found.sort_by(|(a, one), (b, other)| (a, &one.document).cmp(&(b, &other.document)));
    Ok(found.into_iter().map(|(_, offered)| offered).collect())
}

fn gathered(
    lookup: &Lookup,
    kinds: &[KindOf],
    wanted: Wanted,
) -> Result<Vec<(usize, Rc<Document>)>, Failure> {
    let place = |document: &Document| {
        let kind = kind_of(document)?;
        kinds.iter().position(|wanted| *wanted == kind)
    };
    let mut gathered = Vec::new();
    if wanted == Wanted::Forked {
        for document in lookup.forks()? {
            gathered.extend(place(&document).map(|at| (at, document)));
        }
    } else {
        for (at, kind) in kinds.iter().enumerate() {
            let documents = lookup.of_kind(*kind)?;
            gathered.extend(documents.into_iter().map(|document| (at, document)));
        }
    }
    Ok(gathered)
}

type Place = (u8, Option<Date>, Option<Reverse<Date>>, String);

fn listed(shown: &Shown, today: Date) -> Place {
    let label = shown.row.label.clone();
    match &shown.record.content {
        Content::Fact(fact) => (u8::from(fact.idea), None, None, label),
        Content::Entry(entry) => (0, None, Some(Reverse(entry.date)), label),
        Content::Followup(followup) => {
            let (rank, on) = urgency(followup.trigger.as_ref(), today);
            (rank, on, None, label)
        }
        Content::Topic(_) | Content::Proposal(_) | Content::Claim(_) => (0, None, None, label),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{
        DONE, ENDED, ENDED_FACT, REMOVED, World, claim_fields, entry, fact, fact_fields, followup,
        fork, found, head, topic, world, written_at,
    };
    use alloc::format;
    use alloc::string::ToString;
    use alloc::vec;
    use worklog_domain::id::VersionId;
    use worklog_domain::ports::Store;
    use worklog_domain::testing::first;
    use worklog_domain::version::ReadError;
    use worklog_schema::address::Found;

    const NAMED: [KindOf; 4] = [KindOf::Topic, KindOf::Fact, KindOf::Entry, KindOf::Followup];

    fn addressed(world: &World, kinds: &[KindOf], wanted: Wanted) -> Vec<(DocumentId, String)> {
        let offered = offered(&world.deps().read(), kinds, wanted).unwrap();
        let mut rows: Vec<(DocumentId, String)> = (offered.into_iter())
            .map(|offered| (offered.document, offered.address))
            .collect();
        for (id, address) in &rows {
            assert_eq!(found(world, address), Found::One(id.clone()), "{address}");
        }
        rows.sort();
        rows
    }

    fn sorted(mut rows: Vec<(DocumentId, String)>) -> Vec<(DocumentId, String)> {
        rows.sort();
        rows
    }

    fn by_name(id: &DocumentId, name: &str) -> (DocumentId, String) {
        (id.clone(), name.to_owned())
    }

    fn by_id(id: &DocumentId) -> (DocumentId, String) {
        (id.clone(), id.short().to_owned())
    }

    fn whole(id: &DocumentId) -> (DocumentId, String) {
        (id.clone(), id.to_string())
    }

    #[test]
    fn an_ended_document_is_offered_by_its_name_or_by_its_id_where_the_name_finds_another() {
        let (world, lantern) = world();
        let fuse = fact(&world, &lantern, "fuse", ENDED_FACT);
        fact(&world, &lantern, "relay", "");
        let phone = topic(&world, "phone", ENDED);
        let case = fact(&world, &phone, "case", ENDED_FACT);
        let ordered = followup(&world, &[&lantern], "Order a fuse", DONE);
        followup(&world, &[&lantern], "Check the driver", "");
        let machine = world.machine();
        let ended_claim = format!("{}{REMOVED}", claim_fields(&machine, &lantern, ""));
        world.put("claim", &ended_claim, "\n");
        let ended = |world: &World| addressed(world, &NAMED, Wanted::Reopenable);

        let named = vec![
            by_id(&ordered),
            by_name(&fuse, "lantern/fuse"),
            by_name(&phone, "phone"),
            by_name(&case, "phone/case"),
        ];
        assert_eq!(ended(&world), sorted(named));
        let listed = offered(&world.deps().read(), &NAMED, Wanted::Reopenable).unwrap();
        let addresses: Vec<&str> = (listed.iter().map(|ended| ended.address.as_str())).collect();
        assert_eq!(addresses[1..], ["lantern/fuse", "phone", "phone/case"]);
        assert_eq!(listed[0].summary, "Order a fuse");

        let taken = topic(&world, "phone", "");
        fact(&world, &lantern, "fuse", "");
        assert_eq!(found(&world, "phone"), Found::One(taken));
        let by_ids = vec![by_id(&ordered), by_id(&fuse), by_id(&phone), by_id(&case)];
        assert_eq!(ended(&world), sorted(by_ids));

        let twice = [topic(&world, "torch", ENDED), topic(&world, "torch", ENDED)];
        let torches: Vec<_> = (ended(&world).into_iter())
            .filter(|(id, _)| twice.contains(id))
            .collect();
        assert_eq!(torches, sorted(twice.iter().map(by_id).collect()));
    }

    #[test]
    fn a_live_document_is_offered_by_its_id_where_its_name_is_held_by_another_too() {
        let (world, lantern) = world();
        let torches = [topic(&world, "torch", ""), topic(&world, "torch", "")];
        let wired = [
            entry(&world, "2026-10-08", "wiring", &[&lantern]),
            entry(&world, "2026-10-08", "wiring", &[&lantern]),
        ];
        let casing = entry(&world, "2026-10-07", "wiring", &[&lantern]);
        let relay = fact(&world, &lantern, "relay", "");
        let lit = fact(&world, &torches[0], "wick", "");
        let renamed = topic(&world, "lamp", "former_names = [\"lantern\"]\n");
        fact(&world, &lantern, "fuse", ENDED_FACT);
        let fuse = fact(&world, &lantern, "fuse", "");

        let mut live = vec![
            by_name(&world.machine(), "desk"),
            by_name(&lantern, "lantern"),
            by_name(&renamed, "lamp"),
            by_name(&casing, "2026-10-07-wiring"),
            by_name(&relay, "lantern/relay"),
            by_name(&fuse, "lantern/fuse"),
            by_id(&lit),
        ];
        live.extend(torches.iter().chain(&wired).map(by_id));
        assert_eq!(addressed(&world, &NAMED, Wanted::Live), sorted(live));
    }

    #[test]
    fn a_document_whose_short_id_is_a_topic_s_name_or_starts_another_id_is_offered_whole() {
        let (world, lantern) = world();
        let stored = |bytes: [u8; 16]| {
            let id = DocumentId::from_bytes(bytes);
            let fields =
                format!("created = 2026-09-04\ntopics = [\"{lantern}\"]\nsummary = \"s\"\n");
            world
                .store
                .put(&first(&id, "followup", &fields, "\n"))
                .unwrap();
            id
        };
        let named_alike = stored([0xab; 16]);
        let topic = topic(&world, "abababab", "");
        let mut twin = [0xcd; 16];
        let first_twin = stored(twin);
        twin[15] = 0x01;
        let second_twin = stored(twin);
        let alone = stored([0xef; 16]);

        let followups = addressed(&world, &[KindOf::Followup], Wanted::Live);
        let expected = vec![
            whole(&named_alike),
            whole(&first_twin),
            whole(&second_twin),
            by_id(&alone),
        ];
        assert_eq!(followups, sorted(expected));
        let topics = addressed(&world, &[KindOf::Topic], Wanted::Live);
        assert!(topics.contains(&by_name(&topic, "abababab")), "{topics:?}");
    }

    #[test]
    fn a_forked_document_is_offered_by_an_address_that_finds_it_whoever_shares_its_name() {
        let (world, lantern) = world();
        assert_eq!(addressed(&world, &KindOf::ALL, Wanted::Forked), []);
        let relay = fact(&world, &lantern, "relay", "");
        let fuse = fact(&world, &lantern, "fuse", "");
        for id in [&relay, &fuse] {
            let name = if *id == relay { "relay" } else { "fuse" };
            fork(&world, id, &fact_fields(&lantern, name, "Pin four", ""));
        }
        let shared = fact(&world, &lantern, "relay", "");
        let open = followup(&world, &[&lantern], "Check the driver", "");
        let checked = format!(
            "created = 2026-09-04\ntopics = [\"{lantern}\"]\nsummary = \"Check the driver\"\n"
        );
        fork(&world, &open, &checked);
        let machine = world.machine();
        let placed = claim_fields(&machine, &lantern, "~/projects/lantern");
        let claim = world.put("claim", &placed, "\n");
        fork(&world, &claim, &placed);
        let unread = topic(&world, "atlas", "");
        fork(&world, &unread, "name = 4\n");

        let forked = vec![
            by_id(&relay),
            by_name(&fuse, "lantern/fuse"),
            by_id(&open),
            by_id(&claim),
            by_id(&unread),
        ];
        assert_eq!(
            addressed(&world, &KindOf::ALL, Wanted::Forked),
            sorted(forked)
        );
        let listed = offered(&world.deps().read(), &KindOf::ALL, Wanted::Forked).unwrap();
        let summary = |id: &DocumentId| {
            let of = listed.iter().find(|offered| offered.document == *id);
            of.expect("a forked document").summary.as_str()
        };
        assert_eq!(
            [
                summary(&fuse),
                summary(&open),
                summary(&claim),
                summary(&unread)
            ],
            ["Pin four", "Check the driver", "", ""]
        );
        let live = addressed(&world, &[KindOf::Fact], Wanted::Live);
        assert_eq!(
            live,
            sorted(vec![
                by_id(&relay),
                by_id(&shared),
                by_name(&fuse, "lantern/fuse")
            ])
        );
    }

    #[test]
    fn a_document_refusing_a_write_is_offered_live_but_neither_writable_nor_ended() {
        let (world, lantern) = world();
        let relay = fact(&world, &lantern, "relay", "");
        fork(
            &world,
            &relay,
            &fact_fields(&lantern, "relay", "Pin four", ""),
        );
        let fuse = fact(&world, &lantern, "fuse", ENDED_FACT);
        fork(
            &world,
            &fuse,
            &fact_fields(&lantern, "fuse", "Pin four", ENDED_FACT),
        );
        let wick = fact(&world, &lantern, "wick", "");
        crate::draft::checkout(&world.deps(), "lantern/wick").unwrap();
        let case = fact(&world, &lantern, "case", "");
        (world.store).plant_unreadable(&case, VersionId::of(b"damaged"), ReadError::Corrupt);
        let cord = fact(&world, &lantern, "cord", ENDED_FACT);
        let dimmer = fact(&world, &lantern, "dimmer", "");
        let facts = |wanted: Wanted| addressed(&world, &[KindOf::Fact], wanted);

        let live = vec![
            by_name(&relay, "lantern/relay"),
            by_name(&wick, "lantern/wick"),
            by_name(&case, "lantern/case"),
            by_name(&dimmer, "lantern/dimmer"),
        ];
        assert_eq!(facts(Wanted::Live), sorted(live));
        assert_eq!(
            facts(Wanted::Writable),
            [by_name(&dimmer, "lantern/dimmer")]
        );
        assert_eq!(facts(Wanted::Reopenable), [by_name(&cord, "lantern/cord")]);
    }

    #[test]
    fn live_or_ended_offers_the_live_as_listed_then_the_ended_by_label_each_marked() {
        let (world, lantern) = world();
        fact(&world, &lantern, "relay", "");
        fact(&world, &lantern, "shade", ENDED_FACT);
        fact(&world, &lantern, "fuse", ENDED_FACT);
        fact(&world, &lantern, "dimmer", "idea = true\n");
        crate::draft::checkout(&world.deps(), "lantern/relay").unwrap();
        let unread = fact(&world, &lantern, "case", ENDED_FACT);
        fork(&world, &unread, "name = 4\n");

        let rows = |ended_kinds: &'static [KindOf]| -> Vec<(String, bool)> {
            let wanted = Wanted::LiveOrEnded(ended_kinds);
            let listed = offered(&world.deps().read(), &[KindOf::Fact], wanted).unwrap();
            (listed.into_iter())
                .map(|offered| (offered.address, offered.ended))
                .collect()
        };
        let owned = |(address, ended): (&str, bool)| (address.to_owned(), ended);
        let live = [("lantern/relay", false), ("lantern/dimmer", false)].map(owned);
        let ended = [("lantern/fuse", true), ("lantern/shade", true)].map(owned);
        assert_eq!(rows(&[KindOf::Fact]), [&live[..], &ended].concat());
        assert_eq!(rows(&[KindOf::Topic]), live);
    }

    #[test]
    fn the_machines_offered_are_the_live_topics_a_version_was_written_on() {
        let (world, lantern) = world();
        let phone = topic(&world, "phone", "");
        topic(&world, "atlas", "");
        let retired = topic(&world, "case", ENDED);
        let relay = fact(&world, &lantern, "relay", "");
        let root = head(&world, &relay);
        let fields = toml::to_string(&root.fields).unwrap();
        for (at, machine) in [(19, &phone), (20, &retired), (21, &relay)] {
            let stamp = format!("2026-10-09T{at}:00:00+01:00");
            written_at(&world, &root, &fields, &stamp, "\n", Some(machine));
        }

        let offered = machines(&world.deps().read()).unwrap();
        let rows: Vec<(&str, &str)> = (offered.iter())
            .map(|machine| (machine.address.as_str(), machine.summary.as_str()))
            .collect();
        assert_eq!(rows, [("desk", "s"), ("phone", "s")]);
    }

    #[test]
    fn the_live_come_kind_by_kind_each_as_its_listing_orders_it() {
        let (world, lantern) = world();
        fact(&world, &lantern, "relay", "");
        fact(&world, &lantern, "dimmer", "idea = true\n");
        fact(&world, &lantern, "cord", "idea = true\n");
        fact(&world, &lantern, "fuse", "");
        entry(&world, "2026-10-07", "casing", &[&lantern]);
        entry(&world, "2026-10-08", "wiring", &[&lantern]);
        entry(&world, "2026-10-08", "soldering", &[&lantern]);
        let bare = followup(&world, &[&lantern], "s", "");
        let touching = followup(
            &world,
            &[&lantern],
            "s",
            &format!("touching = \"{lantern}\"\n"),
        );
        let later = followup(
            &world,
            &[&lantern],
            "s",
            "look_again = 2026-10-10\nwhy = \"w\"\n",
        );
        let due = followup(
            &world,
            &[&lantern],
            "s",
            "look_again = 2026-10-01\nwhy = \"w\"\n",
        );
        let kinds = [KindOf::Entry, KindOf::Followup, KindOf::Fact, KindOf::Topic];
        let listed = offered(&world.deps().read(), &kinds, Wanted::Live).unwrap();
        let addresses: Vec<&str> =
            (listed.iter().map(|offered| offered.address.as_str())).collect();
        assert_eq!(
            addresses,
            [
                "2026-10-08-soldering",
                "2026-10-08-wiring",
                "2026-10-07-casing",
                due.short(),
                later.short(),
                touching.short(),
                bare.short(),
                "lantern/fuse",
                "lantern/relay",
                "lantern/cord",
                "lantern/dimmer",
                "desk",
                "lantern",
            ]
        );
    }

    fn scans_for(ended: usize, wanted: Wanted) -> usize {
        let (world, lantern) = world();
        for _ in 0..ended {
            followup(&world, &[&lantern], "s", DONE);
        }
        let world = world.counted();
        let offered = offered(&world.deps().read(), &NAMED, wanted).unwrap();
        assert_eq!(
            offered.iter().filter(|offered| offered.ended).count(),
            ended
        );
        let store = &world.store;
        assert_eq!(
            (store.holdings.get(), store.headers.get(), store.bodies()),
            (0, 0, 0)
        );
        store.scans()
    }

    #[test]
    fn the_store_is_asked_only_for_the_kinds_the_addresses_offered_are_checked_against() {
        let (world, lantern) = world();
        fact(&world, &lantern, "relay", "");
        entry(&world, "2026-10-08", "wiring", &[&lantern]);
        followup(&world, &[&lantern], "s", "");
        let world = world.counted();
        let asked = |kinds: &[KindOf], wanted: Wanted| {
            let before = (world.store.kinds.get(), world.store.scans());
            offered(&world.deps().read(), kinds, wanted).unwrap();
            let store = &world.store;
            (store.kinds.get() - before.0, store.scans() - before.1)
        };
        assert_eq!(asked(&[KindOf::Topic], Wanted::Live), (1, 1));
        assert_eq!(asked(&[KindOf::Fact], Wanted::Live), (2, 2));
        assert_eq!(asked(&[KindOf::Entry], Wanted::Reopenable), (2, 2));
        assert_eq!(asked(&KindOf::ALL, Wanted::Forked), (1, 2));
        let before = world.store.prefixes.get();
        assert_eq!(asked(&[KindOf::Followup], Wanted::Live), (2, 18));
        assert_eq!(world.store.prefixes.get() - before, 16);
    }

    #[test]
    fn the_store_is_asked_the_same_whatever_the_number_of_documents_offered() {
        for wanted in [Wanted::Reopenable, Wanted::LiveOrEnded(&[KindOf::Followup])] {
            assert_eq!(scans_for(1, wanted), scans_for(500, wanted), "{wanted:?}");
        }
    }
}

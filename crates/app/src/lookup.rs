use alloc::borrow::ToOwned;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::RefCell;

use crate::heads::{
    ended_for, is_holder, kind_of, label_of, label_or_short, labeling_topic, readable_heads,
    row_head,
};
use crate::rows::Reference;
use crate::unread::Unread;
use crate::{Failure, kind_named};
use worklog_domain::document::{Document, State, Unreadable};
use worklog_domain::id::{DocumentId, VersionId};
use worklog_domain::ports::{NotRead, StoreRead};
use worklog_domain::version::{Header, Kind, ReadError, Version};
use worklog_schema::address::{Address, Candidate, Found, Holds, choose, displayed, holds};
use worklog_schema::{Content, Date, KindOf, Name, Record};

pub(crate) fn with_article(word: &str) -> String {
    let article = if word.starts_with(['a', 'e', 'i', 'o', 'u']) {
        "an"
    } else {
        "a"
    };
    format!("{article} {word}")
}

pub(crate) fn draft_open(what: &str) -> Failure {
    Failure::Refused(format!("a draft of {what} is open"))
}

pub(crate) fn unreadable(document: &Document, what: &str) -> Failure {
    if let Some(directory) = (document.unreadable().iter()).find(|file| file.version.is_none()) {
        return Failure::at(what, Unread::from(directory).note());
    }
    let newer = |file: &Unreadable| matches!(file.why, ReadError::Newer { .. });
    if document.unreadable().iter().all(newer) {
        return Failure::at(what, "holds a version a newer worklog wrote; upgrade first");
    }
    Failure::at(what, "holds a version this worklog cannot read")
}

pub(crate) fn forked(what: &str) -> Failure {
    Failure::at(what, "is forked; resolve it first")
}

pub(crate) fn no_head_reads(what: &str) -> Failure {
    Failure::at(
        what,
        "no head of this fork reads; a newer worklog may be needed",
    )
}

pub(crate) fn refuse_ended(record: &Record, what: &str) -> Result<(), Failure> {
    if record.ending.is_some() {
        return Err(Failure::at(what, "is ended; reopen it first"));
    }
    Ok(())
}

pub(crate) fn names_no_document(address: &str) -> Failure {
    Failure::at(address, "names no document")
}

pub(crate) fn held_by_several<'i>(
    address: &str,
    ids: impl IntoIterator<Item = &'i DocumentId>,
) -> Failure {
    let shorts: Vec<&str> = ids.into_iter().map(DocumentId::short).collect();
    Failure::at(
        address,
        format!("is held by several documents: {}", shorts.join(", ")),
    )
}

pub(crate) fn no_such_document(what: &str) -> Failure {
    Failure::at(what, "no such document")
}

pub(crate) fn not_a(kind: KindOf) -> String {
    format!("is not {}", with_article(kind.word()))
}

fn read_or_refuse(head: &Header, what: &str) -> Result<Record, Failure> {
    Record::read(&head.envelope.kind, &head.fields).map_err(|error| Failure::at(what, error))
}

/// The head a write starts from, read: refuses a document with a draft open, one holding a
/// version that does not read or whose directory does not list, one with no head or several,
/// and a head that does not read.
pub(crate) fn write_gate<'d>(
    document: &'d Document,
    drafted: bool,
    what: &str,
) -> Result<(&'d Header, Record), Failure> {
    if drafted {
        return Err(draft_open(what));
    }
    if !document.unreadable().is_empty() {
        return Err(unreadable(document, what));
    }
    one_head(document, what)
}

fn one_head<'d>(document: &'d Document, what: &str) -> Result<(&'d Header, Record), Failure> {
    match document.state() {
        State::Absent => Err(no_such_document(what)),
        State::Forked(_) => Err(forked(what)),
        State::Live(head) => Ok((head, read_or_refuse(head, what)?)),
    }
}

/// A store handle with query access only.
#[derive(Clone, Copy)]
pub struct Stored<'a>(&'a dyn StoreRead);

impl<'a> Stored<'a> {
    #[must_use]
    pub fn new(store: &'a dyn StoreRead) -> Stored<'a> {
        Stored(store)
    }

    pub fn reread(&self) -> Result<(), Failure> {
        Ok(self.0.reread()?)
    }

    /// How many of the documents a walk of the tree has met have no file that reads: zero
    /// before a walk, since this reads nothing.
    #[must_use]
    pub fn unread_count(&self) -> usize {
        let met = self.0.unreadable_met();
        met.iter().filter(|met| met.reads_nothing()).count()
    }
}

type Question = (String, Vec<String>);

// A fact is named under its topic and an entry under its date.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Held {
    Topic(Name),
    Fact(DocumentId, Name),
    Entry(Date, Name),
}

impl Held {
    fn kind(&self) -> KindOf {
        match self {
            Held::Topic(_) => KindOf::Topic,
            Held::Fact(..) => KindOf::Fact,
            Held::Entry(..) => KindOf::Entry,
        }
    }
}

// An id is no name.
fn named(
    address: &Address,
    chosen: impl Fn(&Held) -> Result<Found, Failure>,
) -> Result<Found, Failure> {
    let held = match address {
        Address::Topic(name) => Held::Topic(name.clone()),
        Address::Fact { topic, name } => match chosen(&Held::Topic(topic.clone()))? {
            Found::One(topic) => Held::Fact(topic, name.clone()),
            other => return Ok(other),
        },
        Address::Entry { date, name } => Held::Entry(*date, name.clone()),
        Address::Id(_) => return Ok(Found::None),
    };
    chosen(&held)
}

/// Each kind is read whole the first time a name of it is asked for.
pub(crate) struct Names<'l, 'a> {
    lookup: &'l Lookup<'a>,
    holders: RefCell<BTreeMap<Held, Vec<Candidate>>>,
    read: RefCell<BTreeSet<&'static str>>,
    sharing_a_short_id: RefCell<Option<BTreeMap<String, usize>>>,
}

impl<'l, 'a> Names<'l, 'a> {
    pub(crate) fn of(lookup: &'l Lookup<'a>) -> Names<'l, 'a> {
        Names {
            lookup,
            holders: RefCell::default(),
            read: RefCell::default(),
            sharing_a_short_id: RefCell::default(),
        }
    }

    fn chosen(&self, held: &Held) -> Result<Found, Failure> {
        let kind = held.kind();
        if self.read.borrow_mut().insert(kind.word()) {
            let mut holders = self.holders.borrow_mut();
            for document in self.lookup.of_kind(kind)? {
                for (_, record) in readable_heads(&document) {
                    hold(&mut holders, document.id(), &record);
                }
            }
        }
        Ok((self.holders.borrow().get(held)).map_or(Found::None, |held| choose(held)))
    }

    fn find(&self, address: &str) -> Result<Found, Failure> {
        match Address::parse(address) {
            Ok(address) => named(&address, |held| self.chosen(held)),
            Err(_) => Ok(Found::None),
        }
    }

    fn sharing(&self, short: &str) -> Result<usize, Failure> {
        let mut sharing = self.sharing_a_short_id.borrow_mut();
        if sharing.is_none() {
            let mut counted = BTreeMap::new();
            // The store lists ids only under a start, and every id starts with one of these.
            for digit in "0123456789abcdef".chars() {
                for id in self.lookup.under(&digit.to_string())? {
                    *counted.entry(id.short().to_owned()).or_default() += 1;
                }
            }
            *sharing = Some(counted);
        }
        let counted = sharing.as_ref().and_then(|counted| counted.get(short));
        Ok(counted.copied().unwrap_or_default())
    }

    /// `label`, the start of the id or the whole id: the first that `Lookup::find` resolves
    /// to the document.
    pub(crate) fn address(&self, id: &DocumentId, label: &str) -> Result<String, Failure> {
        if self.find(label)? == Found::One(id.clone()) {
            return Ok(label.to_owned());
        }
        let short = id.short();
        if self.find(short)? == Found::None && self.sharing(short)? == 1 {
            Ok(short.to_owned())
        } else {
            Ok(id.to_string())
        }
    }
}

fn hold(holders: &mut BTreeMap<Held, Vec<Candidate>>, id: &DocumentId, record: &Record) {
    let Some((current, former)) = record.content.naming() else {
        return;
    };
    for name in core::iter::once(current).chain(former) {
        let held = match &record.content {
            Content::Topic(_) => Held::Topic(name.clone()),
            Content::Fact(fact) => Held::Fact(fact.topic.clone(), name.clone()),
            Content::Entry(entry) => Held::Entry(entry.date, name.clone()),
            Content::Followup(_) | Content::Proposal(_) | Content::Claim(_) => return,
        };
        if let Some(holds) = holds(record, name) {
            let id = id.clone();
            (holders.entry(held).or_default()).push(Candidate { id, holds });
        }
    }
}

pub(crate) struct Unknown {
    pub(crate) kind: Kind,
    pub(crate) documents: Vec<Rc<Document>>,
}

// One command's view of the store: each question but a body read is put to the store once.
pub(crate) struct Lookup<'a> {
    store: &'a dyn StoreRead,
    headers: RefCell<BTreeMap<DocumentId, Rc<Document>>>,
    versions: RefCell<BTreeMap<(DocumentId, VersionId), Rc<Version>>>,
    kinds: RefCell<BTreeMap<&'static str, Vec<Rc<Document>>>>,
    holding: RefCell<BTreeMap<Question, Vec<DocumentId>>>,
    under: RefCell<BTreeMap<String, Vec<DocumentId>>>,
}

impl<'a> Lookup<'a> {
    pub(crate) fn new(stored: Stored<'a>) -> Lookup<'a> {
        Lookup {
            store: stored.0,
            headers: RefCell::default(),
            versions: RefCell::default(),
            kinds: RefCell::default(),
            holding: RefCell::default(),
            under: RefCell::default(),
        }
    }

    pub(crate) fn headers(&self, id: &DocumentId) -> Result<Rc<Document>, Failure> {
        if let Some(held) = self.headers.borrow().get(id) {
            return Ok(Rc::clone(held));
        }
        let held = self.store.headers(id)?;
        self.headers
            .borrow_mut()
            .insert(id.clone(), Rc::clone(&held));
        Ok(held)
    }

    /// The version with its body as its file stands; `what` is refused where the file gives
    /// none.
    pub(crate) fn version(
        &self,
        document: &DocumentId,
        version: &VersionId,
        what: &str,
    ) -> Result<Rc<Version>, Failure> {
        let key = (document.clone(), version.clone());
        if let Some(held) = self.versions.borrow().get(&key) {
            return Ok(Rc::clone(held));
        }
        let read = self
            .store
            .version(document, version)
            .map_err(|not_read| Failure::at(what, Unread::of(version, &not_read).note()))?;
        let held = Rc::new(read);
        self.versions.borrow_mut().insert(key, Rc::clone(&held));
        Ok(held)
    }

    pub(crate) fn body(
        &self,
        document: &DocumentId,
        version: &VersionId,
    ) -> Result<String, NotRead> {
        self.store.body(document, version)
    }

    fn seeded(&self, documents: Vec<Rc<Document>>) -> Vec<Rc<Document>> {
        let mut held = self.headers.borrow_mut();
        documents
            .into_iter()
            .map(|document| {
                let kept = held.entry(document.id().clone()).or_insert(document);
                Rc::clone(kept)
            })
            .collect()
    }

    pub(crate) fn of_kind(&self, kind: KindOf) -> Result<Vec<Rc<Document>>, Failure> {
        if let Some(answer) = self.kinds.borrow().get(kind.word()) {
            return Ok(answer.clone());
        }
        let answer = self.seeded(self.store.of_kind(&kind_named(kind))?);
        self.kinds.borrow_mut().insert(kind.word(), answer.clone());
        Ok(answer)
    }

    pub(crate) fn writable(
        &self,
        id: &DocumentId,
        drafted: bool,
        what: &str,
    ) -> Result<(Rc<Version>, Record), Failure> {
        let document = self.headers(id)?;
        let (head, record) = write_gate(&document, drafted, what)?;
        Ok((self.version(id, &head.id, what)?, record))
    }

    pub(crate) fn only_head(
        &self,
        id: &DocumentId,
        what: &str,
    ) -> Result<(Rc<Version>, Record), Failure> {
        let document = self.headers(id)?;
        let (head, record) = one_head(&document, what)?;
        Ok((self.version(id, &head.id, what)?, record))
    }

    // A name is tried before an id prefix.
    pub(crate) fn find(&self, address: &str) -> Result<Found, Failure> {
        let parsed = Address::parse(address).map_err(|error| Failure::Usage(error.to_string()))?;
        let named = named(&parsed, |held| Ok(choose(&self.holders_of(held)?)))?;
        if named != Found::None {
            return Ok(named);
        }
        match Address::id_prefix(address) {
            Some(prefix) => Ok(by_prefix(self.under(prefix)?)),
            None => Ok(Found::None),
        }
    }

    fn under(&self, prefix: &str) -> Result<Vec<DocumentId>, Failure> {
        if let Some(answer) = self.under.borrow().get(prefix) {
            return Ok(answer.clone());
        }
        let answer = self.store.documents_under(prefix)?;
        self.under
            .borrow_mut()
            .insert(prefix.to_owned(), answer.clone());
        Ok(answer)
    }

    // A target that names nothing, or several documents, links to none.
    pub(crate) fn linked(&self, target: &str) -> Result<Option<DocumentId>, Failure> {
        match self.find(target) {
            Ok(Found::One(id)) => Ok(Some(id)),
            Ok(_) | Err(Failure::Usage(_)) => Ok(None),
            Err(failure) => Err(failure),
        }
    }

    // A link stored with a document keeps it whatever its text names since.
    pub(crate) fn linked_now(
        &self,
        text: &str,
        stored: Option<&DocumentId>,
    ) -> Result<Option<DocumentId>, Failure> {
        match stored {
            Some(id) => Ok(Some(id.clone())),
            None => self.linked(text),
        }
    }

    pub(crate) fn versions_under(
        &self,
        prefix: &str,
    ) -> Result<Vec<(DocumentId, VersionId)>, Failure> {
        Ok(self.store.versions_under(prefix)?)
    }

    pub(crate) fn one(&self, address: &str) -> Result<DocumentId, Failure> {
        only(self.find(address)?, address)
    }

    pub(crate) fn fact_named(&self, topic: &DocumentId, name: &Name) -> Result<Found, Failure> {
        let held = Held::Fact(topic.clone(), name.clone());
        Ok(choose(&self.holders_of(&held)?))
    }

    pub(crate) fn holding_unreadable(&self) -> Result<Vec<Rc<Document>>, Failure> {
        Ok(self.seeded(self.store.unreadable()?))
    }

    pub(crate) fn holds_nothing(&self) -> Result<bool, Failure> {
        Ok(self.store.kinds()?.is_empty() && self.store.unreadable()?.is_empty())
    }

    pub(crate) fn is_kind(&self, id: &DocumentId, kind: KindOf) -> Result<bool, Failure> {
        let document = self.headers(id)?;
        Ok(kind_of(&document) == Some(kind) && row_head(&document).is_some())
    }

    /// Every document, of a kind this worklog knows or not.
    pub(crate) fn every_document(&self) -> Result<Vec<Rc<Document>>, Failure> {
        let mut documents = self.everything()?;
        for unknown in self.unknown()? {
            documents.extend(unknown.documents);
        }
        Ok(documents)
    }

    pub(crate) fn everything(&self) -> Result<Vec<Rc<Document>>, Failure> {
        let mut documents = Vec::new();
        for kind in KindOf::ALL {
            documents.extend(self.of_kind(kind)?);
        }
        Ok(documents)
    }

    pub(crate) fn forks(&self) -> Result<Vec<Rc<Document>>, Failure> {
        let mut forked = self.seeded(self.store.forked()?);
        forked.retain(|document| kind_of(document).is_some());
        Ok(forked)
    }

    pub(crate) fn unknown(&self) -> Result<Vec<Unknown>, Failure> {
        let mut unknown = Vec::new();
        for kind in self.store.kinds()? {
            if KindOf::of(&kind).is_err() {
                let documents = self.seeded(self.store.of_kind(&kind)?);
                unknown.push(Unknown { kind, documents });
            }
        }
        Ok(unknown)
    }

    pub(crate) fn one_topic(&self, address: &str) -> Result<DocumentId, Failure> {
        let id = self.one(address)?;
        if self.is_kind(&id, KindOf::Topic)? {
            Ok(id)
        } else {
            Err(Failure::at(address, not_a(KindOf::Topic)))
        }
    }

    pub(crate) fn address(&self, id: &DocumentId) -> Result<Option<String>, Failure> {
        let document = self.headers(id)?;
        let Some((_, record)) = row_head(&document) else {
            return Ok(None);
        };
        self.address_of(&record.content)
    }

    pub(crate) fn address_of(&self, content: &Content) -> Result<Option<String>, Failure> {
        Ok(displayed(content, self.topic_name_for(content)?.as_ref()))
    }

    fn topic_name_for(&self, content: &Content) -> Result<Option<Name>, Failure> {
        match content {
            Content::Fact(fact) => self.topic_name(&fact.topic),
            _ => Ok(None),
        }
    }

    // A former address differs from the current one in the name alone.
    pub(crate) fn former_addresses(&self, id: &DocumentId) -> Result<Vec<String>, Failure> {
        let document = self.headers(id)?;
        let Some((_, record)) = row_head(&document) else {
            return Ok(Vec::new());
        };
        let (Some(address), Some((name, former))) =
            (self.address_of(&record.content)?, record.content.naming())
        else {
            return Ok(Vec::new());
        };
        let stem = address.strip_suffix(name.as_str()).unwrap_or_default();
        Ok(former.iter().map(|old| format!("{stem}{old}")).collect())
    }

    pub(crate) fn label(&self, id: &DocumentId) -> Result<String, Failure> {
        Ok(self.reference(id)?.label)
    }

    pub(crate) fn reference(&self, id: &DocumentId) -> Result<Reference, Failure> {
        let document = self.headers(id)?;
        Ok(match row_head(&document) {
            Some((_, record)) => {
                let label = self.label_of(&record.content, id)?;
                Reference::to(id, label, ended_for(&record))
            }
            None => Reference::to(id, id.short().to_owned(), None),
        })
    }

    // A document that is held and is no topic is referred to as one not held is.
    pub(crate) fn topic_reference(&self, id: &DocumentId) -> Result<Reference, Failure> {
        let document = self.headers(id)?;
        let topic = row_head(&document).and_then(|(_, record)| {
            let ended = ended_for(&record);
            match record.content {
                Content::Topic(topic) => Some((topic.name.to_string(), ended)),
                _ => None,
            }
        });
        let (name, ended) = topic.unzip();
        Ok(Reference::to(id, label_or_short(name, id), ended.flatten()))
    }

    pub(crate) fn label_of(&self, content: &Content, id: &DocumentId) -> Result<String, Failure> {
        let topic_name = match labeling_topic(content) {
            Some(topic) => self.topic_name(topic)?,
            None => None,
        };
        Ok(label_of(content, topic_name.as_ref(), id))
    }

    pub(crate) fn holders<V: AsRef<str>>(
        &self,
        kind: KindOf,
        key: &str,
        values: &[V],
        ended: bool,
    ) -> Result<Vec<Rc<Document>>, Failure> {
        let values: BTreeSet<&str> = values.iter().map(AsRef::as_ref).collect();
        let mut holders = Vec::new();
        for id in self.holding(key, &values)? {
            let document = self.headers(&id)?;
            if is_holder(&document, kind, key, &values, ended) {
                holders.push(document);
            }
        }
        Ok(holders)
    }

    fn holding(&self, key: &str, values: &BTreeSet<&str>) -> Result<Vec<DocumentId>, Failure> {
        if values.is_empty() {
            return Ok(Vec::new());
        }
        let question: Question = (
            key.to_owned(),
            values.iter().map(|value| (*value).to_owned()).collect(),
        );
        if let Some(answer) = self.holding.borrow().get(&question) {
            return Ok(answer.clone());
        }
        let asked: Vec<&str> = values.iter().copied().collect();
        let answer: Vec<DocumentId> = self
            .seeded(self.store.holding(key, &asked)?)
            .iter()
            .map(|document| document.id().clone())
            .collect();
        self.holding.borrow_mut().insert(question, answer.clone());
        Ok(answer)
    }

    pub(crate) fn topic_name(&self, topic: &DocumentId) -> Result<Option<Name>, Failure> {
        let document = self.headers(topic)?;
        Ok(
            row_head(&document).and_then(|(_, record)| match record.content {
                Content::Topic(topic) => Some(topic.name),
                _ => None,
            }),
        )
    }

    fn holders_of(&self, held: &Held) -> Result<Vec<Candidate>, Failure> {
        match held {
            Held::Topic(name) => self.candidates(KindOf::Topic, name, |_| true),
            Held::Fact(topic, name) => self.candidates(
                KindOf::Fact,
                name,
                |record| matches!(&record.content, Content::Fact(fact) if fact.topic == *topic),
            ),
            Held::Entry(date, name) => self.candidates(
                KindOf::Entry,
                name,
                |record| matches!(&record.content, Content::Entry(entry) if entry.date == *date),
            ),
        }
    }

    fn candidates(
        &self,
        kind: KindOf,
        name: &Name,
        wanted: impl Fn(&Record) -> bool,
    ) -> Result<Vec<Candidate>, Failure> {
        let mut candidates = Vec::new();
        for key in ["name", "former_names"] {
            for id in self.holding(key, &BTreeSet::from([name.as_str()]))? {
                let document = self.headers(&id)?;
                if kind_of(&document) != Some(kind) {
                    continue;
                }
                let strongest = readable_heads(&document)
                    .iter()
                    .filter(|(_, record)| wanted(record))
                    .filter_map(|(_, record)| holds(record, name))
                    .min();
                if let Some(held) = strongest {
                    candidates.push(Candidate { id, holds: held });
                }
            }
            if candidates
                .iter()
                .any(|candidate| candidate.holds == Holds::Current)
            {
                break;
            }
        }
        Ok(candidates)
    }
}

pub(crate) fn only(found: Found, address: &str) -> Result<DocumentId, Failure> {
    match found {
        Found::One(id) => Ok(id),
        Found::None => Err(names_no_document(address)),
        Found::Collision(ids) => Err(held_by_several(address, &ids)),
    }
}

fn by_prefix(mut ids: Vec<DocumentId>) -> Found {
    match ids.len() {
        0 => Found::None,
        1 => Found::One(ids.remove(0)),
        _ => Found::Collision(ids),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{
        Counting, ENDED, ENDED_FACT, TOPIC, World, claim_fields, entry, fact, fork, found, head,
        topic, topic_fields,
    };
    use alloc::vec;
    use worklog_domain::ports::Store;
    use worklog_domain::testing::{after, first, lantern};
    use worklog_domain::version::ReadError;

    fn holder_ids<V: AsRef<str>>(
        lookup: &Lookup,
        kind: KindOf,
        key: &str,
        values: &[V],
    ) -> Result<Vec<DocumentId>, Failure> {
        let holders = lookup.holders(kind, key, values, false)?;
        Ok(holders.iter().map(|held| held.id().clone()).collect())
    }

    fn lantern_topic(world: &World, rest: &str) -> DocumentId {
        let version = first(&lantern(), "topic", &topic_fields("lantern", rest), "\n");
        world.store.put(&version).unwrap();
        lantern()
    }

    #[test]
    fn a_topic_is_found_by_name_former_name_or_id_prefix() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let lantern = lantern_topic(&world, "former_names = [\"lamp\"]\n");
        assert_eq!(found(&world, "lantern"), Found::One(lantern.clone()));
        assert_eq!(found(&world, "lamp"), Found::One(lantern.clone()));
        let prefix = &lantern.as_str()[..4];
        assert_eq!(found(&world, prefix), Found::One(lantern.clone()));
        assert_eq!(found(&world, "unknown"), Found::None);
    }

    #[test]
    fn a_fact_is_found_under_its_topic() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let lantern = topic(&world, "lantern", "former_names = [\"lamp\"]\n");
        let atlas = topic(&world, "atlas", "");
        let relay = fact(&world, &lantern, "relay-pin", "");
        let other = fact(&world, &atlas, "relay-pin", "");
        assert_eq!(
            found(&world, "lantern/relay-pin"),
            Found::One(relay.clone())
        );
        assert_eq!(found(&world, "lamp/relay-pin"), Found::One(relay));
        assert_eq!(found(&world, "atlas/relay-pin"), Found::One(other));
        assert_eq!(found(&world, "lantern/unknown"), Found::None);
        assert_eq!(found(&world, "unknown/relay-pin"), Found::None);
    }

    #[test]
    fn a_fact_under_a_colliding_topic_is_that_collision() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let first = topic(&world, "lantern", "");
        let second = topic(&world, "lantern", "");
        fact(&world, &first, "relay-pin", "");
        assert_eq!(
            found(&world, "lantern/relay-pin"),
            Found::Collision(vec![first, second])
        );
    }

    #[test]
    fn an_entry_is_found_by_date_and_name() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let today = entry(&world, "2026-10-09", "lamp-driver", &[]);
        let earlier = entry(&world, "2026-10-08", "lamp-driver", &[]);
        assert_eq!(found(&world, "2026-10-09-lamp-driver"), Found::One(today));
        assert_eq!(found(&world, "2026-10-08-lamp-driver"), Found::One(earlier));
        assert_eq!(found(&world, "2026-10-07-lamp-driver"), Found::None);
    }

    #[test]
    fn the_strongest_holder_of_a_name_is_found() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let first = topic(&world, "lantern", "");
        let second = topic(&world, "lantern", "");
        assert_eq!(
            found(&world, "lantern"),
            Found::Collision(vec![first.clone(), second.clone()])
        );

        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let former = topic(&world, "phone", "former_names = [\"lantern\"]\n");
        let current = topic(&world, "lantern", "");
        assert_ne!(former, current);
        assert_eq!(found(&world, "lantern"), Found::One(current));

        let world = World::new();
        let _machine = topic(&world, "desk", "");
        topic(&world, "lantern", ENDED);
        let live = topic(&world, "lantern", "");
        assert_eq!(found(&world, "lantern"), Found::One(live));
    }

    #[test]
    fn a_name_that_is_also_an_id_prefix_is_a_name_first() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let lantern = lantern_topic(&world, "");
        let prefix = &lantern.as_str()[..6];
        assert_eq!(found(&world, prefix), Found::One(lantern.clone()));
        let named = topic(&world, prefix, "");
        assert_eq!(found(&world, prefix), Found::One(named));
    }

    #[test]
    fn a_fork_holds_a_name_if_any_head_does() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let lantern = topic(&world, "lantern", "");
        let root = head(&world, &lantern);
        let left = after(&[&root], &topic_fields("lantern", ""), "left\n");
        let right = after(&[&root], &topic_fields("phone", ""), "right\n");
        world.store.put(&left).unwrap();
        world.store.put(&right).unwrap();
        assert_eq!(found(&world, "lantern"), Found::One(lantern.clone()));
        assert_eq!(found(&world, "phone"), Found::One(lantern));
    }

    #[test]
    fn a_document_with_no_readable_head_is_never_a_candidate() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        world.put("topic", "name = \"lantern\"\n", "\n");
        assert_eq!(found(&world, "lantern"), Found::None);
    }

    #[test]
    fn a_renamed_topic_answers_to_its_new_name_and_its_old_one() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let lantern = topic(&world, "lantern", "");
        let renamed = world.amend(
            &lantern,
            &format!("name = \"phone\"\nformer_names = [\"lantern\"]\n{TOPIC}"),
            "\n",
        );
        let lookup = Lookup::new(world.deps().read().store);
        assert_eq!(
            lookup.writable(&lantern, false, "phone").unwrap().0.id,
            renamed
        );
        assert_eq!(lookup.find("phone").unwrap(), Found::One(lantern.clone()));
        assert_eq!(lookup.find("lantern").unwrap(), Found::One(lantern));
    }

    #[test]
    fn a_forked_document_prints_the_address_of_its_row_head() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let lantern = topic(&world, "lantern", "");
        let root = head(&world, &lantern);
        let mut heads = Vec::new();
        for name in ["lantern", "phone"] {
            let head = after(&[&root], &topic_fields(name, ""), name);
            world.store.put(&head).unwrap();
            heads.push((head.id.clone(), name));
        }
        heads.sort();
        let lookup = world.lookup();
        assert_eq!(
            lookup.address(&lantern).unwrap().as_deref(),
            Some(heads[1].1)
        );
    }

    #[test]
    fn a_text_that_is_no_address_is_a_usage_error() {
        let world = World::new();
        let result = world.lookup().find("Lantern");
        assert!(matches!(result, Err(Failure::Usage(_))), "{result:?}");
    }

    #[test]
    fn one_refuses_none_and_a_collision() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        topic(&world, "lantern", "");
        topic(&world, "lantern", "");
        let lookup = world.lookup();
        let Err(Failure::Refused(text)) = lookup.one("atlas") else {
            panic!("a name held by nothing must be refused");
        };
        assert!(text.contains("names no document"), "{text}");
        let Err(Failure::Refused(text)) = lookup.one("lantern") else {
            panic!("a collision must be refused");
        };
        assert!(text.contains("several documents"), "{text}");
        let phone = topic(&world, "phone", "");
        assert_eq!(world.lookup().one("phone"), Ok(phone));
    }

    #[test]
    fn a_writable_document_has_one_head() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let lantern = topic(&world, "lantern", "");
        let lookup = world.lookup();
        let (version, record) = lookup.writable(&lantern, false, "lantern").unwrap();
        assert_eq!(version.envelope.document, lantern);
        assert_eq!(record.content.kind(), KindOf::Topic);

        let absent = DocumentId::from_bytes([0x42; 16]);
        let Err(Failure::Refused(text)) = lookup.writable(&absent, false, "phone") else {
            panic!("an absent document must be refused");
        };
        assert!(text.contains("phone: no such document"), "{text}");

        let root = head(&world, &lantern);
        for body in ["left\n", "right\n"] {
            let fork = after(&[&root], &topic_fields("lantern", ""), body);
            world.store.put(&fork).unwrap();
        }
        let Err(Failure::Refused(text)) = world.lookup().writable(&lantern, false, "lantern")
        else {
            panic!("a forked document must be refused");
        };
        assert!(
            text.contains("lantern: is forked; resolve it first"),
            "{text}"
        );
    }

    #[test]
    fn a_document_is_counted_unread_when_none_of_its_files_read() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let lantern = topic(&world, "lantern", "");
        (world.store).plant_unreadable(&lantern, VersionId::of(b"torn"), ReadError::Corrupt);
        assert_eq!(Stored::new(&world.store).unread_count(), 0);

        let torn = DocumentId::from_bytes([0xab; 16]);
        (world.store).plant_unreadable(&torn, VersionId::of(b"torn"), ReadError::Corrupt);
        let newer = DocumentId::from_bytes([0xcd; 16]);
        let format = ReadError::Newer { format: 2 };
        (world.store).plant_unreadable(&newer, VersionId::of(b"newer"), format);
        (world.store).plant_unlisted(&lantern, "Permission denied (os error 13)");
        assert_eq!(Stored::new(&world.store).unread_count(), 3);
    }

    #[test]
    fn a_document_holding_a_file_that_does_not_read_is_not_writable() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let lantern = topic(&world, "lantern", "");
        world
            .store
            .plant_unreadable(&lantern, VersionId::of(b"damaged"), ReadError::Corrupt);
        let lookup = world.lookup();
        let Err(Failure::Refused(text)) = lookup.writable(&lantern, false, "lantern") else {
            panic!("a document holding an unreadable file must be refused");
        };
        assert!(
            text.contains("lantern: holds a version this worklog cannot read"),
            "{text}"
        );
        assert!(lookup.only_head(&lantern, "lantern").is_ok());
    }

    #[test]
    fn a_document_whose_directory_did_not_list_is_not_writable() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let lantern = topic(&world, "lantern", "");
        (world.store).plant_unlisted(&lantern, "Permission denied (os error 13)");
        let Err(Failure::Refused(text)) = world.lookup().writable(&lantern, false, "lantern")
        else {
            panic!("a document whose directory did not list must be refused");
        };
        let said = "lantern: its directory does not list: Permission denied (os error 13)";
        assert!(text.contains(said), "{text}");
    }

    #[test]
    fn a_document_holding_only_versions_a_newer_release_wrote_is_refused_with_the_upgrade() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let lantern = topic(&world, "lantern", "");
        let refusal = || {
            let Err(Failure::Refused(text)) = world.lookup().writable(&lantern, false, "lantern")
            else {
                panic!("a document holding an unreadable file must be refused");
            };
            text
        };
        world.store.plant_unreadable(
            &lantern,
            VersionId::of(b"newer"),
            ReadError::Newer { format: 2 },
        );
        let text = refusal();
        assert!(
            text.contains("lantern: holds a version a newer worklog wrote; upgrade first"),
            "{text}"
        );
        world
            .store
            .plant_unreadable(&lantern, VersionId::of(b"damaged"), ReadError::Corrupt);
        let text = refusal();
        assert!(
            text.contains("lantern: holds a version this worklog cannot read"),
            "{text}"
        );
    }

    #[test]
    fn a_document_prints_as_its_address_or_its_short_id() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let lantern = topic(&world, "lantern", "");
        let relay = fact(&world, &lantern, "relay-pin", "");
        let driver = entry(&world, "2026-10-09", "lamp-driver", &[]);
        let followup = world.put(
            "followup",
            &format!("created = 2026-09-04\ntopics = [\"{lantern}\"]\nsummary = \"s\"\n"),
            "\n",
        );
        let lookup = world.lookup();
        assert_eq!(
            lookup.address(&lantern).unwrap().as_deref(),
            Some("lantern")
        );
        assert_eq!(
            lookup.address(&relay).unwrap().as_deref(),
            Some("lantern/relay-pin")
        );
        assert_eq!(
            lookup.address(&driver).unwrap().as_deref(),
            Some("2026-10-09-lamp-driver")
        );
        assert_eq!(lookup.address(&followup).unwrap(), None);
        assert_eq!(lookup.label(&followup).unwrap(), followup.short());
        assert_eq!(lookup.label(&relay).unwrap(), "lantern/relay-pin");

        let orphan = fact(&world, &DocumentId::from_bytes([0x42; 16]), "relay", "");
        assert_eq!(lookup.address(&orphan).unwrap(), None);
        assert_eq!(
            lookup.address(&DocumentId::from_bytes([0x43; 16])).unwrap(),
            None
        );
    }

    #[test]
    fn a_claim_is_labeled_by_its_topic_and_its_directory_and_found_by_its_id() {
        let world = World::new();
        let desk = topic(&world, "desk", "");
        let lantern = topic(&world, "lantern", "");
        let placed = world.put("claim", &claim_fields(&desk, &lantern, "~/lantern"), "\n");
        let anywhere = world.put("claim", &claim_fields(&desk, &lantern, ""), "\n");
        let lookup = world.lookup();
        assert_eq!(lookup.label(&placed).unwrap(), "lantern at ~/lantern");
        assert_eq!(lookup.label(&anywhere).unwrap(), "lantern anywhere");
        assert_eq!(lookup.address(&placed).unwrap(), None);
        assert_eq!(found(&world, placed.short()), Found::One(placed));
        assert!(lookup.find("lantern at ~/lantern").is_err());
        assert!(lookup.find("lantern anywhere").is_err());
    }

    #[test]
    fn a_claim_s_label_keeps_the_name_of_an_ended_topic_and_the_short_id_of_one_not_read() {
        let world = World::new();
        let desk = topic(&world, "desk", "");
        let lantern = topic(&world, "lantern", "");
        let placed = world.put("claim", &claim_fields(&desk, &lantern, "~/lantern"), "\n");
        world.amend(&lantern, &topic_fields("lantern", ENDED), "\n");
        let gone = DocumentId::from_bytes([0x42; 16]);
        let orphan = world.put("claim", &claim_fields(&desk, &gone, ""), "\n");
        let lookup = world.lookup();
        assert_eq!(lookup.label(&placed).unwrap(), "lantern at ~/lantern");
        assert_eq!(
            lookup.label(&orphan).unwrap(),
            format!("{} anywhere", gone.short())
        );
    }

    #[test]
    fn a_forked_claim_is_labeled_from_its_row_head() {
        let world = World::new();
        let desk = topic(&world, "desk", "");
        let lantern = topic(&world, "lantern", "");
        let fields = claim_fields(&desk, &lantern, "~/lantern");
        let placed = world.put("claim", &fields, "\n");
        fork(&world, &placed, &fields);
        assert_eq!(
            world.lookup().label(&placed).unwrap(),
            "lantern at ~/lantern"
        );
    }

    #[test]
    fn holders_are_the_live_documents_of_the_kind() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let lantern = topic(&world, "lantern", "");
        let atlas = topic(&world, "atlas", "");
        let relay = fact(&world, &lantern, "relay-pin", "");
        let pin = fact(&world, &lantern, "lamp-pin", "");
        fact(&world, &lantern, "old-pin", ENDED_FACT);
        fact(&world, &atlas, "map", "");
        let lookup = world.lookup();
        let mut held = holder_ids(&lookup, KindOf::Fact, "topic", &[&lantern]).unwrap();
        held.sort();
        let mut expected = vec![relay, pin];
        expected.sort();
        assert_eq!(held, expected);
        assert!(
            lookup
                .holders(KindOf::Topic, "topic", &[&lantern], false)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn holders_of_several_values_are_found_with_one_question() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let lantern = topic(&world, "lantern", "");
        let atlas = topic(&world, "atlas", "");
        let phone = topic(&world, "phone", "");
        let relay = fact(&world, &lantern, "relay-pin", "");
        let map = fact(&world, &atlas, "map", "");
        fact(&world, &atlas, "old-map", ENDED_FACT);
        let counting = Counting::over(world.store);
        let lookup = Lookup::new(Stored::new(&counting));
        let topics = [&lantern, &atlas, &phone];
        let held = holder_ids(&lookup, KindOf::Fact, "topic", &topics).unwrap();
        assert_eq!(held, [relay, map]);
        assert_eq!(counting.holdings.get(), 1);
        lookup
            .holders(KindOf::Fact, "topic", &topics, false)
            .unwrap();
        assert_eq!(counting.holdings.get(), 1);
        let none: [&DocumentId; 0] = [];
        assert!(
            lookup
                .holders(KindOf::Fact, "topic", &none, false)
                .unwrap()
                .is_empty()
        );
        assert_eq!(counting.holdings.get(), 1);
    }

    #[test]
    fn one_set_of_values_in_two_orders_is_one_question() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let lantern = topic(&world, "lantern", "");
        let atlas = topic(&world, "atlas", "");
        let relay = fact(&world, &lantern, "relay-pin", "");
        let map = fact(&world, &atlas, "map", "");
        let counting = Counting::over(world.store);
        let lookup = Lookup::new(Stored::new(&counting));
        let forward = holder_ids(&lookup, KindOf::Fact, "topic", &[&lantern, &atlas]);
        let backward = holder_ids(&lookup, KindOf::Fact, "topic", &[&atlas, &lantern, &atlas]);
        assert_eq!(backward, forward);
        assert_eq!(forward.unwrap(), [relay, map]);
        assert_eq!(counting.holdings.get(), 1);
    }

    #[test]
    fn a_document_of_a_kind_is_not_asked_for_again() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let lantern = topic(&world, "lantern", "");
        topic(&world, "atlas", ENDED);
        fact(&world, &lantern, "relay-pin", "");
        let counting = Counting::over(world.store);
        let lookup = Lookup::new(Stored::new(&counting));
        let topics = lookup.of_kind(KindOf::Topic).unwrap();
        assert_eq!(topics.len(), 3);
        let listed = topics
            .iter()
            .find(|document| document.id() == &lantern)
            .unwrap();
        assert!(Rc::ptr_eq(listed, &lookup.headers(&lantern).unwrap()));
        assert_eq!(lookup.label(&lantern).unwrap(), "lantern");
        let again = lookup.of_kind(KindOf::Topic).unwrap();
        assert!(Rc::ptr_eq(&again[0], &topics[0]));
        assert_eq!(counting.kinds.get(), 1);
        lookup.of_kind(KindOf::Fact).unwrap();
        assert_eq!(counting.kinds.get(), 2);
    }

    #[test]
    fn a_current_name_is_found_with_one_question_and_a_miss_takes_two() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let lantern = topic(&world, "lantern", "");
        topic(&world, "phone", "former_names = [\"lantern\", \"lamp\"]\n");
        let atlas = topic(&world, "atlas", ENDED);
        let counting = Counting::over(world.store);
        let asked = |address: &str| {
            let before = counting.holdings.get();
            let found = Lookup::new(Stored::new(&counting)).find(address).unwrap();
            (found, counting.holdings.get() - before)
        };
        assert_eq!(asked("lantern"), (Found::One(lantern), 1));
        assert_eq!(asked("unknown"), (Found::None, 2));
        assert_eq!(asked("atlas"), (Found::One(atlas), 2));
        assert!(matches!(asked("lamp"), (Found::One(_), 2)));
    }

    #[test]
    fn the_store_is_asked_each_question_once() {
        let world = World::new();
        let _machine = topic(&world, "desk", "");
        let lantern = topic(&world, "lantern", "");
        let counting = Counting::over(world.store);
        let lookup = Lookup::new(Stored::new(&counting));

        let first = lookup.headers(&lantern).unwrap();
        let second = lookup.headers(&lantern).unwrap();
        assert!(Rc::ptr_eq(&first, &second));
        assert_eq!(counting.headers.get(), 1);

        lookup.find("lantern").unwrap();
        let headers = counting.headers.get();
        let holdings = counting.holdings.get();
        assert!(holdings > 0);
        lookup.find("lantern").unwrap();
        lookup
            .holders(KindOf::Fact, "topic", &[&lantern], false)
            .unwrap();
        lookup
            .holders(KindOf::Fact, "topic", &[&lantern], false)
            .unwrap();
        assert_eq!(counting.headers.get(), headers);
        assert_eq!(counting.holdings.get(), holdings + 1);
    }
}

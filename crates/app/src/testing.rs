use alloc::borrow::ToOwned;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::Cell;

use crate::drafts::{DraftRow, OpenDraft};
use crate::heads::read_or_skip;
use crate::lookup::{Lookup, Stored};
use crate::rows::{Reference, Row};
use crate::rules::{Misfit, StaleLink};
use crate::show::{HistoryRow, ShownVersion};
use crate::usage::{AgentUsage, CommandCount};
use crate::{Deps, Failure};
use worklog_domain::document::Document;
use worklog_domain::document::State;
use worklog_domain::id::{DocumentId, VersionId};
use worklog_domain::ports::{Clock, Ids, NotRead, Store, StoreError, StoreRead};
use worklog_domain::testing::{
    FixedClock, FixedHost, MemoryDrafts, MemoryStore, MemoryUsage, SequenceIds, after, first_minted,
};
use worklog_domain::version::{Envelope, Fields, Kind, Links, Stamp, Version};
use worklog_schema::address::Found;
use worklog_schema::{KindOf, Record};

pub const NOW: &str = "2026-10-09T18:22:41.118204+01:00";

pub struct World {
    pub store: MemoryStore,
    pub drafts: MemoryDrafts,
    pub ids: SequenceIds,
    pub clock: FixedClock,
    pub host: FixedHost,
    pub usage: MemoryUsage,
}

impl Default for World {
    fn default() -> World {
        World::new()
    }
}

impl World {
    #[must_use]
    pub fn new() -> World {
        World {
            store: MemoryStore::default(),
            drafts: MemoryDrafts::default(),
            ids: SequenceIds::default(),
            clock: FixedClock::at(NOW),
            host: FixedHost::new(Some(first_minted()), None),
            usage: MemoryUsage::default(),
        }
    }

    pub fn deps(&self) -> Deps<'_> {
        Deps::new(
            &self.store,
            &self.drafts,
            &self.ids,
            &self.clock,
            &self.host,
            &self.usage,
        )
    }

    pub(crate) fn lookup(&self) -> Lookup<'_> {
        Lookup::new(Stored::new(&self.store))
    }

    pub fn counted(self) -> Counted {
        Counted {
            store: Counting::over(self.store),
            drafts: self.drafts,
            ids: self.ids,
            clock: self.clock,
            host: self.host,
            usage: self.usage,
        }
    }

    /// # Panics
    ///
    /// When the host is bound to no machine topic.
    pub fn machine(&self) -> DocumentId {
        self.host.bound().expect("a host with a machine topic")
    }

    /// Stores a first version with these fields (TOML, references as ids) and returns its id.
    ///
    /// # Panics
    ///
    /// When `kind` is not a kind, `fields` is not TOML, the host has no machine topic, or the
    /// version does not compose or store.
    pub fn put(&self, kind: &str, fields: &str, body: &str) -> DocumentId {
        let id = self.ids.mint().expect("an id");
        let fields: Fields = fields.parse().expect("fields in TOML");
        let envelope = Envelope::first(
            id.clone(),
            Kind::parse(kind).expect("a kind"),
            self.clock.now(),
            self.machine(),
            "new",
        );
        let version = Version::compose(envelope, fields, Links::default(), body.to_owned())
            .expect("a version");
        self.store.put(&version).expect("a write");
        id
    }

    pub fn amend(&self, id: &DocumentId, fields: &str, body: &str) -> VersionId {
        self.amend_linking(id, fields, body, &[])
    }

    /// # Panics
    ///
    /// When `id` does not read or has no head to follow, `fields` is not TOML, the host has no
    /// machine topic, or the version does not compose or store.
    pub fn amend_linking(
        &self,
        id: &DocumentId,
        fields: &str,
        body: &str,
        links: &[(&str, Option<&DocumentId>)],
    ) -> VersionId {
        let held = self.store.headers(id).expect("a read");
        let envelope = Envelope::following(&held.heads(), self.clock.now(), self.machine(), "save")
            .expect("a head to follow");
        let fields: Fields = fields.parse().expect("fields in TOML");
        let links = Links(
            (links.iter())
                .map(|(text, target)| ((*text).to_owned(), target.cloned()))
                .collect(),
        );
        let version =
            Version::compose(envelope, fields, links, body.to_owned()).expect("a version");
        self.store.put(&version).expect("a write");
        version.id.clone()
    }
}

pub const TOPIC: &str = "created = 2026-09-04\nsummary = \"s\"\n";
pub const ENDED: &str = "ended = \"retired\"\nended_on = 2026-10-09\nnote = \"n\"\n";
pub const ENDED_FACT: &str = "ended = \"false\"\nended_on = 2026-10-09\nnote = \"n\"\n";
pub const REMOVED: &str = "ended = \"removed\"\nended_on = 2026-10-09\nnote = \"n\"\n";
pub const DONE: &str = "ended = \"done\"\nended_on = 2026-10-09\nnote = \"n\"\n";
pub const ACCEPTED: &str = "ended = \"accepted\"\nended_on = 2026-10-09\n";
pub const REJECTED: &str = "ended = \"rejected\"\nended_on = 2026-10-09\nnote = \"n\"\n";

#[must_use]
pub fn topic_fields(name: &str, rest: &str) -> String {
    format!("name = \"{name}\"\n{TOPIC}{rest}")
}

pub fn topic(world: &World, name: &str, rest: &str) -> DocumentId {
    world.put("topic", &topic_fields(name, rest), "\n")
}

#[must_use]
pub fn list(key: &str, ids: &[&DocumentId]) -> String {
    let ids: Vec<String> = ids.iter().map(|id| format!("\"{id}\"")).collect();
    format!("{key} = [{}]\n", ids.join(", "))
}

#[must_use]
pub fn part_of(parents: &[&DocumentId]) -> String {
    list("part_of", parents)
}

#[must_use]
pub fn uses(used: &[&DocumentId]) -> String {
    list("uses", used)
}

#[must_use]
pub fn world_of<const N: usize>(names: [&str; N]) -> (World, [DocumentId; N]) {
    let world = World::new();
    topic(&world, "desk", "");
    let ids = names.map(|name| topic(&world, name, ""));
    (world, ids)
}

#[must_use]
pub fn world() -> (World, DocumentId) {
    let (world, [lantern]) = world_of(["lantern"]);
    (world, lantern)
}

/// `world`, with the topic `atlas` after `lantern`.
#[must_use]
pub fn world_with_atlas() -> (World, DocumentId, DocumentId) {
    let (world, lantern) = world();
    let atlas = topic(&world, "atlas", "");
    (world, lantern, atlas)
}

#[must_use]
pub fn fact_fields(topic: &DocumentId, name: &str, summary: &str, rest: &str) -> String {
    format!(
        "name = \"{name}\"\ntopic = \"{topic}\"\ncreated = 2026-09-04\n\
         confirmed = 2026-09-04\nsummary = \"{summary}\"\n{rest}"
    )
}

pub fn fact(world: &World, topic: &DocumentId, name: &str, rest: &str) -> DocumentId {
    world.put("fact", &fact_fields(topic, name, "s", rest), "The relay.\n")
}

pub fn entry_fields(world: &World, date: &str, name: &str, topics: &[&DocumentId]) -> String {
    let topics = if topics.is_empty() {
        String::new()
    } else {
        list("topics", topics)
    };
    format!(
        "name = \"{name}\"\ndate = {date}\nmachine = \"{}\"\n{topics}summary = \"s\"\n",
        world.machine()
    )
}

pub fn entry(world: &World, date: &str, name: &str, topics: &[&DocumentId]) -> DocumentId {
    world.put("entry", &entry_fields(world, date, name, topics), "\n")
}

pub fn followup(world: &World, topics: &[&DocumentId], summary: &str, rest: &str) -> DocumentId {
    let topics = if topics.is_empty() {
        String::new()
    } else {
        list("topics", topics)
    };
    world.put(
        "followup",
        &format!("created = 2026-09-04\n{topics}summary = \"{summary}\"\n{rest}"),
        "\n",
    )
}

/// A `hygiene` proposal created on 2026-09-04; `rest` is as `proposal_by` takes it.
pub fn proposal(world: &World, topics: &[&DocumentId], summary: &str, rest: &str) -> DocumentId {
    proposal_by(world, topics, "hygiene", "2026-09-04", summary, rest)
}

/// `rest` is written between `job` and `summary`, so it may hold `about`, and its ending from
/// `ended =` on after the summary.
pub fn proposal_by(
    world: &World,
    topics: &[&DocumentId],
    job: &str,
    created: &str,
    summary: &str,
    rest: &str,
) -> DocumentId {
    let (about, ending) = match rest.split_once("ended =") {
        Some((about, ending)) => (about.to_owned(), format!("ended ={ending}")),
        None => (rest.to_owned(), String::new()),
    };
    world.put(
        "proposal",
        &format!(
            "created = {created}\n{}job = \"{job}\"\n{about}summary = \"{summary}\"\n{ending}",
            list("topics", topics)
        ),
        "\n",
    )
}

#[must_use]
pub fn claim_fields(machine: &DocumentId, topic: &DocumentId, directory: &str) -> String {
    let directory = if directory.is_empty() {
        String::new()
    } else {
        format!("directory = \"{directory}\"\n")
    };
    format!("machine = \"{machine}\"\ntopic = \"{topic}\"\n{directory}")
}

/// Stores two versions of `fields` on the live head and returns the heads.
///
/// # Panics
///
/// When `id` is not live or a version does not store.
pub fn fork(world: &World, id: &DocumentId, fields: &str) -> Vec<VersionId> {
    let root = head(world, id);
    for body in ["left\n", "right\n"] {
        world
            .store
            .put(&after(&[&root], fields, body))
            .expect("a write");
    }
    let held = world.store.headers(id).expect("a read");
    held.heads().iter().map(|head| head.id.clone()).collect()
}

/// # Panics
///
/// When `stamp` is not a stamp, `fields` is not TOML, or the version does not compose or store.
pub fn written_at(
    world: &World,
    root: &Version,
    fields: &str,
    stamp: &str,
    body: &str,
    machine: Option<&DocumentId>,
) -> Version {
    let envelope = Envelope::following(
        &[root.header()],
        Stamp::parse(stamp).unwrap(),
        machine.cloned().unwrap_or_else(|| world.machine()),
        "save",
    )
    .unwrap();
    let version = Version::compose(
        envelope,
        fields.parse().unwrap(),
        Links::default(),
        body.to_owned(),
    )
    .unwrap();
    world.store.put(&version).unwrap();
    version
}

#[must_use]
pub fn counted(counts: &[(&str, usize)]) -> Vec<CommandCount> {
    (counts.iter())
        .map(|(command, run_count)| CommandCount {
            command: (*command).to_owned(),
            run_count: *run_count,
            refusals: Vec::new(),
        })
        .collect()
}

#[must_use]
pub fn by_no_agent(counts: &[CommandCount]) -> Vec<AgentUsage> {
    vec![AgentUsage {
        agent: None,
        run_count: counts.iter().map(|count| count.run_count).sum(),
        session_count: 0,
    }]
}

#[must_use]
pub fn to(document: &DocumentId, label: &str) -> Reference {
    Reference::to(document, label.to_owned(), None)
}

#[must_use]
pub fn to_ended(document: &DocumentId, label: &str, reason: &str) -> Reference {
    Reference::to(document, label.to_owned(), Some(reason.to_owned()))
}

/// A link to the ended document given, or to nothing.
#[must_use]
pub fn stale_link(text: &str, ended: Option<Reference>) -> StaleLink {
    StaleLink::new(text, ended.map(|to| (to, Misfit::Ended)))
}

#[must_use]
pub fn row(id: &DocumentId, label: &str, summary: &str) -> Row {
    Row {
        document: id.clone(),
        kind: KindOf::Topic,
        label: label.to_owned(),
        name: None,
        summary: summary.to_owned(),
        topics: Vec::new(),
        forked: false,
        ended: None,
    }
}

#[must_use]
pub fn history_row(version: ShownVersion) -> HistoryRow {
    HistoryRow {
        version: version.version,
        written: version.written,
        machine: version.machine,
        change: version.change,
        parents: version.parents,
        head: version.head,
        ended: version.ended,
    }
}

#[must_use]
pub fn referred(references: &[Reference]) -> Vec<&str> {
    (references.iter())
        .map(|reference| reference.label.as_str())
        .collect()
}

pub fn labels<T>(items: &[T], row_of: impl Fn(&T) -> &Row) -> Vec<String> {
    items
        .iter()
        .map(|item| row_of(item).label.clone())
        .collect()
}

/// # Panics
///
/// When `id` does not read or is not live.
pub fn head(world: &World, id: &DocumentId) -> Version {
    match world.store.headers(id).expect("a read").state() {
        State::Live(head) => stored(world, id, &head.id),
        other => panic!("expected a live document, got {other:?}"),
    }
}

/// # Panics
///
/// When `version` of `id` does not read.
pub fn stored(world: &World, id: &DocumentId, version: &VersionId) -> Version {
    world
        .store
        .version(id, version)
        .expect("a read")
        .expect("a stored version")
}

pub fn head_id(world: &World, id: &DocumentId) -> VersionId {
    head(world, id).id.clone()
}

/// # Panics
///
/// When `id` is not live or its head does not read as a record.
pub fn record(world: &World, id: &DocumentId) -> Record {
    read_or_skip(&head(world, id)).expect("a readable head")
}

/// # Panics
///
/// When the store fails a read.
pub fn found(world: &World, address: &str) -> Found {
    world.lookup().find(address).expect("a read")
}

/// # Panics
///
/// When `result` is not a refusal.
pub fn refused<T>(result: Result<T, Failure>) -> String {
    match result {
        Err(Failure::Refused(text)) => text,
        Err(other) => panic!("expected a refusal, got {other}"),
        Ok(_) => panic!("expected a refusal"),
    }
}

pub struct Counting {
    pub inner: MemoryStore,
    pub headers: Cell<usize>,
    pub versions: Cell<usize>,
    pub texts: Cell<usize>,
    pub holdings: Cell<usize>,
    pub kinds: Cell<usize>,
    pub kind_lists: Cell<usize>,
    pub prefixes: Cell<usize>,
    pub unreadables: Cell<usize>,
    pub forks: Cell<usize>,
    /// How many more versions are stored before a `put` fails; `None` stores every one.
    pub puts_left: Cell<Option<usize>>,
}

impl Counting {
    pub fn over(inner: MemoryStore) -> Counting {
        Counting {
            inner,
            headers: Cell::new(0),
            versions: Cell::new(0),
            texts: Cell::new(0),
            holdings: Cell::new(0),
            kinds: Cell::new(0),
            kind_lists: Cell::new(0),
            prefixes: Cell::new(0),
            unreadables: Cell::new(0),
            forks: Cell::new(0),
            puts_left: Cell::new(None),
        }
    }
}

impl Counting {
    pub fn questions(&self) -> usize {
        self.headers.get() + self.bodies() + self.holdings.get() + self.kinds.get()
    }

    pub fn bodies(&self) -> usize {
        self.versions.get() + self.texts.get()
    }

    // A scan reads more than one document's directory.
    pub fn scans(&self) -> usize {
        self.holdings.get()
            + self.kinds.get()
            + self.kind_lists.get()
            + self.prefixes.get()
            + self.unreadables.get()
            + self.forks.get()
    }
}

pub struct Counted {
    pub store: Counting,
    drafts: MemoryDrafts,
    ids: SequenceIds,
    clock: FixedClock,
    host: FixedHost,
    usage: MemoryUsage,
}

impl Counted {
    pub fn deps(&self) -> Deps<'_> {
        Deps::new(
            &self.store,
            &self.drafts,
            &self.ids,
            &self.clock,
            &self.host,
            &self.usage,
        )
    }
}

impl StoreRead for Counting {
    fn headers(&self, id: &DocumentId) -> Result<Rc<Document>, StoreError> {
        self.headers.set(self.headers.get() + 1);
        self.inner.headers(id)
    }

    fn version(
        &self,
        document: &DocumentId,
        version: &VersionId,
    ) -> Result<Result<Version, NotRead>, StoreError> {
        self.versions.set(self.versions.get() + 1);
        self.inner.version(document, version)
    }

    fn body(
        &self,
        document: &DocumentId,
        version: &VersionId,
    ) -> Result<Result<String, NotRead>, StoreError> {
        self.texts.set(self.texts.get() + 1);
        self.inner.body(document, version)
    }

    fn of_kind(&self, kind: &Kind) -> Result<Vec<Rc<Document>>, StoreError> {
        self.kinds.set(self.kinds.get() + 1);
        self.inner.of_kind(kind)
    }

    fn holding(&self, key: &str, values: &[&str]) -> Result<Vec<Rc<Document>>, StoreError> {
        self.holdings.set(self.holdings.get() + 1);
        self.inner.holding(key, values)
    }

    fn unreadable(&self) -> Result<Vec<Rc<Document>>, StoreError> {
        self.unreadables.set(self.unreadables.get() + 1);
        self.inner.unreadable()
    }

    fn forked(&self) -> Result<Vec<Rc<Document>>, StoreError> {
        self.forks.set(self.forks.get() + 1);
        self.inner.forked()
    }

    fn kinds(&self) -> Result<Vec<Kind>, StoreError> {
        self.kind_lists.set(self.kind_lists.get() + 1);
        self.inner.kinds()
    }

    fn documents_under(&self, prefix: &str) -> Result<Vec<DocumentId>, StoreError> {
        self.prefixes.set(self.prefixes.get() + 1);
        self.inner.documents_under(prefix)
    }

    fn versions_under(&self, prefix: &str) -> Result<Vec<(DocumentId, VersionId)>, StoreError> {
        self.prefixes.set(self.prefixes.get() + 1);
        self.inner.versions_under(prefix)
    }

    fn reread(&self) -> Result<(), StoreError> {
        self.inner.reread()
    }
}

impl Store for Counting {
    fn put(&self, version: &Version) -> Result<(), StoreError> {
        match self.puts_left.get() {
            Some(0) => return Err(StoreError::io("memory:store", "full")),
            Some(left) => self.puts_left.set(Some(left - 1)),
            None => {}
        }
        self.inner.put(version)
    }
}

/// # Panics
///
/// When the draft does not read.
#[must_use]
pub fn open_row(row: &DraftRow) -> &OpenDraft {
    match row {
        DraftRow::Open(open) => open,
        DraftRow::Broken(broken) => panic!("a draft that reads: {broken:?}"),
    }
}

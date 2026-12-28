//! One use case per command over the ports the domain declares.

#![no_std]

extern crate alloc;

use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::RefCell;
use core::fmt;

use serde::Serialize;
use toml::Value;

use worklog_domain::id::{DocumentId, VersionId};
use worklog_domain::ports::{
    Clock, Drafts, DraftsRead, Host, HostRead, Ids, Store, StoreError, Usage, UsageRead,
};
use worklog_domain::version::Kind;
use worklog_schema::{Date, Directory, KindOf, SchemaError};

mod heads;
mod index;
mod lookup;
pub mod read;
mod rows;
mod rules;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod unread;
pub mod write;

pub use lookup::Stored;
pub use read::{
    activity, check, context, drafts, dream, holdings, list, machines, offer, search, show, usage,
};
pub use rows::{Addressed, EndedRow, FollowupRow, ProposalRow, Reference, Row, TriggerShown};
pub use rules::StaleLink;
pub use write::{
    amend, bulk, claim, draft, followup, fork, made, proposal, record, save, setup, upgrade,
};

/// Read access to stored documents, drafts, usage, host state, and the clock.
///
/// ```
/// use worklog_app::{Failure, ReadDeps, context, drafts, list, show, usage};
/// fn read(deps: &ReadDeps) -> Result<(), Failure> {
///     list::facts(deps, None, false)?;
///     drafts::drafts(deps)?;
///     context::context(deps, "/srv")?;
///     show::diff(deps, "lantern", None)?;
///     usage::usage(deps, None, None, None)?;
///     Ok(())
/// }
/// ```
///
/// ```
/// use worklog_app::{ReadDeps, save};
/// use worklog_domain::{draft::Draft, id::DocumentId, usage::Invocation, version::Version};
/// fn inputs(_: &ReadDeps, _: &Version, _: &Draft, _: &DocumentId, _: &Invocation) {
///     let _ = save::save;
/// }
/// ```
///
/// ```compile_fail
/// use worklog_app::ReadDeps;
/// use worklog_domain::version::Version;
/// fn write(deps: &ReadDeps, version: &Version) {
///     deps.store.put(version);
/// }
/// ```
///
/// ```compile_fail
/// use worklog_app::ReadDeps;
/// use worklog_domain::draft::Draft;
/// fn write(deps: &ReadDeps, draft: &Draft) {
///     deps.drafts.write(draft);
/// }
/// ```
///
/// ```compile_fail
/// use worklog_app::ReadDeps;
/// use worklog_domain::id::DocumentId;
/// fn delete(deps: &ReadDeps, id: &DocumentId) {
///     deps.drafts.delete(id);
/// }
/// ```
///
/// ```compile_fail
/// use worklog_app::ReadDeps;
/// use worklog_domain::usage::Invocation;
/// fn record(deps: &ReadDeps, invocation: &Invocation) {
///     deps.usage.record(invocation);
/// }
/// ```
///
/// ```compile_fail
/// use worklog_app::ReadDeps;
/// use worklog_domain::id::DocumentId;
/// fn bind(deps: &ReadDeps, id: &DocumentId) {
///     deps.host.bind(id);
/// }
/// ```
///
/// ```compile_fail
/// use worklog_app::ReadDeps;
/// fn mint(deps: &ReadDeps) {
///     deps.ids.mint();
/// }
/// ```
///
/// ```compile_fail
/// use worklog_app::{ReadDeps, save};
/// fn change(deps: &ReadDeps) {
///     save::save(deps, "lantern");
/// }
/// ```
#[derive(Clone, Copy)]
pub struct ReadDeps<'a> {
    pub store: Stored<'a>,
    pub drafts: &'a dyn DraftsRead,
    pub clock: &'a dyn Clock,
    pub host: &'a dyn HostRead,
    pub usage: &'a dyn UsageRead,
}

#[derive(Clone, Copy)]
pub struct Deps<'a> {
    writer: save::Writer<'a>,
    drafts: &'a dyn Drafts,
    ids: &'a dyn Ids,
    clock: &'a dyn Clock,
    host: &'a dyn Host,
    usage: &'a dyn Usage,
}

impl<'a> Deps<'a> {
    #[must_use]
    pub fn new(
        store: &'a dyn Store,
        drafts: &'a dyn Drafts,
        ids: &'a dyn Ids,
        clock: &'a dyn Clock,
        host: &'a dyn Host,
        usage: &'a dyn Usage,
    ) -> Deps<'a> {
        Deps {
            writer: save::Writer::new(store),
            drafts,
            ids,
            clock,
            host,
            usage,
        }
    }

    #[must_use]
    pub fn read(&self) -> ReadDeps<'a> {
        ReadDeps {
            store: self.writer.read(),
            drafts: self.drafts,
            clock: self.clock,
            host: self.host,
            usage: self.usage,
        }
    }
}

/// A failure that leaves a result behind; `done` holds it, `None` when it left none.
#[derive(Debug)]
pub struct Partly<T> {
    pub done: Option<Box<T>>,
    pub failure: Failure,
}

impl<T> From<Failure> for Partly<T> {
    fn from(failure: Failure) -> Partly<T> {
        Partly {
            done: None,
            failure,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// The store and the arguments are fine and the operation is not allowed on them.
    Refused(String),
    /// The arguments name no valid operation.
    Usage(String),
    Store(StoreError),
    /// The host has no machine topic; its text holds no command.
    NotSetUp,
    Setup(setup::Refusal),
}

impl Failure {
    pub fn at(what: impl fmt::Display, why: impl fmt::Display) -> Failure {
        Failure::Refused(format!("{what}: {why}"))
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failure::Refused(text) | Failure::Usage(text) => f.write_str(text),
            Failure::Store(error) => error.fmt(f),
            Failure::NotSetUp => f.write_str("this machine is not set up"),
            Failure::Setup(refusal) => refusal.fmt(f),
        }
    }
}

impl From<StoreError> for Failure {
    fn from(error: StoreError) -> Failure {
        Failure::Store(error)
    }
}

impl From<SchemaError> for Failure {
    fn from(error: SchemaError) -> Failure {
        Failure::Refused(error.to_string())
    }
}

pub(crate) fn kind_named(kind: KindOf) -> Kind {
    Kind::parse(kind.word()).expect("a kind word is a kind")
}

pub(crate) fn usage(error: impl fmt::Display) -> Failure {
    Failure::Usage(error.to_string())
}

pub(crate) fn text(value: impl Into<String>) -> Value {
    Value::String(value.into())
}

/// Keeps the first failure of a closure that cannot return one.
#[derive(Default)]
pub(crate) struct Failed(RefCell<Option<Failure>>);

impl Failed {
    pub(crate) fn keep(&self, failure: Failure) {
        self.0.borrow_mut().get_or_insert(failure);
    }

    pub(crate) fn done(self) -> Result<(), Failure> {
        self.0.into_inner().map_or(Ok(()), Err)
    }
}

#[must_use]
pub fn counted(count: usize, one: &str, several: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { several })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Written {
    pub document: DocumentId,
    /// The document's label as of the stored version.
    pub label: String,
    pub version: VersionId,
    /// The links no head held that resolve to nothing or to a document that does not read,
    /// and outside an entry and a proposal those to an ended document.
    pub stale_links: Vec<StaleLink>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DraftRef {
    pub document: DocumentId,
    #[serde(rename = "path")]
    pub location: String,
}

/// A day written `YYYY-MM-DD`; anything else is a usage failure.
pub(crate) fn day_given(text: &str) -> Result<Date, Failure> {
    Date::parse(text).map_err(|error| Failure::Usage(error.to_string()))
}

impl ReadDeps<'_> {
    pub fn today(&self) -> Result<Date, Failure> {
        Ok(Date::parse(&self.clock.now().day())?)
    }

    /// Refuses when the host is not set up.
    pub fn machine(&self) -> Result<DocumentId, Failure> {
        self.host.machine()?.ok_or(Failure::NotSetUp)
    }

    // Only a path from the root is one the host's file system reads, and `..` after a link
    // means the directory the link is in only while the link is not yet followed.
    fn on_host(&self, path: &str) -> Result<String, StoreError> {
        if path.starts_with('/') {
            self.host.resolve(&Directory::folded(path))
        } else {
            Ok(path.to_owned())
        }
    }

    pub(crate) fn home(&self) -> Result<Option<String>, Failure> {
        let home = self.host.home()?;
        Ok(home.map(|home| self.on_host(&home)).transpose()?)
    }

    pub(crate) fn directory(&self, given: &str) -> Result<Directory, Failure> {
        Directory::on_host(&self.on_host(given)?, self.home()?.as_deref())
            .map_err(|error| Failure::Usage(format!("{given:?}: {error}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use worklog_domain::testing::{
        FixedClock, FixedHost, MemoryDrafts, MemoryStore, MemoryUsage, SequenceIds, atlas,
    };

    #[test]
    fn a_listing_reads_no_body() {
        use crate::testing::{DONE, World, entry, fact, followup, proposal, topic};
        use worklog_schema::Job;
        type Listing = fn(&ReadDeps) -> Result<(), Failure>;
        let listings: [(&str, Listing); 15] = [
            ("topics", |deps| list::topics(deps, None, false).map(drop)),
            ("facts", |deps| list::facts(deps, None, false).map(drop)),
            ("ideas", |deps| list::ideas(deps, None, false).map(drop)),
            ("entries", |deps| {
                list::entries(deps, Some("lantern"), None, false).map(drop)
            }),
            ("followups", |deps| {
                list::followups(deps, None, true).map(drop)
            }),
            ("proposals", |deps| {
                list::proposals(deps, None, None, true).map(drop)
            }),
            ("forks", |deps| list::forks(deps).map(drop)),
            ("log", |deps| search::log(deps, 10, None).map(drop)),
            ("history", |deps| show::history(deps, "lantern").map(drop)),
            ("context", |deps| context::context(deps, "/work").map(drop)),
            ("due", |deps| context::due(deps, "/work").map(drop)),
            ("machines", |deps| machines::machines(deps).map(drop)),
            ("check", |deps| check::check(deps).map(drop)),
            ("dream", |deps| dream::dream(deps, "2026-09-01").map(drop)),
            ("packet", |deps| {
                dream::asked(deps, Some((Job::Hygiene, "lantern")), Some("2026-09-01")).map(drop)
            }),
        ];
        for (name, listing) in listings {
            let world = World::new();
            topic(&world, "desk", "");
            let lantern = topic(&world, "lantern", "");
            fact(&world, &lantern, "relay-pin", "");
            entry(&world, "2026-09-04", "lamp-driver", &[&lantern]);
            followup(&world, &[&lantern], "open", "");
            followup(&world, &[&lantern], "done", DONE);
            proposal(&world, &[&lantern], "end the relay pin", "");
            let world = world.counted();
            listing(&world.deps().read()).unwrap_or_else(|failure| panic!("{name}: {failure}"));
            assert_eq!(world.store.bodies(), 0, "{name}");
        }
    }

    #[test]
    fn a_failure_reads_as_its_text() {
        assert_eq!(
            Failure::at("lantern", "is ended").to_string(),
            "lantern: is ended"
        );
        assert_eq!(
            Failure::from(SchemaError::Ended),
            Failure::Refused(SchemaError::Ended.to_string())
        );
        let error = StoreError::io("desk", "gone");
        assert_eq!(Failure::from(error.clone()), Failure::Store(error.clone()));
        assert_eq!(Failure::Store(error.clone()).to_string(), error.to_string());
        assert_eq!(Failure::Usage("no".to_owned()).to_string(), "no");
    }

    #[test]
    fn a_count_takes_the_singular_for_one_alone() {
        assert_eq!(counted(1, "entry", "entries"), "1 entry");
        assert_eq!(counted(0, "entry", "entries"), "0 entries");
        assert_eq!(counted(2, "entry", "entries"), "2 entries");
    }

    #[test]
    fn a_directory_and_the_home_it_is_folded_under_are_read_as_the_host_resolves_them() {
        let store = MemoryStore::default();
        let drafts = MemoryDrafts::default();
        let ids = SequenceIds::default();
        let usage = MemoryUsage::default();
        let clock = FixedClock::at("2026-10-09T18:22:41.118204+01:00");
        let mut host = FixedHost::new(Some(atlas()), Some("/home/desk".to_owned()));
        host.link("/home/desk", "/atlas/desk");
        host.link("/srv/link", "/atlas/desk/projects/lantern");
        host.link("/srv/phone", "/atlas/phone");
        let deps = Deps::new(&store, &drafts, &ids, &clock, &host, &usage);
        for (given, held) in [
            ("/home/desk/projects/lantern", "~/projects/lantern"),
            ("/atlas/desk/projects/lantern", "~/projects/lantern"),
            ("/srv/link/case", "~/projects/lantern/case"),
            ("/home/desk", "~"),
            ("/srv/phone/case", "/atlas/phone/case"),
            ("/srv/lantern", "/srv/lantern"),
            ("~/projects/lantern", "~/projects/lantern"),
        ] {
            assert_eq!(
                deps.read().directory(given).unwrap().as_str(),
                held,
                "{given}"
            );
        }
        let Err(Failure::Usage(text)) = deps.read().directory("srv/link") else {
            panic!("a path that is not from the root is no directory");
        };
        assert!(text.starts_with("\"srv/link\": "), "{text}");
    }

    #[test]
    fn today_is_the_clock_s_day_and_the_machine_needs_a_host() {
        let store = MemoryStore::default();
        let drafts = MemoryDrafts::default();
        let ids = SequenceIds::default();
        let usage = MemoryUsage::default();
        let clock = FixedClock::at("2026-10-09T18:22:41.118204+01:00");
        let bare = FixedHost::new(None, None);
        let set_up = FixedHost::new(Some(atlas()), None);
        let deps = |host| Deps::new(&store, &drafts, &ids, &clock, host, &usage);

        assert_eq!(
            deps(&bare).read().today().unwrap(),
            Date::parse("2026-10-09").unwrap()
        );
        assert_eq!(deps(&bare).read().machine(), Err(Failure::NotSetUp));
        assert_eq!(deps(&set_up).read().machine(), Ok(atlas()));
    }
}

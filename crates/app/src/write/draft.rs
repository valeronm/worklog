use alloc::borrow::ToOwned;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use serde::Serialize;
use toml::Value;

use crate::drafts::{drafted_document, no_draft, opened, spelled};
use crate::lookup::{Lookup, draft_open};
use crate::rules::{name_is_free, referencable};
use crate::show;
use crate::write::live::open;
use crate::{Deps, DraftRef, Failure, kind_named, text, usage};
use worklog_domain::draft::{Draft, Listed};
use worklog_domain::id::DocumentId;
use worklog_domain::version::Fields;
use worklog_schema::address::Address;
use worklog_schema::{Content, Date, Entry, Fact, KindOf, Name, Topic};

pub enum New<'a> {
    Topic {
        name: &'a str,
    },
    /// `address` is `topic/name`.
    Fact {
        address: &'a str,
        idea: bool,
    },
    /// `date` is `YYYY-MM-DD`; today when absent.
    Entry {
        name: &'a str,
        date: Option<&'a str>,
    },
}

const FACT_BODY: &str = "\n\n**Why:** \n\n**How to apply:** \n";
const ENTRY_BODY: &str = "\n## What\n\n## Why\n\n## Changes\n\n## Notes\n";

pub(super) fn named(lookup: &Lookup, id: &DocumentId) -> Result<String, Failure> {
    Ok(lookup.address(id)?.unwrap_or_else(|| id.to_string()))
}

/// Refuses a name taken in its scope and an address that already has a draft; a malformed
/// name or date is a usage failure.
pub fn new(deps: &Deps, what: &New) -> Result<DraftRef, Failure> {
    let lookup = Lookup::new(deps.read().store);
    let today = deps.read().today()?;
    let mut fields = Fields::new();
    let (content, address, body) = match what {
        New::Topic { name } => {
            let name = Name::parse(name).map_err(usage)?;
            fields.insert("name".to_owned(), text(name.as_str()));
            fields.insert("summary".to_owned(), text(""));
            let address = name.to_string();
            let topic = Topic {
                name,
                former_names: Vec::new(),
                created: today,
                summary: String::new(),
                part_of: Vec::new(),
                uses: Vec::new(),
            };
            (Content::Topic(topic), address, "\n")
        }
        New::Fact { address, idea } => {
            let Address::Fact { topic, name } = Address::parse(address).map_err(usage)? else {
                return Err(usage(format!("{address}: a fact is addressed topic/name")));
            };
            let topic_id = referencable(&lookup, topic.as_str())?;
            let topic_name = named(&lookup, &topic_id)?;
            fields.insert("name".to_owned(), text(name.as_str()));
            fields.insert("topic".to_owned(), text(&topic_name));
            fields.insert("confirmed".to_owned(), today.value());
            if *idea {
                fields.insert("idea".to_owned(), Value::Boolean(true));
            }
            fields.insert("summary".to_owned(), text(""));
            let address = format!("{topic_name}/{name}");
            let fact = Fact {
                name,
                former_names: Vec::new(),
                topic: topic_id,
                created: today,
                confirmed: today,
                idea: *idea,
                summary: String::new(),
            };
            (Content::Fact(fact), address, FACT_BODY)
        }
        New::Entry { name, date } => {
            let name = Name::parse(name).map_err(usage)?;
            let date = match date {
                Some(date) => Date::parse(date).map_err(usage)?,
                None => today,
            };
            let machine = deps.read().machine()?;
            let machine_name = named(&lookup, &machine)?;
            fields.insert("name".to_owned(), text(name.as_str()));
            fields.insert("date".to_owned(), date.value());
            fields.insert("machine".to_owned(), text(&machine_name));
            fields.insert("topics".to_owned(), Value::Array(Vec::new()));
            fields.insert("summary".to_owned(), text(""));
            let address = format!("{date}-{name}");
            let entry = Entry {
                name,
                former_names: Vec::new(),
                date,
                machine,
                topics: Vec::new(),
                summary: String::new(),
            };
            (Content::Entry(entry), address, ENTRY_BODY)
        }
    };
    let id = deps.ids.mint()?;
    name_is_free(&lookup, &id, &content)?;
    for Listed { draft: open, .. } in deps.drafts.list()?.into_iter().flatten() {
        if spelled(&open.kind, &open.fields).as_deref() == Some(address.as_str()) {
            return Err(draft_open(&address));
        }
    }
    open_draft(
        deps,
        Draft::first(id, kind_named(content.kind()), fields, body.to_owned()),
    )
}

/// Writes `draft` as opened in this process's session.
pub(super) fn open_draft(deps: &Deps, mut draft: Draft) -> Result<DraftRef, Failure> {
    draft.opened_in = deps.host.session();
    let location = deps.drafts.write(&draft)?;
    Ok(DraftRef {
        document: draft.document,
        location,
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ShownDraft {
    pub document: DocumentId,
    #[serde(rename = "path")]
    pub location: String,
    pub text: String,
}

/// Refuses a claim, an ended, forked or unreadable document, and one that has a draft open.
pub fn checkout(deps: &Deps, address: &str) -> Result<ShownDraft, Failure> {
    let lookup = Lookup::new(deps.read().store);
    let target = open(deps, &lookup, address)?;
    let kind = KindOf::of(&target.head.envelope.kind)?;
    if kind == KindOf::Claim {
        return Err(Failure::at(&target.label, "a claim is never edited"));
    }
    target.unended()?;
    open_shown(deps, opened(&lookup, &target.head, kind)?, &target.label)
}

pub(super) fn open_shown(deps: &Deps, draft: Draft, label: &str) -> Result<ShownDraft, Failure> {
    let text = show::render(&draft, label)?;
    let DraftRef { document, location } = open_draft(deps, draft)?;
    Ok(ShownDraft {
        document,
        location,
        text,
    })
}

pub fn discard(deps: &Deps, address: &str) -> Result<(), Failure> {
    let lookup = Lookup::new(deps.read().store);
    let document =
        drafted_document(&deps.read(), &lookup, address)?.ok_or_else(|| no_draft(address))?;
    deps.drafts.delete(&document)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drafts::draft_for;
    use crate::testing::{
        ENDED, ENDED_FACT, TOPIC, World, fact, head, head_id, refused, topic, world,
    };
    use alloc::vec;
    use worklog_domain::ports::{DraftsRead, Store};
    use worklog_domain::testing::lamp_session;
    use worklog_domain::version::ReadError;

    fn stored(world: &World, id: &DocumentId) -> Draft {
        world.drafts.read(id).unwrap().expect("a draft")
    }

    #[test]
    fn a_new_topic_is_a_draft_of_a_name_and_a_summary() {
        let (world, _) = world();
        let deps = world.deps();
        let opened = new(&deps, &New::Topic { name: "phone" }).unwrap();
        let draft = stored(&world, &opened.document);
        assert_eq!(opened.location, world.drafts.location(&opened.document));
        assert_eq!(draft.kind.as_str(), "topic");
        assert!(draft.parents.is_empty());
        assert_eq!(
            toml::to_string(&draft.fields).unwrap(),
            "name = \"phone\"\nsummary = \"\"\n"
        );
        assert_eq!(draft.body, "\n");
    }

    #[test]
    fn a_new_fact_names_its_topic_and_confirms_today() {
        let (world, _) = world();
        let deps = world.deps();
        let opened = new(
            &deps,
            &New::Fact {
                address: "lantern/relay-pin",
                idea: false,
            },
        )
        .unwrap();
        let draft = stored(&world, &opened.document);
        assert_eq!(
            toml::to_string(&draft.fields).unwrap(),
            "name = \"relay-pin\"\ntopic = \"lantern\"\nconfirmed = 2026-10-09\nsummary = \"\"\n"
        );
        assert_eq!(draft.body, "\n\n**Why:** \n\n**How to apply:** \n");

        let idea = new(
            &deps,
            &New::Fact {
                address: "lantern/spare",
                idea: true,
            },
        )
        .unwrap();
        assert_eq!(
            toml::to_string(&stored(&world, &idea.document).fields).unwrap(),
            "name = \"spare\"\ntopic = \"lantern\"\nconfirmed = 2026-10-09\nidea = true\nsummary = \"\"\n"
        );

        let text = refused(new(
            &deps,
            &New::Fact {
                address: "unknown/relay-pin",
                idea: false,
            },
        ));
        assert!(text.contains("names no document"), "{text}");
    }

    #[test]
    fn a_new_fact_goes_under_a_forked_topic_with_a_head_that_is_not_ended() {
        let (world, lantern) = world();
        let root = head(&world, &lantern);
        for (rest, body) in [("", "left\n"), (ENDED, "right\n")] {
            let fork = worklog_domain::testing::after(
                &[&root],
                &format!("name = \"lantern\"\n{TOPIC}{rest}"),
                body,
            );
            world.store.put(&fork).unwrap();
        }
        let what = New::Fact {
            address: "lantern/relay-pin",
            idea: false,
        };
        let opened = new(&world.deps(), &what).unwrap();
        let draft = stored(&world, &opened.document);
        assert_eq!(draft.fields.get("topic"), Some(&text("lantern")));
    }

    #[test]
    fn a_new_fact_refuses_an_ended_topic() {
        let (world, lantern) = world();
        world.amend(
            &lantern,
            &format!("name = \"lantern\"\n{TOPIC}{ENDED}"),
            "\n",
        );
        let text = refused(new(
            &world.deps(),
            &New::Fact {
                address: "lantern/relay-pin",
                idea: false,
            },
        ));
        assert!(text.contains("lantern: is ended"), "{text}");
    }

    #[test]
    fn a_new_entry_is_dated_and_made_on_this_machine() {
        let (world, _) = world();
        let deps = world.deps();
        let today = new(
            &deps,
            &New::Entry {
                name: "lamp-driver",
                date: None,
            },
        )
        .unwrap();
        let draft = stored(&world, &today.document);
        assert_eq!(
            toml::to_string(&draft.fields).unwrap(),
            "name = \"lamp-driver\"\ndate = 2026-10-09\nmachine = \"desk\"\ntopics = []\nsummary = \"\"\n"
        );
        assert_eq!(
            draft.body,
            "\n## What\n\n## Why\n\n## Changes\n\n## Notes\n"
        );

        let earlier = new(
            &deps,
            &New::Entry {
                name: "lamp-driver",
                date: Some("2026-10-01"),
            },
        )
        .unwrap();
        assert_eq!(
            stored(&world, &earlier.document).fields.get("date"),
            Some(&"2026-10-01".parse::<toml::Value>().unwrap())
        );

        let result = new(
            &deps,
            &New::Entry {
                name: "lamp-driver",
                date: Some("soon"),
            },
        );
        assert!(matches!(result, Err(Failure::Usage(_))), "{result:?}");
    }

    #[test]
    fn a_new_document_refuses_a_taken_address_a_second_draft_and_a_bad_name() {
        let (world, _) = world();
        let deps = world.deps();
        let text = refused(new(&deps, &New::Topic { name: "lantern" }));
        assert!(
            text.contains("lantern: name: lantern is taken by lantern"),
            "{text}"
        );

        new(&deps, &New::Topic { name: "phone" }).unwrap();
        let text = refused(new(&deps, &New::Topic { name: "phone" }));
        assert!(text.contains("a draft of phone is open"), "{text}");

        let result = new(&deps, &New::Topic { name: "Lantern" });
        assert!(matches!(result, Err(Failure::Usage(_))), "{result:?}");
    }

    #[test]
    fn an_ended_holder_does_not_block_a_new_document() {
        let (world, lantern) = world();
        world.amend(
            &lantern,
            &format!("name = \"lantern\"\n{TOPIC}{ENDED}"),
            "\n",
        );
        assert!(new(&world.deps(), &New::Topic { name: "lantern" }).is_ok());
    }

    #[test]
    fn a_checkout_shows_names_and_hides_the_tools_fields() {
        let (world, lantern) = world();
        let relay = fact(&world, &lantern, "relay-pin", "former_names = [\"old\"]\n");
        let head = head_id(&world, &relay);
        let opened = checkout(&world.deps(), "lantern/relay-pin").unwrap();
        assert_eq!(opened.document, relay);
        let draft = stored(&world, &relay);
        assert_eq!(
            toml::to_string(&draft.fields).unwrap(),
            "name = \"relay-pin\"\ntopic = \"lantern\"\nconfirmed = 2026-09-04\nsummary = \"s\"\n"
        );
        assert_eq!(draft.parents, vec![head]);
        assert_eq!(draft.body, "The relay.\n");

        let text = refused(checkout(&world.deps(), "lantern/relay-pin"));
        assert!(
            text.contains("a draft of lantern/relay-pin is open"),
            "{text}"
        );
    }

    #[test]
    fn a_checkout_refuses_what_cannot_be_edited() {
        let (world, lantern) = world();
        fact(&world, &lantern, "old-pin", ENDED_FACT);
        let text = refused(checkout(&world.deps(), "lantern/old-pin"));
        assert!(text.contains("is ended; reopen it first"), "{text}");

        let phone = topic(&world, "phone", "");
        let root = head(&world, &phone);
        for body in ["left\n", "right\n"] {
            let fork = worklog_domain::testing::after(
                &[&root],
                &format!("name = \"phone\"\n{TOPIC}"),
                body,
            );
            world.store.put(&fork).unwrap();
        }
        let text = refused(checkout(&world.deps(), "phone"));
        assert!(text.contains("is forked"), "{text}");

        let claim = world.put(
            "claim",
            &format!("machine = \"{}\"\ntopic = \"{lantern}\"\n", world.machine()),
            "\n",
        );
        let text = refused(checkout(&world.deps(), claim.as_str()));
        assert!(text.contains("a claim is never edited"), "{text}");

        let atlas = topic(&world, "atlas", "");
        let planted = worklog_domain::testing::first(&atlas, "topic", "name = \"x\"", "\n")
            .id
            .clone();
        world
            .store
            .plant_unreadable(&atlas, planted, ReadError::Corrupt);
        let text = refused(checkout(&world.deps(), "atlas"));
        assert!(
            text.contains("holds a version this worklog cannot read"),
            "{text}"
        );
    }

    #[test]
    fn discarding_removes_the_draft_once() {
        let (world, _) = world();
        let deps = world.deps();
        let opened = new(&deps, &New::Topic { name: "phone" }).unwrap();
        discard(&deps, "phone").unwrap();
        assert_eq!(world.drafts.read(&opened.document).unwrap(), None);
        let text = refused(discard(&deps, "phone"));
        assert!(text.contains("no draft"), "{text}");
    }

    #[test]
    fn a_draft_keeps_the_session_it_was_opened_in() {
        let (mut world, _) = world();
        world.host.set_session(Some(lamp_session()));
        let lantern = checkout(&world.deps(), "lantern").unwrap();
        world.host.set_session(None);
        let phone = new(&world.deps(), &New::Topic { name: "phone" }).unwrap();
        let opened_in =
            |document: &DocumentId| world.drafts.read(document).unwrap().unwrap().opened_in;
        assert_eq!(opened_in(&lantern.document), Some(lamp_session()));
        assert_eq!(opened_in(&phone.document), None);
    }

    #[test]
    fn a_checkout_of_an_entry_shows_machine_and_topics_as_names() {
        let (world, lantern) = world();
        let driver = world.put(
            "entry",
            &format!(
                "name = \"lamp-driver\"\ndate = 2026-10-08\nmachine = \"{}\"\n\
                 topics = [\"{lantern}\"]\nsummary = \"s\"\n",
                world.machine()
            ),
            "\n",
        );
        checkout(&world.deps(), "2026-10-08-lamp-driver").unwrap();
        assert_eq!(
            toml::to_string(&stored(&world, &driver).fields).unwrap(),
            "name = \"lamp-driver\"\ndate = 2026-10-08\nmachine = \"desk\"\n\
             topics = [\"lantern\"]\nsummary = \"s\"\n"
        );
    }

    #[test]
    fn a_checkout_keeps_a_reference_to_an_unnamed_document_as_its_id() {
        let (world, lantern) = world();
        let other = world.put(
            "followup",
            &format!("created = 2026-09-04\ntopics = [\"{lantern}\"]\nsummary = \"o\"\n"),
            "\n",
        );
        let followup = world.put(
            "followup",
            &format!(
                "created = 2026-09-04\ntopics = [\"{lantern}\"]\nabout = \"{other}\"\n\
                 summary = \"f\"\n"
            ),
            "\n",
        );
        checkout(&world.deps(), followup.as_str()).unwrap();
        assert_eq!(
            toml::to_string(&stored(&world, &followup).fields).unwrap(),
            format!("topics = [\"lantern\"]\nabout = \"{other}\"\nsummary = \"f\"\n")
        );
    }

    #[test]
    fn a_draft_is_reached_by_the_address_an_ended_document_holds() {
        let (world, lantern) = world();
        let deps = world.deps();
        world.amend(
            &lantern,
            &format!("name = \"lantern\"\n{TOPIC}{ENDED}"),
            "\n",
        );
        let opened = new(&deps, &New::Topic { name: "lantern" }).unwrap();
        let lookup = world.lookup();
        let draft = draft_for(&deps.read(), &lookup, "lantern").unwrap();
        assert_eq!(draft.document, opened.document);
        discard(&deps, "lantern").unwrap();
        assert_eq!(world.drafts.read(&opened.document).unwrap(), None);
    }

    #[test]
    fn a_former_name_of_a_live_document_is_free_for_a_new_one() {
        let (world, lantern) = world();
        let deps = world.deps();
        world.amend(
            &lantern,
            &format!("name = \"lantern\"\nformer_names = [\"lamp\"]\n{TOPIC}"),
            "\n",
        );
        new(&deps, &New::Topic { name: "lamp" }).unwrap();
    }
}

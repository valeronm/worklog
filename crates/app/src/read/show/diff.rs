use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use serde::Serialize;

use super::{Resolved, Side, against_parents, held, render, resolve, resolved, shown_text, sides};
use crate::drafts::{draft_label, found_draft, no_draft, opened};
use crate::lookup::{Lookup, names_no_document};
use crate::{Failure, ReadDeps};
use worklog_domain::document::Document;
use worklog_domain::id::VersionId;
use worklog_domain::version::{Header, Version};
use worklog_schema::KindOf;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Diff {
    pub label: String,
    pub sides: Vec<Side>,
    pub after: String,
}

fn draft_text(lookup: &Lookup, version: &Version) -> Result<String, Failure> {
    let kind = KindOf::of(&version.envelope.kind)?;
    render(
        &opened(lookup, version, kind)?,
        version.envelope.document.short(),
    )
}

fn diff_draft(
    deps: &ReadDeps,
    lookup: &Lookup,
    address: &str,
    named: bool,
) -> Result<Diff, Failure> {
    let Some(draft) = found_draft(deps, lookup, address)? else {
        return Err(if named {
            no_draft(address)
        } else {
            names_no_document(address)
        });
    };
    let document = lookup.headers(&draft.document)?;
    let label = draft_label(&draft);
    Ok(Diff {
        sides: sides(lookup, &document, &draft.parents, address, |version| {
            draft_text(lookup, version)
        })?,
        after: render(&draft, &label)?,
        label,
    })
}

fn is_earlier(a: &Header, b: &Header) -> bool {
    if b.envelope.ancestors.contains(&a.id) {
        return true;
    }
    if a.envelope.ancestors.contains(&b.id) {
        return false;
    }
    (&a.envelope.written, &a.id) <= (&b.envelope.written, &b.id)
}

fn version_argument(
    lookup: &Lookup,
    address: &str,
    other: &str,
) -> Result<(Rc<Document>, VersionId), Failure> {
    match resolve(lookup, address)? {
        Resolved::Version { document, version } => Ok((lookup.headers(&document)?, version)),
        Resolved::Document(_) => Err(Failure::Usage(format!(
            "{address}: names a document; comparing with {other} takes versions"
        ))),
    }
}

/// With one address, a document's draft against the versions it started from, or a version
/// against its parents; a draft is also found by the start of its document's id and by the
/// address its fields spell, which need not be a valid one. With two, two versions, the
/// earlier on the left whichever came first.
/// A document as either of two arguments is a usage failure. Across two documents the label
/// is the later side's.
pub fn diff(deps: &ReadDeps, first: &str, second: Option<&str>) -> Result<Diff, Failure> {
    let lookup = Lookup::new(deps.store);
    let Some(second) = second else {
        let found = match resolved(&lookup, first) {
            Err(Failure::Usage(_)) => None,
            found => found?,
        };
        let Some(Resolved::Version { document, version }) = found else {
            return diff_draft(deps, &lookup, first, found.is_some());
        };
        let document = lookup.headers(&document)?;
        let version = held(&lookup, &document, &version, first)?;
        return Ok(Diff {
            label: lookup.label(&version.envelope.document)?,
            sides: against_parents(&lookup, &document, &version, first)?,
            after: shown_text(&lookup, &version)?,
        });
    };
    let (a_document, a) = version_argument(&lookup, first, second)?;
    let (b_document, b) = version_argument(&lookup, second, first)?;
    let (a, b) = (
        held(&lookup, &a_document, &a, first)?,
        held(&lookup, &b_document, &b, second)?,
    );
    let (earlier, later) = if is_earlier(&a, &b) { (a, b) } else { (b, a) };
    Ok(Diff {
        label: lookup.label(&later.envelope.document)?,
        sides: vec![Side {
            against: Some(earlier.id.clone()),
            held: true,
            before: shown_text(&lookup, &earlier)?,
        }],
        after: shown_text(&lookup, &later)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draft::checkout;
    use crate::drafts::draft_for;
    use crate::testing::{fact, fork, head, open_row, refused, stored, topic, topic_fields, world};
    use alloc::borrow::ToOwned;
    use worklog_domain::draft::Draft;
    use worklog_domain::id::DocumentId;
    use worklog_domain::ports::{Drafts, DraftsRead, Store};
    use worklog_domain::testing::{after, first, lantern};

    fn only_side(diff: &Diff) -> &Side {
        assert_eq!(diff.sides.len(), 1);
        &diff.sides[0]
    }

    #[test]
    fn a_draft_checked_out_and_left_alone_equals_what_it_started_from() {
        let (world, lantern) = world();
        let root = head(&world, &lantern);
        checkout(&world.deps(), "lantern").unwrap();
        let diff = diff(&world.deps().read(), "lantern", None).unwrap();
        assert_eq!(diff.label, "lantern");
        let side = only_side(&diff);
        assert_eq!((side.against.as_ref(), side.held), (Some(&root.id), true));
        assert_eq!(side.before, diff.after);

        let draft = world.drafts.read(&lantern).unwrap().unwrap();
        let edited = draft
            .with_text(
                &draft
                    .text()
                    .unwrap()
                    .replace("\n+++\n\n", "\n+++\nedited\n"),
            )
            .unwrap();
        world.drafts.write(&edited).unwrap();
        let diff = super::diff(&world.deps().read(), "lantern", None).unwrap();
        assert_ne!(only_side(&diff).before, diff.after);
        assert!(diff.after.ends_with("edited\n"), "{}", diff.after);
    }

    #[test]
    fn a_draft_with_references_compares_equal_to_its_stored_side() {
        let (world, lantern) = world();
        fact(&world, &lantern, "relay-pin", "");
        checkout(&world.deps(), "lantern/relay-pin").unwrap();
        let diff = diff(&world.deps().read(), "lantern/relay-pin", None).unwrap();
        let side = only_side(&diff);
        assert_eq!(side.before, diff.after);
        assert!(diff.after.contains("topic = \"lantern\""));
    }

    #[test]
    fn a_first_draft_has_nothing_to_compare_to_and_no_draft_is_refused() {
        let (world, _) = world();
        let text = refused(diff(&world.deps().read(), "lantern", None));
        assert!(text.contains("lantern: no draft"), "{text}");
        let text = refused(diff(&world.deps().read(), "nobody", None));
        assert!(text.contains("names no document"), "{text}");

        crate::draft::new(&world.deps(), &crate::draft::New::Topic { name: "phone" }).unwrap();
        let diff = diff(&world.deps().read(), "phone", None).unwrap();
        assert_eq!(diff.label, "phone");
        let side = only_side(&diff);
        assert_eq!((&side.against, side.held), (&None, true));
        assert_eq!(side.before, "");
        assert!(diff.after.contains("name = \"phone\""), "{}", diff.after);
    }

    #[test]
    fn a_diff_of_an_address_several_drafts_spell_says_so() {
        let (world, _) = world();
        let deps = world.deps();
        crate::draft::new(&deps, &crate::draft::New::Topic { name: "phone" }).unwrap();
        let phone = draft_for(&deps.read(), &world.lookup(), "phone").unwrap();
        let other = Draft::first(
            DocumentId::from_bytes([0x77; 16]),
            phone.kind.clone(),
            phone.fields.clone(),
            String::new(),
        );
        world.drafts.write(&other).unwrap();
        let text = refused(diff(&deps.read(), "phone", None));
        assert!(text.contains("phone: several drafts"), "{text}");
    }

    #[test]
    fn a_draft_is_compared_by_the_address_its_listing_shows() {
        let (world, lantern) = world();
        let deps = world.deps();
        checkout(&deps, "lantern").unwrap();
        let mut draft = world.drafts.read(&lantern).unwrap().unwrap();
        draft
            .fields
            .insert("name".to_owned(), toml::Value::from("Relay Pin"));
        world.drafts.write(&draft).unwrap();
        let listed = crate::drafts::drafts(&deps.read()).unwrap();
        assert_eq!(open_row(&listed[0]).label, "Relay Pin");

        let diff = diff(&deps.read(), &open_row(&listed[0]).label, None).unwrap();
        assert_eq!(diff.label, "Relay Pin");
        assert!(
            only_side(&diff).before.contains("name = \"lantern\""),
            "{}",
            only_side(&diff).before
        );
        assert!(
            diff.after.contains("name = \"Relay Pin\""),
            "{}",
            diff.after
        );
        let text = refused(super::diff(&deps.read(), "Lamp Pin", None));
        assert!(text.contains("Lamp Pin: names no document"), "{text}");
    }

    #[test]
    fn a_draft_spelling_no_address_is_labeled_as_its_listing_labels_it() {
        let (world, lantern) = world();
        let deps = world.deps();
        checkout(&deps, "lantern").unwrap();
        let mut draft = world.drafts.read(&lantern).unwrap().unwrap();
        draft.fields.remove("name");
        world.drafts.write(&draft).unwrap();
        let listed = crate::drafts::drafts(&deps.read()).unwrap();
        assert_eq!(open_row(&listed[0]).label, lantern.short());
        assert_eq!(
            diff(&deps.read(), "lantern", None).unwrap().label,
            lantern.short()
        );
    }

    #[test]
    fn a_version_is_compared_with_each_of_its_parents() {
        let (world, lantern) = world();
        let root = head(&world, &lantern);
        let one = fork(&world, &lantern, &topic_fields("lantern", ""));
        let joined = after(
            &[
                &stored(&world, &lantern, &one[0]),
                &stored(&world, &lantern, &one[1]),
            ],
            &topic_fields("lantern", ""),
            "joined\n",
        );
        world.store.put(&joined).unwrap();

        let diff = diff(&world.deps().read(), &joined.id.as_str()[3..13], None).unwrap();
        assert_eq!(diff.label, "lantern");
        assert_eq!(diff.sides.len(), 2);
        let mut against: Vec<&VersionId> = diff.sides.iter().flat_map(|s| &s.against).collect();
        against.sort_unstable();
        let mut parents: Vec<&VersionId> = one.iter().collect();
        parents.sort_unstable();
        assert_eq!(against, parents);
        assert!(diff.sides.iter().all(|s| s.held));
        assert!(diff.after.ends_with("joined\n"));
        assert!(diff.sides.iter().any(|s| s.before.ends_with("left\n")));

        let first_version =
            super::diff(&world.deps().read(), &root.id.as_str()[3..13], None).unwrap();
        let side = only_side(&first_version);
        assert_eq!(side.before, "");
        assert_eq!((&side.against, side.held), (&None, true));
    }

    #[test]
    fn a_parent_not_held_is_a_side_with_nothing_before_it() {
        let (world, _) = world();
        let stray = lantern();
        let root = first(&stray, "topic", &topic_fields("lantern", ""), "root\n");
        let child = after(&[&root], &topic_fields("lantern", ""), "child\n");
        world.store.put(&child).unwrap();
        let diff = diff(&world.deps().read(), &child.id.as_str()[3..13], None).unwrap();
        let side = only_side(&diff);
        assert_eq!(side.before, "");
        assert_eq!((side.against.as_ref(), side.held), (Some(&root.id), false));
    }

    #[test]
    fn two_versions_are_compared_the_earlier_on_the_left() {
        let (world, lantern) = world();
        let root = head(&world, &lantern);
        let second = world.amend(&lantern, &topic_fields("lantern", ""), "second\n");
        let (a, b) = (&root.id.as_str()[3..13], &second.as_str()[3..13]);
        for (typed_first, typed_second) in [(a, b), (b, a)] {
            let diff = diff(&world.deps().read(), typed_first, Some(typed_second)).unwrap();
            let side = only_side(&diff);
            assert_eq!((side.against.as_ref(), side.held), (Some(&root.id), true));
            assert!(side.before.ends_with("+++\n\n"), "{}", side.before);
            assert!(diff.after.ends_with("second\n"), "{}", diff.after);
        }

        let other = topic(&world, "atlas", "");
        let other = head(&world, &other);
        let diff = diff(&world.deps().read(), &other.id.as_str()[3..13], Some(a)).unwrap();
        assert_eq!(only_side(&diff).against.as_ref(), Some(&root.id));

        let usage = super::diff(&world.deps().read(), "lantern", Some(a));
        assert!(matches!(usage, Err(Failure::Usage(_))), "{usage:?}");
        let usage = super::diff(&world.deps().read(), a, Some("lantern"));
        assert!(matches!(usage, Err(Failure::Usage(_))), "{usage:?}");
    }

    #[test]
    fn a_draft_started_from_two_heads_is_compared_with_each() {
        let (world, lantern) = world();
        let heads = fork(&world, &lantern, &topic_fields("lantern", ""));
        let mut draft = Draft::of(&stored(&world, &lantern, &heads[0]));
        draft.parents = heads.clone();
        draft.fields = topic_fields("lantern", "").parse().unwrap();
        draft.body = "resolved\n".to_owned();
        world.drafts.write(&draft).unwrap();

        let diff = diff(&world.deps().read(), "lantern", None).unwrap();
        assert_eq!(diff.sides.len(), 2);
        for (side, head) in diff.sides.iter().zip(&heads) {
            assert_eq!((side.against.as_ref(), side.held), (Some(head), true));
        }
        assert!(
            diff.sides[0].before.ends_with("left\n") || diff.sides[0].before.ends_with("right\n")
        );
        assert_ne!(diff.sides[0].before, diff.sides[1].before);
        assert!(diff.after.ends_with("resolved\n"), "{}", diff.after);
    }
}

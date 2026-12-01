use alloc::borrow::ToOwned;

use crate::made::{Made, Opening};
use crate::{Deps, Partly, text};
use worklog_schema::{Job, KindOf};

pub struct NewProposal<'a> {
    pub topics: &'a [&'a str],
    pub job: Job,
    pub summary: Option<&'a str>,
    /// Taken only beside `summary`.
    pub body: Option<&'a str>,
    pub about: Option<&'a str>,
}

/// Stored at once when a summary is given, otherwise opened as a draft, as a followup is.
pub fn new_proposal(deps: &Deps, what: &NewProposal) -> Result<Made, Partly<Made>> {
    let opening = Opening::new(deps, KindOf::Proposal, what.topics, what.summary, what.body)?;
    let about = (what.about)
        .map(|about| opening.lookup.one(about))
        .transpose()?;
    let mut fields = opening.fields()?;
    fields.insert("job".to_owned(), text(what.job.word()));
    if let Some(about) = &about {
        fields.insert("about".to_owned(), text(opening.reference(about)?));
    }
    opening.make(deps, fields)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Failure;
    use crate::check::check;
    use crate::heads::read_or_skip;
    use crate::testing::{REJECTED, World, fact, head, proposal, world};
    use alloc::format;
    use alloc::string::{String, ToString};
    use alloc::vec;
    use alloc::vec::Vec;
    use worklog_domain::id::DocumentId;
    use worklog_domain::ports::DraftsRead;
    use worklog_schema::{Content, Job};

    fn stored(world: &World, id: &DocumentId) -> worklog_schema::Proposal {
        match read_or_skip(&head(world, id)).unwrap().content {
            Content::Proposal(proposal) => proposal,
            other => panic!("expected a proposal, got {other:?}"),
        }
    }

    fn plain<'a>(topics: &'a [&'a str], summary: &'a str) -> NewProposal<'a> {
        NewProposal {
            topics,
            job: Job::Hygiene,
            summary: Some(summary),
            body: None,
            about: None,
        }
    }

    #[test]
    fn a_proposal_with_a_summary_is_stored_at_once_with_its_job_and_what_it_is_about() {
        let (world, lantern) = world();
        let relay = fact(&world, &lantern, "relay", "");
        let mut what = plain(&["lantern"], "End the relay fact");
        what.about = Some("lantern/relay");
        what.body = Some("The board was rewired in [[lantern]].\n");
        let Ok(Made::Written(written)) = new_proposal(&world.deps(), &what) else {
            panic!("a proposal with a summary is stored");
        };
        let held = stored(&world, &written.document);
        assert_eq!(held.created.to_string(), "2026-10-09");
        assert_eq!(
            (held.topics, held.job, held.about),
            (vec![lantern], Job::Hygiene, Some(relay))
        );
        assert_eq!(
            head(&world, &written.document).body,
            "\nThe board was rewired in [[lantern]].\n"
        );
    }

    #[test]
    fn a_proposal_with_no_summary_opens_a_draft_naming_its_topics() {
        let (world, _) = world();
        let mut what = plain(&["lantern"], "");
        what.summary = None;
        let Ok(Made::Draft(draft)) = new_proposal(&world.deps(), &what) else {
            panic!("a proposal with no summary is drafted");
        };
        let held = world.drafts.read(&draft.document).unwrap().unwrap();
        assert_eq!(held.fields["topics"].to_string(), "[\"lantern\"]");
        assert_eq!(held.fields["job"].as_str(), Some("hygiene"));
    }

    #[test]
    fn a_proposal_drafted_about_a_document_holds_its_name() {
        let (world, lantern) = world();
        fact(&world, &lantern, "relay", "");
        let mut what = plain(&["lantern"], "");
        what.summary = None;
        what.about = Some("lantern/relay");
        let Ok(Made::Draft(draft)) = new_proposal(&world.deps(), &what) else {
            panic!("a proposal with no summary is drafted");
        };
        let held = world.drafts.read(&draft.document).unwrap().unwrap();
        assert_eq!(held.fields["about"].as_str(), Some("lantern/relay"));
    }

    #[test]
    fn a_proposal_names_a_topic_and_takes_a_body_only_beside_a_summary() {
        let (world, _) = world();
        let deps = world.deps();
        let usage = |what: &NewProposal| match new_proposal(&deps, what) {
            Err(partly) => match partly.failure {
                Failure::Usage(text) => text,
                other => panic!("{other:?}"),
            },
            Ok(made) => panic!("{made:?}"),
        };
        assert_eq!(usage(&plain(&[], "s")), "a proposal names a topic");
        let mut what = plain(&["lantern"], "s");
        what.summary = None;
        what.body = Some("b");
        assert!(usage(&what).contains("a body is given with a summary"));
    }

    #[test]
    fn a_proposal_s_link_to_an_ended_proposal_is_a_citation_and_one_to_nothing_is_noted() {
        let (world, lantern) = world();
        let earlier = proposal(&world, &[&lantern], "End the relay fact", REJECTED);
        let body = format!(
            "Raised in [[{}]]; see [[lantern/spare]].\n",
            earlier.short()
        );
        let mut what = plain(&["lantern"], "End the relay fact");
        what.body = Some(&body);
        let Ok(Made::Written(written)) = new_proposal(&world.deps(), &what) else {
            panic!("a proposal with a summary is stored");
        };
        let noted: Vec<String> = (written.stale_links.iter())
            .map(ToString::to_string)
            .collect();
        assert_eq!(noted, ["link lantern/spare: resolves to nothing"]);
        assert_eq!(check(&world.deps().read()).unwrap().notices, []);
    }
}

use alloc::rc::Rc;
use alloc::string::String;

use crate::drafts::is_drafted;
use crate::lookup::{Lookup, refuse_ended};
use crate::save::{Admitted, stepped};
use crate::{Deps, Failure, Written};
use worklog_domain::id::DocumentId;
use worklog_domain::version::{Fields, Version};
use worklog_schema::{Record, step};

pub(crate) struct Open {
    pub id: DocumentId,
    pub label: String,
    pub head: Rc<Version>,
    pub record: Record,
}

pub(crate) fn open(deps: &Deps, lookup: &Lookup, address: &str) -> Result<Open, Failure> {
    opened(deps, lookup, lookup.one(address)?)
}

pub(crate) fn opened(deps: &Deps, lookup: &Lookup, id: DocumentId) -> Result<Open, Failure> {
    let label = lookup.label(&id)?;
    let drafted = is_drafted(&deps.read(), &id)?;
    let (head, record) = lookup.writable(&id, drafted, &label)?;
    Ok(Open {
        id,
        label,
        head,
        record,
    })
}

impl Open {
    pub(crate) fn unended(&self) -> Result<(), Failure> {
        refuse_ended(&self.record, &self.label)
    }

    pub(crate) fn shown(&self) -> Fields {
        step::shown(&self.head.fields)
    }

    pub(crate) fn checked(
        &self,
        deps: &Deps,
        lookup: &Lookup,
        fields: &Fields,
        label: &str,
    ) -> Result<Admitted, Failure> {
        stepped(
            deps,
            lookup,
            &self.id,
            &self.head.envelope.kind,
            fields,
            &self.head.body,
            label,
        )
    }

    pub(crate) fn store(
        &self,
        deps: &Deps,
        lookup: &Lookup,
        fields: &Fields,
        label: &str,
    ) -> Result<Written, Failure> {
        self.checked(deps, lookup, fields, label)?.store(deps)
    }
}

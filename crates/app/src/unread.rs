//! What does not read, as every use case reports it.

use alloc::format;
use alloc::string::{String, ToString};

use serde::Serialize;

use worklog_domain::document::Unreadable;
use worklog_domain::id::VersionId;
use worklog_domain::ports::NotRead;
use worklog_domain::version::ReadError;

/// A file of the document that does not read as a version, or with no `version` the
/// document's directory, which did not list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Unread {
    pub version: Option<VersionId>,
    pub why: Why,
}

/// `text` is the reason as a person reads it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Why {
    Corrupt { text: String },
    Newer { format: u32, text: String },
    Malformed { text: String },
    Io { text: String },
    Missing { text: String },
}

impl Why {
    #[must_use]
    pub fn text(&self) -> &str {
        match self {
            Why::Corrupt { text }
            | Why::Newer { text, .. }
            | Why::Malformed { text }
            | Why::Io { text }
            | Why::Missing { text } => text,
        }
    }
}

impl From<&ReadError> for Why {
    fn from(error: &ReadError) -> Why {
        let text = error.to_string();
        match error {
            ReadError::Corrupt => Why::Corrupt { text },
            ReadError::Newer { format } => Why::Newer {
                format: *format,
                text,
            },
            ReadError::Malformed(_) => Why::Malformed { text },
            ReadError::Io(_) => Why::Io { text },
        }
    }
}

impl From<&NotRead> for Why {
    fn from(not_read: &NotRead) -> Why {
        match not_read {
            NotRead::Missing => Why::Missing {
                text: not_read.to_string(),
            },
            NotRead::Unreadable(error) => Why::from(error),
        }
    }
}

impl Unread {
    pub(crate) fn of(version: &VersionId, why: &NotRead) -> Unread {
        Unread {
            version: Some(version.clone()),
            why: Why::from(why),
        }
    }

    #[must_use]
    pub fn note(&self) -> String {
        let why = self.why.text();
        match &self.version {
            Some(version) => format!("version {} does not read: {why}", version.short()),
            None => format!("its directory does not list: {why}"),
        }
    }

    #[must_use]
    pub(crate) fn finding(&self) -> String {
        match &self.version {
            Some(version) => format!("{}: {}", version.short(), self.why.text()),
            None => self.note(),
        }
    }
}

impl From<&Unreadable> for Unread {
    fn from(file: &Unreadable) -> Unread {
        Unread {
            version: file.version.clone(),
            why: Why::from(&file.why),
        }
    }
}

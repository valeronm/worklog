use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::PathBuf;

use worklog_domain::draft::{Draft, Listed};
use worklog_domain::id::DocumentId;
use worklog_domain::ports::{BrokenDraft, Drafts, DraftsRead, StoreError};

use super::clock::stamp_at;
use super::{files, io_error, optional, replace};

pub struct FsDrafts {
    dir: PathBuf,
}

const TEXT: &str = ".md";
const ORIGIN: &str = ".origin.toml";

impl FsDrafts {
    #[must_use]
    pub fn new(dir: PathBuf) -> FsDrafts {
        FsDrafts { dir }
    }

    fn text(&self, document: &DocumentId) -> PathBuf {
        self.dir.join(format!("{document}{TEXT}"))
    }

    fn origin(&self, document: &DocumentId) -> PathBuf {
        self.dir.join(format!("{document}{ORIGIN}"))
    }
}

impl FsDrafts {
    fn listed(&self, document: &DocumentId) -> Result<Option<Listed>, StoreError> {
        let path = self.text(document);
        let Some(mut file) = optional(&path, File::open(&path))? else {
            return Ok(None);
        };
        let mut text = String::new();
        file.read_to_string(&mut text)
            .map_err(|e| io_error(&path, &e))?;
        let touched = (file.metadata().and_then(|metadata| metadata.modified()))
            .map_err(|e| io_error(&path, &e))?;
        let origin_path = self.origin(document);
        let origin =
            optional(&origin_path, fs::read_to_string(&origin_path))?.ok_or_else(|| {
                StoreError::io(
                    origin_path.display(),
                    "missing, so what the draft started from is unknown",
                )
            })?;
        let draft = Draft::read(document.clone(), &origin, &text)
            .map_err(|e| StoreError::io(path.display(), e))?;
        let touched = stamp_at(touched).ok_or_else(|| {
            StoreError::io(
                path.display(),
                "its modification time is outside the years 0 to 9999",
            )
        })?;
        Ok(Some(Listed { draft, touched }))
    }
}

impl DraftsRead for FsDrafts {
    fn read(&self, document: &DocumentId) -> Result<Option<Draft>, StoreError> {
        Ok(self.listed(document)?.map(|listed| listed.draft))
    }

    fn list(&self) -> Result<Vec<Result<Listed, BrokenDraft>>, StoreError> {
        let mut drafts = Vec::new();
        for document in self.documents()? {
            match self.listed(&document) {
                Ok(listed) => drafts.extend(listed.map(Ok)),
                Err(error) => drafts.push(Err(BrokenDraft { document, error })),
            }
        }
        Ok(drafts)
    }

    fn documents(&self) -> Result<BTreeSet<DocumentId>, StoreError> {
        let documents = files(&self.dir)?.into_iter().filter_map(|name| {
            (name.strip_suffix(TEXT)).and_then(|stem| DocumentId::parse(stem).ok())
        });
        Ok(documents.collect())
    }

    fn location(&self, document: &DocumentId) -> String {
        self.text(document).display().to_string()
    }
}

impl Drafts for FsDrafts {
    fn write(&self, draft: &Draft) -> Result<String, StoreError> {
        let path = self.text(&draft.document);
        let text = draft
            .text()
            .map_err(|e| StoreError::io(path.display(), e))?;
        // A text without an origin is refused, where an origin without a
        // text reads as no draft.
        let origin = self.origin(&draft.document);
        replace(&origin, draft.origin().as_bytes(), None, true)?;
        replace(&path, text.as_bytes(), None, true)?;
        Ok(self.location(&draft.document))
    }

    fn delete(&self, document: &DocumentId) -> Result<(), StoreError> {
        for path in [self.text(document), self.origin(document)] {
            optional(&path, fs::remove_file(&path))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::*;
    use crate::fs::RandomIds;
    use crate::fs::clock::HOURS_TO_YEAR_10000;
    use worklog_domain::testing::{LANTERN, drafts_contract, first, lantern};

    fn scratch() -> (tempfile::TempDir, FsDrafts) {
        let dir = tempfile::tempdir().unwrap();
        let drafts = FsDrafts::new(dir.path().join("drafts"));
        (dir, drafts)
    }

    fn draft() -> Draft {
        Draft::of(&first(&lantern(), "fact", "name = \"relay\"", "first\n"))
    }

    #[test]
    fn the_directory_drafts_keep_the_contract() {
        let (_dir, drafts) = scratch();
        drafts_contract(&drafts, &RandomIds);
    }

    #[test]
    fn a_draft_is_a_text_to_edit_and_an_origin_beside_it() {
        let (dir, drafts) = scratch();
        let draft = draft();
        let location = drafts.write(&draft).unwrap();
        let text = dir.path().join("drafts").join(format!("{LANTERN}.md"));
        assert_eq!(location, text.display().to_string());
        assert_eq!(fs::read_to_string(&text).unwrap(), draft.text().unwrap());
        let origin = dir
            .path()
            .join("drafts")
            .join(format!("{LANTERN}.origin.toml"));
        assert_eq!(fs::read_to_string(origin).unwrap(), draft.origin());

        fs::write(&text, "+++\nname = \"relay-pin\"\n+++\nsecond\n").unwrap();
        let edited = drafts.read(&draft.document).unwrap().unwrap();
        assert_eq!(edited.body, "second\n");
        assert_eq!(edited.parents, draft.parents);
        let modified = fs::metadata(&text).unwrap().modified().unwrap();
        let listed = drafts.list().unwrap().remove(0).unwrap();
        assert_eq!(Some(listed.touched), stamp_at(modified));
    }

    #[test]
    fn a_text_without_its_origin_is_refused_and_listed_broken_and_an_origin_alone_is_no_draft() {
        let (_dir, drafts) = scratch();
        let draft = draft();
        drafts.write(&draft).unwrap();
        let origin = drafts.origin(&draft.document);
        let kept = fs::read_to_string(&origin).unwrap();
        fs::remove_file(&origin).unwrap();
        let refused = drafts.read(&draft.document).unwrap_err();
        assert!(refused.to_string().contains("origin.toml"), "{refused}");
        let broken = BrokenDraft {
            document: draft.document.clone(),
            error: refused.clone(),
        };
        assert_eq!(drafts.list().unwrap(), [Err(broken)]);
        let held = BTreeSet::from([draft.document.clone()]);
        assert_eq!(drafts.documents().unwrap(), held);

        fs::write(&origin, kept).unwrap();
        fs::remove_file(drafts.text(&draft.document)).unwrap();
        assert_eq!(drafts.read(&draft.document).unwrap(), None);
        assert!(drafts.list().unwrap().is_empty());
        assert!(drafts.documents().unwrap().is_empty());
    }

    // A file system that holds no time past the year 9999 clamps it or refuses it.
    fn touched_at(path: &std::path::Path, time: SystemTime) -> bool {
        let file = File::options().write(true).open(path).unwrap();
        file.set_modified(time).is_ok() && file.metadata().unwrap().modified().unwrap() == time
    }

    #[test]
    fn a_draft_touched_outside_the_years_a_stamp_holds_is_listed_broken() {
        let (_dir, drafts) = scratch();
        let draft = draft();
        drafts.write(&draft).unwrap();
        let year_10000 = SystemTime::UNIX_EPOCH + Duration::from_hours(HOURS_TO_YEAR_10000);
        if !touched_at(&drafts.text(&draft.document), year_10000) {
            return;
        }
        let listed = drafts.list().unwrap();
        let [Err(broken)] = &listed[..] else {
            panic!("{listed:?}");
        };
        assert_eq!(broken.document, draft.document);
        let refused = broken.error.to_string();
        assert!(refused.contains(&format!("{LANTERN}.md")), "{refused}");
        assert!(refused.contains("modification time"), "{refused}");
    }

    #[test]
    fn a_text_a_session_broke_is_refused_with_where_it_is() {
        let (_dir, drafts) = scratch();
        let draft = draft();
        drafts.write(&draft).unwrap();
        fs::write(drafts.text(&draft.document), "name: relay\n").unwrap();
        let refused = drafts.read(&draft.document).unwrap_err().to_string();
        assert!(refused.contains(&format!("{LANTERN}.md")), "{refused}");
        assert!(refused.contains("no opening fence"), "{refused}");
    }

    #[test]
    fn a_draft_with_no_text_writes_nothing() {
        let (dir, drafts) = scratch();
        let mut draft = draft();
        draft
            .fields
            .insert("note".into(), "before\n+++\nafter".into());
        let refused = drafts.write(&draft).unwrap_err().to_string();
        assert!(refused.contains("+++"), "{refused}");
        assert!(!dir.path().join("drafts").exists());
    }
}

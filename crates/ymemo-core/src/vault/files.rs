//! Files on a memo: a document, a spreadsheet, whatever is not a picture on the note.

use anyhow::{bail, Result};
use ymemo_i18n::t;

use crate::{AttachedFile, MAX_FILE_BYTES};

use super::doc::{delete_entry, entry_or_create, put_i64_if_changed, put_str_if_changed};
use super::Vault;

impl Vault {
    /// Puts a file on a memo. The bytes go to the blob store the way a photo's do.
    pub fn attach_file(&mut self, memo_id: &str, data: &[u8], name: &str) -> Result<AttachedFile> {
        check_size(data.len() as u64)?;
        // Another device can delete the memo while a file is being chosen.
        if self.store.get(memo_id)?.is_none() {
            bail!(t!("core.memo_not_found", id = memo_id));
        }
        let file = AttachedFile {
            id: uuid::Uuid::new_v4().to_string(),
            memo_id: memo_id.to_string(),
            hash: self.blobs.put(data)?,
            name: name.to_string(),
            size: data.len() as i64,
            created_at: crate::now_millis(),
        };
        self.write_file(&file)?;
        Ok(file)
    }

    /// Takes a file off its memo and hands it back, for [`Vault::restore_file`].
    pub fn remove_file(&mut self, id: &str) -> Result<Option<AttachedFile>> {
        let Some(file) = self.store.get_file(id)? else { return Ok(None) };
        if delete_entry(&mut self.doc, "files", id)? {
            self.append_local_change()?;
        }
        self.store.delete_file_record(id)?;
        Ok(Some(file))
    }

    /// Puts back a file [`Vault::remove_file`] took away; its blob never went.
    pub fn restore_file(&mut self, file: &AttachedFile) -> Result<()> {
        self.write_file(file)
    }

    fn write_file(&mut self, f: &AttachedFile) -> Result<()> {
        let obj = entry_or_create(&mut self.doc, "files", &f.id)?;
        put_str_if_changed(&mut self.doc, &obj, "memo_id", &f.memo_id)?;
        put_str_if_changed(&mut self.doc, &obj, "hash", &f.hash)?;
        put_str_if_changed(&mut self.doc, &obj, "name", &f.name)?;
        put_i64_if_changed(&mut self.doc, &obj, "size", f.size)?;
        put_i64_if_changed(&mut self.doc, &obj, "created_at", f.created_at)?;
        self.append_local_change()?;
        self.store.upsert_file(f)
    }
}

/// Refuses a file over [`MAX_FILE_BYTES`]. For a caller to ask before reading it, too.
pub fn check_size(bytes: u64) -> Result<()> {
    if bytes > MAX_FILE_BYTES {
        bail!(t!("core.file_too_large", limit = MAX_FILE_BYTES / (1024 * 1024)));
    }
    Ok(())
}

//! Everything in the vault as plain files, for leaving with.
//!
//! The vault is encrypted and the cache is a disposable view, so without this there was no
//! way to get one's own writing out short of copying memos one at a time — not for a backup
//! that does not depend on this app, and not for moving to another one. The result is a zip
//! of one Markdown file per memo, laid out in the vault's folders, with each memo's photos
//! and files beside it and linked from the end of its text.
//!
//! **What comes out is plaintext.** It is written only where the user asks for it and never
//! synced; SECURITY.md says so.
//!
//! The zip is written here rather than through a crate: the files are stored, not
//! compressed (the photos are JPEG and PNG already, and the text is small), which leaves a
//! format simple enough that a dependency would be most of the code.

use std::collections::{HashMap, HashSet};
use std::io::{self, Write};

use anyhow::Result;
use ymemo_i18n::t;

use crate::blob::BlobStore;
use crate::vault::Vault;
use crate::{group_children, Memo};

/// What an export is made of: the writing, and which photos and files go beside it. Those are read one at
/// a time as it is written, on any thread; all at once they took as much memory as the vault.
pub struct Export {
    memos: Vec<MemoFile>,
    blobs: BlobStore,
}

struct MemoFile {
    /// The path in the zip, without `.md`.
    path: String,
    text: String,
    modified: i64,
    beside: Vec<Beside>,
}

struct Beside {
    hash: String,
    path: String,
    /// The line in the memo's text that leads to it.
    link: String,
}

impl Export {
    /// Everything sits under one top-level directory named after the vault, so unpacking it
    /// does not scatter memos across whatever folder it lands in.
    pub fn of(vault: &Vault) -> Result<Self> {
        Ok(Self { memos: memo_files(vault)?, blobs: vault.blobs() })
    }

    /// Writes the zip. A photo or file whose blob has not arrived yet, or does not open, is left out
    /// rather than failing the whole export.
    pub fn write_to(&self, out: impl Write) -> Result<()> {
        let mut zip = ZipWriter::new(out);
        for memo in &self.memos {
            let mut links = Vec::new();
            for file in &memo.beside {
                let Ok(bytes) = self.blobs.get(&file.hash) else { continue };
                zip.add(&file.path, &bytes, memo.modified)?;
                links.push(file.link.as_str());
            }
            let mut text = memo.text.clone();
            if !links.is_empty() {
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                text.push('\n');
                text.push_str(&links.join("\n"));
                text.push('\n');
            }
            zip.add(&format!("{}.md", memo.path), text.as_bytes(), memo.modified)?;
        }
        Ok(zip.finish()?)
    }
}

fn memo_files(vault: &Vault) -> Result<Vec<MemoFile>> {
    let store = vault.store();
    let root = match safe_name(&vault.name()) {
        name if name.is_empty() => "Ymemo".to_string(),
        name => name,
    };

    // Each folder's path, walked down from the top so a cycle or a missing parent (which
    // `group_children` already lifts to the top level) cannot loop.
    let groups = store.list_groups()?;
    let children = group_children(&groups);
    let mut folder_path: HashMap<String, String> = HashMap::new();
    let mut taken: HashMap<String, HashSet<String>> = HashMap::new();
    let mut stack = vec![(String::new(), root.clone())];
    while let Some((id, path)) = stack.pop() {
        for g in children.get(&id).map(Vec::as_slice).unwrap_or_default() {
            // A name made only of dots or spaces leaves nothing to call the folder.
            let name = match safe_name(&g.name) {
                name if name.is_empty() => t!("core.export_untitled"),
                name => name,
            };
            let name = unique(&mut taken, &path, &name, "");
            let child = format!("{path}/{name}");
            folder_path.insert(g.id.clone(), child.clone());
            stack.push((g.id.clone(), child));
        }
        folder_path.entry(id).or_insert(path);
    }

    let mut files = Vec::new();
    let mut memos = store.list()?;
    memos.sort_by(|a, b| a.order_key.cmp(&b.order_key).then_with(|| a.id.cmp(&b.id)));
    for memo in &memos {
        let dir = folder_path.get(&memo.group_id).unwrap_or(&root).clone();
        let base = unique(&mut taken, &dir, &memo_name(memo), ".md");
        let mut beside = Vec::new();
        for (i, a) in store.attachments_of(&memo.id)?.into_iter().enumerate() {
            if !vault.has_blob(&a.hash) {
                continue;
            }
            let ext = extension(&a.name, &a.mime);
            let file = unique(&mut taken, &dir, &format!("{base} {}", i + 1), &format!(".{ext}"));
            beside.push(Beside {
                path: format!("{dir}/{file}.{ext}"),
                link: format!("![{}](<{file}.{ext}>)", a.name.replace(['[', ']'], "")),
                hash: a.hash,
            });
        }
        // A file keeps the name it came with; only a photo's says nothing.
        for f in store.files_of(&memo.id)? {
            if !vault.has_blob(&f.hash) {
                continue;
            }
            let (stem, ext) = split_name(&f.name);
            let file = unique(&mut taken, &dir, &stem, &ext);
            beside.push(Beside {
                path: format!("{dir}/{file}{ext}"),
                link: format!("[{}](<{file}{ext}>)", f.name.replace(['[', ']'], "")),
                hash: f.hash,
            });
        }
        let (path, text) = (format!("{dir}/{base}"), full_text(memo));
        files.push(MemoFile { path, text, modified: memo.updated_at, beside });
    }
    Ok(files)
}

/// What goes in a memo's file. The title is the file's name; where that cannot say it all, it
/// is written above the text too.
fn full_text(memo: &Memo) -> String {
    let title = memo.title.trim();
    let said = title == safe_name(title) || memo.body.lines().next().is_some_and(|l| l.trim() == title);
    if said {
        memo.body.clone()
    } else {
        format!("# {title}\n\n{}", memo.body)
    }
}

/// A file name for a memo: its title, or its first line, or the word for "untitled".
fn memo_name(memo: &Memo) -> String {
    let title = if memo.title.trim().is_empty() {
        crate::title::title_line(&memo.body, memo.markdown)
    } else {
        &memo.title
    };
    match safe_name(title) {
        name if name.is_empty() => t!("core.export_untitled"),
        name => name,
    }
}

/// A file's name as what stands before its extension and the extension, dot and all, both safe.
fn split_name(name: &str) -> (String, String) {
    let safe = file_name(name);
    match safe.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && ext.len() <= 16 => (stem.into(), format!(".{ext}")),
        _ => (safe, String::new()),
    }
}

/// What a file brought from another system may be called on this one, its extension kept when
/// the name has to be cut.
pub fn file_name(name: &str) -> String {
    let name = name.trim();
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() && ext.len() <= 16 => (stem, safe_name(ext)),
        _ => (name, String::new()),
    };
    let stem = match safe_name(stem) {
        stem if stem.is_empty() => t!("core.export_untitled"),
        stem => stem,
    };
    if ext.is_empty() { stem } else { format!("{stem}.{ext}") }
}

/// `name` made safe as one path component on Windows, macOS and Linux alike: the characters
/// any of them refuses become `_`, surrounding dots and spaces go (Windows drops a trailing
/// one silently, and a leading dot hides the file), and it is cut to 80 characters and 200
/// bytes — Linux allows 255 bytes, and a number and an extension still have to fit.
fn safe_name(name: &str) -> String {
    let mut bytes = 0;
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { '_' } else { c })
        .take(80)
        .take_while(|c| {
            bytes += c.len_utf8();
            bytes <= 200
        })
        .collect();
    let trimmed = cleaned.trim_matches(|c: char| c == '.' || c.is_whitespace());
    // Names Windows reserves for devices, whatever the extension.
    let stem = trimmed.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        format!("_{trimmed}")
    } else {
        trimmed.to_string()
    }
}

/// `name`, or `name (2)`, `name (3)` … — the first not yet used in `dir` with `ext`.
/// Compared without case, since two names differing only in case are one file on Windows
/// and macOS.
fn unique(taken: &mut HashMap<String, HashSet<String>>, dir: &str, name: &str, ext: &str) -> String {
    let used = taken.entry(dir.to_string()).or_default();
    let mut candidate = name.to_string();
    let mut n = 2;
    while !used.insert(format!("{candidate}{ext}").to_lowercase()) {
        candidate = format!("{name} ({n})");
        n += 1;
    }
    candidate
}

/// A photo's file extension, from its original name, else its type, else a generic one.
fn extension(name: &str, mime: &str) -> String {
    if let Some((_, ext)) = name.rsplit_once('.') {
        if (1..=5).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric()) {
            return ext.to_ascii_lowercase();
        }
    }
    match mime {
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/heic" => "heic",
        _ => "bin",
    }
    .to_string()
}

/// A zip of stored (uncompressed) files. Names are UTF-8 and flagged as such, so Korean
/// file names come out as written.
struct ZipWriter<W> {
    out: W,
    written: u64,
    central: Vec<u8>,
    count: u64,
}

impl<W: Write> ZipWriter<W> {
    fn new(out: W) -> Self {
        Self { out, written: 0, central: Vec::new(), count: 0 }
    }

    fn put(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.written += bytes.len() as u64;
        self.out.write_all(bytes)
    }

    fn add(&mut self, path: &str, data: &[u8], modified_ms: i64) -> io::Result<()> {
        let name = path.as_bytes();
        let crc = crc32(data);
        let (time, date) = dos_time(modified_ms);
        let offset = self.written;
        // Past 4 GB the offset does not fit its field and goes in an extra one (zip64).
        let far = offset >= u32::MAX as u64;
        let size = u32::try_from(data.len()).map_err(io::Error::other)?;
        // Version 2.0 (4.5 for zip64), bit 11 = UTF-8 names, method 0 = stored.
        let version = if far { 45u16 } else { 20 };
        let common = |extra: u16| {
            let mut buf = Vec::with_capacity(26);
            buf.extend_from_slice(&version.to_le_bytes());
            buf.extend_from_slice(&0x0800u16.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(&time.to_le_bytes());
            buf.extend_from_slice(&date.to_le_bytes());
            buf.extend_from_slice(&crc.to_le_bytes());
            buf.extend_from_slice(&size.to_le_bytes());
            buf.extend_from_slice(&size.to_le_bytes());
            buf.extend_from_slice(&(name.len() as u16).to_le_bytes());
            buf.extend_from_slice(&extra.to_le_bytes()); // extra field length
            buf
        };

        self.put(&0x0403_4b50u32.to_le_bytes())?;
        self.put(&common(0))?;
        self.put(name)?;
        self.put(data)?;

        self.central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        // Made by: Unix (3). With MS-DOS here, the unzip most Linux systems ship
        // ignores the UTF-8 flag and runs the names through an OEM code page, so every Korean
        // file name came out garbled (measured with Ubuntu's unzip 6.0; bsdtar and Python
        // were fine). Unix also makes the external attributes a file mode.
        self.central.extend_from_slice(&((3u16 << 8) | version).to_le_bytes());
        self.central.extend_from_slice(&common(if far { 12 } else { 0 }));
        self.central.extend_from_slice(&0u16.to_le_bytes()); // comment length
        self.central.extend_from_slice(&0u16.to_le_bytes()); // disk number
        self.central.extend_from_slice(&0u16.to_le_bytes()); // internal attributes
        self.central.extend_from_slice(&(0o100644u32 << 16).to_le_bytes()); // rw-r--r--
        self.central.extend_from_slice(&capped(offset).to_le_bytes());
        self.central.extend_from_slice(name);
        if far {
            self.central.extend_from_slice(&1u16.to_le_bytes()); // the zip64 field
            self.central.extend_from_slice(&8u16.to_le_bytes());
            self.central.extend_from_slice(&offset.to_le_bytes());
        }
        self.count += 1;
        Ok(())
    }

    fn finish(mut self) -> io::Result<()> {
        let offset = self.written;
        let central = std::mem::take(&mut self.central);
        let size = central.len() as u64;
        self.put(&central)?;
        let end = self.written;
        if offset >= u32::MAX as u64 || size >= u32::MAX as u64 || self.count >= u16::MAX as u64 {
            self.put(&0x0606_4b50u32.to_le_bytes())?;
            self.put(&44u64.to_le_bytes())?; // the rest of this record
            self.put(&((3u16 << 8) | 45).to_le_bytes())?;
            self.put(&45u16.to_le_bytes())?;
            self.put(&[0; 8])?; // this disk, disk with the directory
            for n in [self.count, self.count, size, offset] {
                self.put(&n.to_le_bytes())?;
            }
            self.put(&0x0706_4b50u32.to_le_bytes())?; // where that record is
            self.put(&0u32.to_le_bytes())?;
            self.put(&end.to_le_bytes())?;
            self.put(&1u32.to_le_bytes())?;
        }
        let count = u16::try_from(self.count).unwrap_or(u16::MAX);
        self.put(&0x0605_4b50u32.to_le_bytes())?;
        self.put(&[0; 4])?; // this disk, disk with the directory
        self.put(&count.to_le_bytes())?;
        self.put(&count.to_le_bytes())?;
        self.put(&capped(size).to_le_bytes())?;
        self.put(&capped(offset).to_le_bytes())?;
        self.put(&0u16.to_le_bytes())?; // comment length
        self.out.flush()
    }
}

/// `n` for a field of the old format; all ones where it does not fit, for the zip64 one.
fn capped(n: u64) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// MS-DOS time and date, in local time, as zip stores a file's modification time.
fn dos_time(ms: i64) -> (u16, u16) {
    use chrono::{Datelike, Local, TimeZone, Timelike};
    let Some(t) = Local.timestamp_millis_opt(ms).single() else { return (0, 0x21) };
    if t.year() < 1980 {
        return (0, 0x21); // 1980-01-01, the format's epoch
    }
    let time = ((t.hour() << 11) | (t.minute() << 5) | (t.second() / 2)) as u16;
    let date = ((((t.year() - 1980) as u32) << 9) | (t.month() << 5) | t.day()) as u16;
    (time, date)
}

/// CRC-32 (IEEE), the checksum zip keeps for every file.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    fn markdown_zip(vault: &Vault) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        Export::of(vault)?.write_to(&mut out)?;
        Ok(out)
    }
    use crate::{Group, Store};

    #[test]
    fn crc32_matches_the_standard_check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn names_are_made_safe_everywhere() {
        assert_eq!(safe_name("a/b:c?"), "a_b_c_");
        assert_eq!(safe_name("  .hidden. "), "hidden");
        assert_eq!(safe_name("con"), "_con");
        assert_eq!(safe_name("com1.txt"), "_com1.txt");
        assert_eq!(safe_name("회의록"), "회의록");
        assert_eq!(safe_name(&"a".repeat(200)).len(), 80);
        assert_eq!(safe_name(&"가".repeat(200)).len(), 198);
    }

    #[test]
    fn a_long_file_name_keeps_its_extension() {
        assert_eq!(file_name("../../a.pdf"), "_.._a.pdf");
        assert!(file_name(&format!("{}.pdf", "가".repeat(200))).ends_with("가.pdf"));
        assert_eq!(file_name("README"), "README");
        assert_eq!(file_name(".env"), "env");
        assert_eq!(file_name("con.txt"), "_con.txt");
        assert_eq!(file_name("a. "), "a");
    }

    /// Read back by another program where there is one: ours would share its mistakes. Not on
    /// Windows, which writes the hole out.
    #[cfg(unix)]
    #[test]
    fn past_four_gigabytes_and_65535_files_the_zip_still_opens() {
        let path = std::env::temp_dir().join(format!("ymemo-zip64-{}.zip", uuid::Uuid::new_v4()));
        let mut file = std::fs::File::create(&path).unwrap();
        // The first file's data is a hole; only its place in the zip matters here.
        let start = u32::MAX as u64 + 10;
        std::io::Seek::seek(&mut file, std::io::SeekFrom::Start(start)).unwrap();
        let mut zip = ZipWriter::new(std::io::BufWriter::new(file));
        zip.written = start;
        for i in 0..70_000 {
            zip.add(&format!("메모 {i}.md"), format!("{i}").as_bytes(), 0).unwrap();
        }
        zip.finish().unwrap();
        let script = "import sys,zipfile; z=zipfile.ZipFile(sys.argv[1]); \
                      print(len(z.namelist()), z.read('메모 69999.md').decode())";
        let read = std::process::Command::new("python3").args(["-c", script]).arg(&path).output();
        std::fs::remove_file(&path).ok();
        if let Ok(read) = read {
            assert_eq!(String::from_utf8_lossy(&read.stdout).trim(), "70000 69999", "{read:?}");
        }
    }

    #[test]
    fn repeated_names_are_numbered() {
        let mut taken = HashMap::new();
        assert_eq!(unique(&mut taken, "d", "메모", ".md"), "메모");
        assert_eq!(unique(&mut taken, "d", "메모", ".md"), "메모 (2)");
        // Case differs only: the same file on Windows.
        assert_eq!(unique(&mut taken, "d", "Note", ".md"), "Note");
        assert_eq!(unique(&mut taken, "d", "note", ".md"), "note (2)");
        // Another folder is another namespace.
        assert_eq!(unique(&mut taken, "e", "메모", ".md"), "메모");
    }

    /// Every file in the zip, by name, read back from its central directory.
    fn entries(zip: &[u8]) -> HashMap<String, Vec<u8>> {
        let end = zip.len() - 22;
        assert_eq!(&zip[end..end + 4], &0x0605_4b50u32.to_le_bytes());
        let count = u16::from_le_bytes([zip[end + 10], zip[end + 11]]) as usize;
        let mut at = u32::from_le_bytes(zip[end + 16..end + 20].try_into().unwrap()) as usize;
        let mut out = HashMap::new();
        for _ in 0..count {
            let field = |o: usize| u32::from_le_bytes(zip[at + o..at + o + 4].try_into().unwrap());
            let crc = field(16);
            let size = field(20) as usize;
            let name_len = u16::from_le_bytes([zip[at + 28], zip[at + 29]]) as usize;
            let local = field(42) as usize;
            let name = String::from_utf8(zip[at + 46..at + 46 + name_len].to_vec()).unwrap();
            let data_at = local + 30 + name_len;
            let data = zip[data_at..data_at + size].to_vec();
            assert_eq!(crc32(&data), crc, "{name}");
            out.insert(name, data);
            at += 46 + name_len;
        }
        out
    }

    #[test]
    fn the_vault_comes_out_as_folders_of_markdown() {
        let dir = std::env::temp_dir().join(format!("ymemo-export-{}", uuid::Uuid::new_v4()));
        let mut v = Vault::create(dir.join("vault"), b"pw", Store::open_in_memory().unwrap()).unwrap();
        v.set_name("집").unwrap();
        let work = Group::new("업무");
        v.upsert_group(&work).unwrap();
        let mut inner = Group::new("회의");
        inner.parent_id = work.id.clone();
        v.upsert_group(&inner).unwrap();

        let mut a = Memo::new("장보기", "장보기\n- 우유");
        a.group_id = work.id.clone();
        v.upsert(&a).unwrap();
        // Named as the list names it, not "```sh".
        assert_eq!(memo_name(&Memo::new("", "```sh\nls -l\n```")), "ls -l");
        let mut b = Memo::new("", "");
        b.group_id = inner.id.clone();
        v.upsert(&b).unwrap();
        // A folder whose name has nothing in it a file system would take.
        let dots = Group::new("...");
        v.upsert_group(&dots).unwrap();
        let mut c = Memo::new("점", "점");
        c.group_id = dots.id.clone();
        v.upsert(&c).unwrap();
        // Same title as another memo in the same place.
        v.upsert(&Memo::new("할 일", "할 일\n1")).unwrap();
        v.upsert(&Memo::new("할 일", "할 일\n2")).unwrap();
        let photo = b"\x89PNG not really";
        v.attach(&a.id, photo, "사진.png", "image/png", 10, 10).unwrap();

        v.attach_file(&a.id, b"pdf", "표/견적.pdf").unwrap();

        let files = entries(&markdown_zip(&v).unwrap());
        let text = |k: &str| String::from_utf8(files[k].clone()).unwrap();
        assert!(text("집/업무/장보기.md").contains("\n[표/견적.pdf](<표_견적.pdf>)"));
        assert_eq!(files["집/업무/표_견적.pdf"], b"pdf");
        assert!(text("집/업무/장보기.md").starts_with("장보기\n- 우유"));
        assert!(text("집/업무/장보기.md").contains("![사진.png](<장보기 1.png>)"));
        assert_eq!(files["집/업무/장보기 1.png"], photo);
        assert_eq!(text(&format!("집/업무/회의/{}.md", t!("core.export_untitled"))), "");
        assert!(files.contains_key("집/할 일.md"));
        assert!(files.contains_key("집/할 일 (2).md"));
        assert!(files.contains_key(&format!("집/{}/점.md", t!("core.export_untitled"))));
        assert_eq!(files.len(), 7);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file name has less room than a title and refuses some of its characters.
    #[test]
    fn a_title_the_file_name_cannot_hold_is_in_the_text() {
        let dir = std::env::temp_dir().join(format!("ymemo-export-{}", uuid::Uuid::new_v4()));
        let mut v = Vault::create(dir.join("vault"), b"pw", Store::open_in_memory().unwrap()).unwrap();
        let long = "가".repeat(120);
        v.upsert(&Memo::new(long.as_str(), "본문")).unwrap();
        v.upsert(&Memo::new("9/3 회의?", "본문")).unwrap();
        v.upsert(&Memo::new("그대로", "본문")).unwrap();
        v.upsert(&Memo::new("a/b", "a/b\n본문")).unwrap();
        let mut texts: Vec<String> = entries(&markdown_zip(&v).unwrap())
            .into_values()
            .map(|b| String::from_utf8(b).unwrap())
            .collect();
        texts.sort();
        let mut want =
            [format!("# {long}\n\n본문"), "# 9/3 회의?\n\n본문".into(), "본문".into(), "a/b\n본문".into()];
        want.sort();
        assert_eq!(texts, want);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

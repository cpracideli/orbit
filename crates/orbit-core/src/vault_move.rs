//! Moving a note or a folder inside its vault, with the links of the notes kept working.
//!
//! [`VaultMove`] is the move itself and never writes over what is already there. [`LinkFixer`]
//! compares what each link meant before the move with what it means after it, and rewrites only
//! the ones that would point somewhere else, in the form they were written.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::notes::{normalize_link_target, strip_md_extension, vault_paths_equal, VaultIndex};

/// A note or folder that changes place inside one vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultMove {
    /// Root of the vault, as in [`VaultIndex::vaults`].
    pub vault: PathBuf,
    /// Path inside the vault before the move, with `/`.
    pub from: String,
    /// Path inside the vault after the move, with `/`.
    pub to: String,
}

impl VaultMove {
    /// `item` going into `folder` with the same name. `None` when it is already there, when the
    /// folder is the item or is inside it, or when one of them is not in `vault`.
    pub fn into_folder(vault: &Path, item: &Path, folder: &Path) -> Option<Self> {
        let from = relative(vault, item).filter(|rel| !rel.is_empty())?;
        let folder = relative(vault, folder)?;
        let name = from.rsplit('/').next()?;
        let to = join(&folder, name);
        let inside = same(&folder, &from) || below(&folder, &from).is_some();
        (!inside && !same(&to, &from)).then(|| Self {
            vault: vault.to_path_buf(),
            to,
            from,
        })
    }

    /// New place of `path`, inside the vault, when it moves along.
    pub fn moved(&self, path: &str) -> Option<String> {
        if same(path, &self.from) {
            return Some(self.to.clone());
        }
        below(path, &self.from).map(|rest| join(&self.to, rest))
    }

    /// New place of a whole path, when it moves along.
    pub fn moved_path(&self, path: &Path) -> Option<PathBuf> {
        let moved = self.moved(&relative(&self.vault, path)?)?;
        Some(on_disk(&self.vault, &moved))
    }

    /// Where the item is before the move.
    pub fn source(&self) -> PathBuf {
        on_disk(&self.vault, &self.from)
    }

    /// Where the item is after the move.
    pub fn target(&self) -> PathBuf {
        on_disk(&self.vault, &self.to)
    }

    /// Move the item. [`io::ErrorKind::AlreadyExists`] when the folder has one with this name.
    pub fn run(&self) -> io::Result<()> {
        let (from, to) = (self.source(), self.target());
        if fs::symlink_metadata(&to).is_ok() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        rename_to_new(&from, &to)
    }
}

/// `fs::rename` replaces an existing file. Windows can refuse that by itself, even for one that
/// appears at the last moment.
#[cfg(windows)]
fn rename_to_new(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

    // The full form, which has no limit of 260 characters.
    let full = |path: &Path| -> io::Result<Vec<u16>> {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        let path = fs::canonicalize(folder)?.join(name);
        Ok(path.as_os_str().encode_wide().chain([0]).collect())
    };
    let (from, to) = (full(from)?, full(to)?);
    // SAFETY: both are strings with a final zero that live until the call returns.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(windows))]
fn rename_to_new(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

/// `path` inside `vault`, with `/`. Empty for the vault itself.
fn relative(vault: &Path, path: &Path) -> Option<String> {
    if vault_paths_equal(vault, path) {
        return Some(String::new());
    }
    let inside = path.strip_prefix(vault).ok()?;
    let parts: Option<Vec<&str>> = inside.iter().map(|part| part.to_str()).collect();
    Some(parts?.join("/"))
}

fn on_disk(vault: &Path, path: &str) -> PathBuf {
    path.split('/')
        .filter(|part| !part.is_empty())
        .fold(vault.to_path_buf(), |full, part| full.join(part))
}

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_string()
    } else {
        format!("{folder}/{name}")
    }
}

fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

fn same(a: &str, b: &str) -> bool {
    vault_paths_equal(Path::new(a), Path::new(b))
}

/// What comes after `folder` in `path`, when it is inside it.
fn below<'a>(path: &'a str, folder: &str) -> Option<&'a str> {
    let head = path.get(..folder.len())?;
    let rest = path.get(folder.len()..)?.strip_prefix('/')?;
    same(head, folder).then_some(rest)
}

/// Notes by name, to find what a link points to as [`VaultIndex::resolve_wikilink`] does.
#[derive(Default)]
struct Table {
    /// Vault, path without `.md` in lowercase, and number of the note, in the order of the index.
    notes: Vec<(usize, String, usize)>,
    by_name: HashMap<String, Vec<usize>>,
}

impl Table {
    fn new(notes: impl Iterator<Item = (usize, String)>) -> Self {
        let mut notes: Vec<(usize, String, usize)> = notes
            .enumerate()
            .map(|(id, (vault, path))| (vault, path.to_lowercase(), id))
            .collect();
        notes.sort_by(|a, b| (&a.1, a.0).cmp(&(&b.1, b.0)));
        let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
        for (at, note) in notes.iter_mut().enumerate() {
            note.1.truncate(strip_md_extension(&note.1).len());
            let name = note.1.rsplit('/').next().unwrap_or_default().to_string();
            by_name.entry(name).or_default().push(at);
        }
        Self { notes, by_name }
    }

    /// Number of the note `target` names in a note of `vault`: Obsidian only looks there, and
    /// Orbit goes on to the other vaults.
    fn find(&self, target: &str, vault: usize) -> Option<usize> {
        self.find_in(target, Some(vault))
            .or_else(|| self.find_in(target, None))
    }

    fn find_in(&self, target: &str, vault: Option<usize>) -> Option<usize> {
        let target = target.to_lowercase();
        let named = self.by_name.get(target.rsplit('/').next()?)?;
        let notes = || {
            named
                .iter()
                .map(move |at| &self.notes[*at])
                .filter(move |note| vault.is_none_or(|vault| note.0 == vault))
        };
        let nearest = |note: &&(usize, String, usize)| (note.0, note.1.len());
        let tail = format!("/{target}");
        notes()
            .filter(|note| note.1 == target)
            .min_by_key(nearest)
            .or_else(|| {
                notes()
                    .filter(|note| !target.contains('/') || note.1.ends_with(&tail))
                    .min_by_key(nearest)
            })
            .map(|note| note.2)
    }
}

struct Source {
    vault: usize,
    before: String,
    after: String,
    has_links: bool,
}

/// How the address of a Markdown link was written.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    /// From the folder of the note.
    Near,
    /// From the root of the vault.
    Root,
    /// Only enough of the path to find the note.
    Name,
}

/// Rewrites the links that a move would break.
pub struct LinkFixer {
    change: VaultMove,
    /// Vault where the move happens.
    vault: usize,
    vaults: Vec<PathBuf>,
    notes: Vec<Source>,
    before: Table,
    after: Table,
}

/// Notes rewritten after a move.
#[derive(Debug, Default)]
pub struct LinksFixed {
    pub changed: Vec<PathBuf>,
    pub failed: Vec<PathBuf>,
}

impl LinkFixer {
    /// `index` is the one from before the move.
    pub fn new(index: &VaultIndex, change: &VaultMove) -> Self {
        let vault = index
            .vaults()
            .iter()
            .position(|root| vault_paths_equal(root, &change.vault))
            .unwrap_or(usize::MAX);
        let notes: Vec<Source> = index
            .notes()
            .iter()
            .map(|note| Source {
                vault: note.vault_index,
                before: note.relative_path.clone(),
                // By the whole path: one vault may be a folder of another.
                after: change
                    .moved_path(&note.path)
                    .and_then(|path| relative(&note.vault_root, &path))
                    .unwrap_or_else(|| note.relative_path.clone()),
                has_links: note.may_have_links(),
            })
            .collect();
        Self {
            before: Table::new(notes.iter().map(|n| (n.vault, n.before.clone()))),
            after: Table::new(notes.iter().map(|n| (n.vault, n.after.clone()))),
            change: change.clone(),
            vault,
            vaults: index.vaults().to_vec(),
            notes,
        }
    }

    /// Rewrite the notes on disk, after the move. `open` is left out: its text is in the editor.
    pub fn apply(&self, open: Option<&Path>) -> LinksFixed {
        let mut out = LinksFixed::default();
        for note in self.notes.iter().filter(|note| note.has_links) {
            let path = on_disk(&self.vaults[note.vault], &note.after);
            if open.is_some_and(|open| vault_paths_equal(open, &path)) {
                continue;
            }
            // Gone or changed to something else since it was read: there is no link to keep.
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let Some(new) = self.rewrite(note, &text) else {
                continue;
            };
            let permissions = fs::metadata(&path).ok().map(|meta| meta.permissions());
            if permissions.as_ref().is_some_and(|p| p.readonly())
                || crate::storage::atomic_write(&path, new.as_bytes()).is_err()
            {
                out.failed.push(path);
                continue;
            }
            if let Some(permissions) = permissions {
                let _ = fs::set_permissions(&path, permissions);
            }
            out.changed.push(path);
        }
        out
    }

    /// `text` of the note now at `path`, with its links right. `None` when nothing changes.
    pub fn fix(&self, path: &Path, text: &str) -> Option<String> {
        let note = self.notes.iter().find(|note| {
            vault_paths_equal(&on_disk(&self.vaults[note.vault], &note.after), path)
        })?;
        self.rewrite(note, text)
    }

    fn rewrite(&self, note: &Source, text: &str) -> Option<String> {
        let mut out = String::new();
        let mut copied = 0;
        for link in links(text) {
            let (range, new) = match link {
                Link::Wiki(range) => {
                    let new = self.wiki(note, &text[range.clone()]);
                    (range, new)
                }
                Link::Address { range, angled } => {
                    let new = self.address(note, &text[range.clone()], angled);
                    (range, new)
                }
            };
            if let Some(new) = new {
                out.push_str(&text[copied..range.start]);
                out.push_str(&new);
                copied = range.end;
            }
        }
        if copied == 0 {
            return None;
        }
        out.push_str(&text[copied..]);
        (out != text).then_some(out)
    }

    /// New target of `[[target#heading|name]]`.
    fn wiki(&self, note: &Source, target: &str) -> Option<String> {
        let name = normalize_link_target(target);
        if name.is_empty() {
            return None;
        }
        let new = match self.before.find(&name, note.vault) {
            Some(id) => {
                let found = &self.notes[id];
                // `Folder/Note` in full keeps saying where the note is.
                let whole = name.contains('/')
                    && found.before != found.after
                    && strip_md_extension(&found.before).to_lowercase() == name.to_lowercase();
                if !whole && self.after.find(&name, note.vault) == Some(id) {
                    return None;
                }
                let new = strip_md_extension(&found.after);
                if self.after.find(new, note.vault) != Some(id) {
                    return None;
                }
                if name.len() < target.len() && target.to_lowercase().ends_with(".md") {
                    format!("{new}.md")
                } else {
                    new.to_string()
                }
            }
            // An image or another file, by its whole path.
            None if note.vault == self.vault => {
                let new = self.change.moved(target.trim_start_matches("./"))?;
                self.is_there(&new).then_some(new)?
            }
            None => return None,
        };
        (new != target).then_some(new)
    }

    /// New address of `[text](address)`.
    fn address(&self, note: &Source, raw: &str, angled: bool) -> Option<String> {
        if note.vault != self.vault {
            return None;
        }
        let (raw, heading) = raw.split_at(raw.find('#').unwrap_or(raw.len()));
        if raw.is_empty() || raw.contains(':') {
            return None;
        }
        let path = percent_decode(raw)?.replace('\\', "/");
        let (rooted, path) = match path.strip_prefix('/') {
            Some(path) => (true, path),
            None => (false, path.as_str()),
        };
        let (old_folder, new_folder) = (folder_of(&note.before), folder_of(&note.after));
        let near = |folder: &str| (!rooted).then(|| resolve(folder, path)).flatten();
        let root = resolve("", path);
        let by_name = path
            .to_lowercase()
            .ends_with(".md")
            .then(|| normalize_link_target(path.trim_start_matches("../")));

        // What the address meant, and how it said it.
        let was_there = |at: &Option<String>| at.clone().filter(|at| self.was_there(at));
        let (form, old) = if let Some(at) = was_there(&near(old_folder)) {
            (Form::Near, at)
        } else if let Some(at) = was_there(&root) {
            (Form::Root, at)
        } else {
            let id = self.before.find(by_name.as_deref()?, note.vault)?;
            let found = &self.notes[id];
            if found.vault != self.vault {
                return None;
            }
            (Form::Name, found.before.clone())
        };
        let new = self.change.moved(&old).unwrap_or(old);

        // What the same words mean now.
        let found = |at: &Option<String>| at.clone().filter(|at| self.is_there(at));
        let now = match form {
            Form::Near => near(new_folder),
            Form::Root => found(&near(new_folder)).or(root),
            Form::Name => found(&near(new_folder)).or(found(&root)).or_else(|| {
                let id = self.after.find(by_name.as_deref()?, note.vault)?;
                Some(self.notes[id].after.clone())
            }),
        };
        if now.as_deref() == Some(new.as_str()) {
            return None;
        }
        let shadowed = !rooted && found(&resolve(new_folder, &new)).is_some_and(|at| at != new);
        let mut written = match form {
            Form::Near => {
                let way = way(new_folder, &new);
                let dot = path.starts_with("./") && !way.starts_with("../");
                format!("{}{way}", if dot { "./" } else { "" })
            }
            _ if shadowed => way(new_folder, &new),
            _ => format!("{}{new}", if rooted { "/" } else { "" }),
        };
        if path.ends_with('/') {
            written.push('/');
        }
        if !angled {
            // Accents stay as they were written: encoded or not.
            let accents = |pair: &[u8]| {
                pair[0] == b'%' && matches!(pair[1], b'8' | b'9' | b'a'..=b'f' | b'A'..=b'F')
            };
            written = percent_encode(&written, raw.as_bytes().windows(2).any(accents));
        }
        Some(format!("{written}{heading}"))
    }

    fn is_there(&self, path: &str) -> bool {
        self.vaults
            .get(self.vault)
            .is_some_and(|root| root.join(path).exists())
    }

    /// Whether the vault had this path before the move, looking at the disk after it.
    fn was_there(&self, path: &str) -> bool {
        if let Some(new) = self.change.moved(path) {
            return self.is_there(&new);
        }
        let new_place = path == self.change.to || below(path, &self.change.to).is_some();
        !new_place && self.is_there(path)
    }
}

/// `path` from `folder`, both inside the vault. What leaves the vault starts with `../`.
fn resolve(folder: &str, path: &str) -> Option<String> {
    let mut parts: Vec<&str> = folder.split('/').filter(|p| !p.is_empty()).collect();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|last| *last != "..") => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// The way from `folder` to `target`.
fn way(folder: &str, target: &str) -> String {
    let from: Vec<&str> = folder.split('/').filter(|p| !p.is_empty()).collect();
    let to: Vec<&str> = target.split('/').collect();
    let shared = from
        .iter()
        .zip(&to[..to.len() - 1])
        .take_while(|(a, b)| a == b)
        .count();
    let mut parts = vec![".."; from.len() - shared];
    parts.extend(&to[shared..]);
    parts.join("/")
}

fn percent_decode(text: &str) -> Option<String> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        let hex = |b: Option<u8>| (b? as char).to_digit(16).map(|d| d as u8);
        if byte == b'%' {
            let mut ahead = bytes.clone();
            if let (Some(high), Some(low)) = (hex(ahead.next()), hex(ahead.next())) {
                out.push(high * 16 + low);
                bytes = ahead;
                continue;
            }
        }
        out.push(byte);
    }
    String::from_utf8(out).ok()
}

/// Encode what would end or change the address, and with `all` every letter outside ASCII too.
fn percent_encode(text: &str, all: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control() || " ()<>%#?\\\"".contains(c) || all && !c.is_ascii() {
            for byte in c.encode_utf8(&mut [0; 4]).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[derive(Debug, PartialEq, Eq)]
enum Link {
    /// The target of `[[target#heading|name]]`.
    Wiki(Range<usize>),
    /// The address of `[text](address "title")`, with its `#heading`.
    Address {
        range: Range<usize>,
        /// Written as `<address>`.
        angled: bool,
    },
}

/// Links of a note, in order, leaving out blocks and stretches of code.
fn links(text: &str) -> Vec<Link> {
    let mut out = Vec::new();
    if !text.contains("[[") && !text.contains("](") {
        return out;
    }
    let mut fence: Option<(u8, usize)> = None;
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let content = line.trim_start();
        let mark = content.bytes().next().filter(|b| matches!(b, b'`' | b'~'));
        let run = mark.map_or(0, |mark| content.bytes().take_while(|b| *b == mark).count());
        match (fence, mark) {
            (Some((open, len)), Some(mark))
                if mark == open && run >= len && content[run..].trim().is_empty() =>
            {
                fence = None;
            }
            (Some(_), _) => {}
            (None, Some(mark)) if run >= 3 && !(mark == b'`' && content[run..].contains('`')) => {
                fence = Some((mark, run));
            }
            _ => links_in_line(line, start, &mut out),
        }
        start += line.len();
    }
    out
}

fn links_in_line(line: &str, start: usize, out: &mut Vec<Link>) {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b'`' => {
                let run = bytes[i..].iter().take_while(|b| **b == b'`').count();
                i += run;
                // Code goes to the next run of the same size. Without one, these are only marks.
                let mut at = i;
                while at < bytes.len() {
                    let len = bytes[at..].iter().take_while(|b| **b == b'`').count();
                    if len == run {
                        i = at + run;
                        break;
                    }
                    at += len.max(1);
                }
                continue;
            }
            b'[' if bytes.get(i + 1) == Some(&b'[') => {
                let inner = i + 2;
                if let Some(len) = line[inner..].find("]]") {
                    let text = &line[inner..inner + len];
                    if !text.contains(['[', ']']) {
                        if let Some(target) = wiki_target(text) {
                            out.push(Link::Wiki(
                                start + inner + target.start..start + inner + target.end,
                            ));
                        }
                        i = inner + len + 2;
                        continue;
                    }
                }
            }
            b']' if bytes.get(i + 1) == Some(&b'(') => {
                let inner = i + 2;
                if let Some((range, angled, end)) = address(&line[inner..]) {
                    if !range.is_empty() {
                        out.push(Link::Address {
                            range: start + inner + range.start..start + inner + range.end,
                            angled,
                        });
                    }
                    i = inner + end;
                    continue;
                }
            }
            _ => {}
        }
        i += 1;
    }
}

/// Where the target is in the text between `[[` and `]]`.
fn wiki_target(inner: &str) -> Option<Range<usize>> {
    let end = inner.find(['|', '#']).unwrap_or(inner.len());
    // In a table the bar is written `\|`.
    let part = inner[..end].trim_end_matches('\\');
    let target = part.trim();
    let start = part.len() - part.trim_start().len();
    (!target.is_empty()).then(|| start..start + target.len())
}

/// The address after `](`, whether it is between `<` and `>`, and where the link ends.
fn address(text: &str) -> Option<(Range<usize>, bool, usize)> {
    let lead = text.len() - text.trim_start().len();
    if text[lead..].starts_with('<') {
        let len = text[lead + 1..].find('>')?;
        let end = lead + 1 + len;
        return Some((lead + 1..end, true, end + 1));
    }
    let mut depth = 0;
    let mut escaped = false;
    let end = text.char_indices().find_map(|(at, c)| {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '(' => depth += 1,
            ')' if depth == 0 => return Some(at),
            ')' => depth -= 1,
            _ => {}
        }
        None
    })?;
    let inner = &text[..end];
    let title = [" \"", " '"].iter().filter_map(|t| inner.find(t)).min();
    let range = lead..inner[..title.unwrap_or(end)].trim_end().len().max(lead);
    Some((range, false, end + 1))
}

#[cfg(test)]
#[path = "vault_move/tests.rs"]
mod tests;

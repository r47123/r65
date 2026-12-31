//! For the commands: no result over a file the run reads, and no two into one. The names are
//! compared before the run, where they can be; as a file is written the file itself is, by
//! what the system calls it, whatever names, links or descriptors led there.

use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

#[cfg(unix)]
type Id = (u64, u64);
#[cfg(not(unix))]
type Id = PathBuf;

/// A file this process has read or written.
struct Used {
    id: Id,
    name: PathBuf,
    /// The one option that may write over it all the same.
    but: &'static str,
    written: bool,
}

static USED: Mutex<Vec<Used>> = Mutex::new(Vec::new());

/// Names of files that may be a disk of this run: a saved machine knows no folders.
static NAMES: Mutex<Vec<(String, &str)>> = Mutex::new(Vec::new());

/// What tells a file from others. None: a device such as /dev/null or the terminal.
fn id(m: &Metadata, _p: &Path) -> Option<Id> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{FileTypeExt, MetadataExt};
        (!m.file_type().is_char_device()).then(|| (m.dev(), m.ino()))
    }
    #[cfg(not(unix))]
    if m.is_file() { std::fs::canonicalize(_p).ok() } else { None }
}

fn note(m: &Metadata, p: &Path, but: &'static str, written: bool) {
    let mut used = USED.lock().unwrap();
    if let Some(id) = id(m, p)
        && !used.iter().any(|u| u.id == id && u.but == but && u.written == written)
    {
        used.push(Used { id, name: p.to_path_buf(), but, written });
    }
}

fn found(m: &Metadata, p: &Path, option: &str) -> Option<PathBuf> {
    let id = id(m, p)?;
    let used = USED.lock().unwrap();
    let u = used.iter().find(|u| u.id == id && (u.but != option || option.is_empty()))?;
    Some(u.name.clone())
}

/// Open a file to read, and remember it. `but`: the option that may write over it.
pub fn open(p: &Path, but: &'static str) -> io::Result<File> {
    let f = File::open(p)?;
    note(&f.metadata()?, p, but, false);
    Ok(f)
}

/// Read a file no longer than `max` bytes; one byte more tells that it is.
pub fn read(p: &Path, max: u64, but: &'static str) -> io::Result<Vec<u8>> {
    let mut v = Vec::new();
    open(p, but)?.take(max + 1).read_to_end(&mut v)?;
    Ok(v)
}

/// The file `p` is, if that was read or written, so that `option` must not write there.
pub fn used(p: &Path, option: &str) -> Option<PathBuf> {
    found(&std::fs::metadata(p).ok()?, p, option)
}

/// `p` is where `option` will write: a file that is there already takes nothing else.
pub fn reserve(p: &Path, option: &'static str) {
    if let Ok(m) = std::fs::metadata(p) {
        note(&m, p, option, true);
    }
}

/// `option` may no longer write over what it might have.
pub fn no_exception(option: &str) {
    USED.lock().unwrap().iter_mut().filter(|u| u.but == option).for_each(|u| u.but = "");
}

/// A disk of a loaded state: no file of that name that is there already is written over,
/// but for the option `but`.
pub fn perhaps(name: &str, but: &'static str) {
    let p = Path::new(name);
    reserve(p, but);
    if !p.is_absolute() && let Some(n) = p.file_name() {
        NAMES.lock().unwrap().push((n.to_string_lossy().to_lowercase(), but));
    }
}

fn may_be_one(p: &Path, option: &str) -> bool {
    let names = NAMES.lock().unwrap();
    let is = |p: &Path| {
        let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase());
        names.iter().any(|(d, but)| *but != option && Some(d) == n.as_ref())
    };
    !names.is_empty() && p.is_file() && (is(p) || is(&target(p)))
}

/// Open a file to write for `option`. What was in it goes only once it is known to be none
/// that was read or written.
pub fn create(p: &Path, option: &str) -> io::Result<File> {
    // a new one is none of them (its number can be that of one that was deleted)
    if let Ok(f) = OpenOptions::new().write(true).create_new(true).open(p) {
        let m = f.metadata()?;
        if let Some(id) = id(&m, p) {
            USED.lock().unwrap().retain(|u| u.id != id);
        }
        note(&m, p, "", true);
        return Ok(f);
    }
    if may_be_one(p, option) {
        return Err(io::Error::other("that could be a disk of the saved machine: nothing written there"));
    }
    let f = OpenOptions::new().write(true).create(true).truncate(false).open(p)?;
    let m = f.metadata()?;
    if let Some(what) = found(&m, p, option) {
        return Err(io::Error::other(format!("that is {}, which this run read or wrote: nothing written there", what.display())));
    }
    if m.is_file() {
        f.set_len(0)?;
    }
    note(&m, p, "", true);
    Ok(f)
}

/// `std::fs::write` with that care.
pub fn write(p: &Path, option: &str, bytes: &[u8]) -> io::Result<()> {
    create(p, option)?.write_all(bytes)
}

/// The same for a name the user did not write out (one picture of many): a link there that
/// leads to some other file is not followed.
pub fn write_no_link(p: &Path, option: &str, bytes: &[u8]) -> io::Result<()> {
    if std::fs::symlink_metadata(p).is_ok_and(|m| m.is_symlink()) {
        return Err(io::Error::other("that is a link to another file: nothing written there"));
    }
    write(p, option, bytes)
}

/// Would two results go into one file? It need not be there yet. /dev/null takes any number.
pub fn same_place(a: &Path, b: &Path) -> bool {
    if a.exists() && b.exists() {
        return a.is_file() && same_file(a, b);
    }
    target(a) == target(b)
}

/// One file under two names, by a link too.
pub fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let id = |p| std::fs::metadata(p).map(|m| (m.dev(), m.ino()));
        id(a).is_ok_and(|a| id(b).is_ok_and(|b| a == b))
    }
    #[cfg(not(unix))]
    std::fs::canonicalize(a).is_ok_and(|a| std::fs::canonicalize(b).is_ok_and(|b| a == b))
}

/// Where writing to `p` leads: folders with their real names, links followed, also one to
/// a file that is not there yet; in small letters where `A.d64` and `a.d64` are one.
pub fn target(p: &Path) -> PathBuf {
    let mut p = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    for _ in 0..40 {
        let mut v = PathBuf::new();
        for c in p.components() {
            if c == Component::ParentDir { v.pop(); } else { v.push(c) }
            v = std::fs::canonicalize(&v).unwrap_or(v);
        }
        // (one that leads somewhere was followed above)
        let Ok(to) = std::fs::read_link(&v) else {
            let there = v.ancestors().find(|a| a.exists()).unwrap_or(Path::new("/"));
            return if one_case(there) { v.to_string_lossy().to_lowercase().into() } else { v };
        };
        p = v.parent().unwrap_or(Path::new("/")).join(to);
    }
    p
}

/// Are large and small letters the same there?
fn one_case(there: &Path) -> bool {
    let name = there.to_string_lossy();
    let other: String = name.chars().map(|c| if c.is_ascii_lowercase() { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() }).collect();
    other == name || same_file(there, Path::new(&other))
}

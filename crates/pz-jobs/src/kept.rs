//! The small files of the game, kept together in one of ours.
//!
//! To start, the game reads some nine thousand files. Opening each is a wait
//! of its own: a disk that turns has to go and find it, and in Windows an
//! antivirus looks at it first. What a start read is written, one file after
//! another and in the order it was asked for, in a single file next to the
//! saves of this computer; the next start opens that one.
//!
//! What is kept of a file counts only while its size and its time are still
//! those of the game's. Anything odd, and the game's own file is read, as if
//! this were not here.
//!
//! What takes long to work out of a file is kept worked out ([`made`]).
//!
//! The first start has nothing kept: several threads read what it will ask
//! for ([`gather`]), and so it waits for many files at once and not for one
//! after another.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use super::lock;

/// The first bytes of the list: another version starts again.
const HEADER: &[u8; 8] = b"pzkept02";
/// A file larger than this is as well where it is.
const LARGE: u64 = 1 << 20;
/// [`keep_all`] leaves larger ones for when they are asked for.
const SMALL: u64 = 64 << 10;
/// Past this the whole starts again: it has things of other installs.
const FULL: u64 = 1 << 30;

/// The size of a file and when it was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    size: u64,
    time: u64,
}

impl Stamp {
    fn new(size: u64, time: io::Result<SystemTime>) -> Option<Stamp> {
        let time = time.ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos();
        Some(Stamp { size, time: u64::try_from(time).ok()? })
    }

    fn of(meta: io::Result<std::fs::Metadata>) -> Option<Stamp> {
        let meta = meta.ok().filter(|m| m.is_file())?;
        Stamp::new(meta.len(), meta.modified())
    }
}

#[derive(Debug)]
struct Entry {
    stamp: Stamp,
    at: u64,
    len: u64,
    sum: u64,
    /// The game's file was seen in this run, and it is still that one.
    same: AtomicBool,
}

type Entries = HashMap<String, Entry>;

struct Kept {
    /// The list, and beside it the contents.
    list: PathBuf,
    contents: Option<Arc<File>>,
    entries: Entries,
    /// By file, the names of what was made of it.
    made: HashMap<String, Vec<String>>,
    /// Those read from the game's own files, to keep.
    news: Vec<News>,
    asked: HashSet<String>,
    /// Those [`gather`] has read and nobody has asked for yet.
    ahead: HashMap<String, (Stamp, Arc<Vec<u8>>)>,
}

enum News {
    File(PathBuf),
    /// What was made of a file ([`keep_made`]).
    Made { name: String, stamp: Stamp, data: Arc<Vec<u8>> },
}

static KEPT: RwLock<Option<Kept>> = RwLock::new(None);
/// One thread at a time writes.
static WRITING: Mutex<()> = Mutex::new(());

fn kept() -> std::sync::RwLockReadGuard<'static, Option<Kept>> {
    KEPT.read().unwrap_or_else(|e| e.into_inner())
}

fn kept_mut() -> std::sync::RwLockWriteGuard<'static, Option<Kept>> {
    KEPT.write().unwrap_or_else(|e| e.into_inner())
}

/// The name of a file, one whatever way it was written.
fn key(path: &Path) -> String {
    let s = path.to_string_lossy();
    if cfg!(windows) {
        s.replace('\\', "/").to_lowercase()
    } else {
        s.into_owned()
    }
}

/// Enough to know that the disk gives back what was written.
fn sum(data: &[u8]) -> u64 {
    const BY: u64 = 0x9e37_79b9_7f4a_7c15;
    let mix = |h: u64, v: u64| (h ^ v).wrapping_mul(BY).rotate_left(29);
    let mut parts = data.chunks_exact(8);
    let h = parts.by_ref().fold(data.len() as u64, |h, p| mix(h, u64::from_le_bytes(p.try_into().expect("8 bytes"))));
    parts.remainder().iter().fold(h, |h, b| mix(h, u64::from(*b)))
}

fn read_at(file: &File, at: u64, len: usize) -> io::Result<Vec<u8>> {
    let mut data = vec![0; len];
    let mut done = 0;
    while done < len {
        #[cfg(windows)]
        let n = std::os::windows::fs::FileExt::seek_read(file, &mut data[done..], at + done as u64)?;
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::read_at(file, &mut data[done..], at + done as u64)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        done += n;
    }
    Ok(data)
}

fn contents_of(list: &Path) -> PathBuf {
    list.with_extension("dat")
}

/// What the list says, or nothing if it is not whole.
fn read_list(list: &Path) -> Option<Entries> {
    let data = std::fs::read(list).ok()?;
    let (body, end) = data.split_at_checked(data.len().checked_sub(8)?)?;
    if sum(body).to_le_bytes() != *end {
        return None;
    }
    let mut body = body.strip_prefix(HEADER)?;
    let mut entries = Entries::new();
    while !body.is_empty() {
        let (len, rest) = body.split_first_chunk::<4>()?;
        let (name, rest) = rest.split_at_checked(u32::from_le_bytes(*len) as usize)?;
        let mut numbers = [0; 5];
        let mut rest = rest;
        for n in &mut numbers {
            let (v, r) = rest.split_first_chunk::<8>()?;
            (*n, rest) = (u64::from_le_bytes(*v), r);
        }
        let [size, time, at, len, sum] = numbers;
        let entry = Entry { stamp: Stamp { size, time }, at, len, sum, same: AtomicBool::new(false) };
        entries.insert(std::str::from_utf8(name).ok()?.to_string(), entry);
        body = rest;
    }
    Some(entries)
}

fn write_list(list: &Path, entries: &Entries) -> io::Result<()> {
    let mut all: Vec<_> = entries.iter().collect();
    all.sort_by_key(|(_, e)| e.at);
    let mut data = HEADER.to_vec();
    for (name, e) in all {
        data.extend((name.len() as u32).to_le_bytes());
        data.extend(name.as_bytes());
        for n in [e.stamp.size, e.stamp.time, e.at, e.len, e.sum] {
            data.extend(n.to_le_bytes());
        }
    }
    data.extend(sum(&data).to_le_bytes());
    let aside = list.with_extension("new");
    std::fs::write(&aside, data)?;
    std::fs::rename(aside, list)
}

/// Where the last content ends, and how much of what is before is of use.
fn ends(entries: &Entries) -> (u64, u64) {
    let end = entries.values().map(|e| e.at + e.len).max().unwrap_or(0);
    (end, entries.values().map(|e| e.len).sum())
}

/// Whether to go on with what `entries` says is in `size` bytes: all of it is
/// there, it is not too much, and at least half is of use.
fn worth(entries: &Entries, size: u64) -> bool {
    let (end, used) = ends(entries);
    end <= size && end <= FULL && used >= end / 2
}

/// From now on, [`read`] looks first in what `list` keeps, and what it does
/// not find there is kept by the next [`settle`].
pub fn open(list: &Path) {
    let mut entries = read_list(list).unwrap_or_default();
    let contents = File::open(contents_of(list)).ok().filter(|f| f.metadata().is_ok_and(|m| worth(&entries, m.len())));
    if contents.is_none() || old(&entries) {
        entries.clear();
    }
    let contents = contents.filter(|_| !entries.is_empty()).map(Arc::new);
    if contents.is_some() {
        read_ahead(contents_of(list));
    }
    let mut made: HashMap<String, Vec<String>> = HashMap::new();
    for name in entries.keys() {
        if let Some((file, _)) = name.split_once('|') {
            made.entry(file.to_string()).or_default().push(name.clone());
        }
    }
    *kept_mut() = Some(Kept { list: list.to_path_buf(), contents, entries, made, news: Vec::new(), asked: HashSet::new(), ahead: HashMap::new() });
}

/// Whether most of what is kept is of files that have changed since: the game
/// was updated. A few tell.
fn old(entries: &Entries) -> bool {
    let files = || entries.iter().filter(|(name, _)| !name.contains('|'));
    let each = (files().count() / 48).max(1);
    let (mut looked, mut same) = (0, 0);
    for (name, e) in files().step_by(each) {
        looked += 1;
        same += usize::from(Stamp::of(std::fs::metadata(name)) == Some(e.stamp));
    }
    same * 2 < looked
}

/// Whether there is something kept from another start.
pub fn any() -> bool {
    kept().as_ref().is_some_and(|k| !k.entries.is_empty())
}

/// The game's folders whose files are going to be asked for, and which of
/// their files.
pub type Folder = (PathBuf, fn(&Path) -> bool);

/// Begins to read `folders`, in that order, on as many threads as the disk
/// and the antivirus can attend to at once. What is asked for meanwhile and
/// has not been read yet is read as ever.
pub fn gather(folders: Vec<Folder>) {
    struct Work {
        files: Mutex<(VecDeque<(PathBuf, Stamp)>, bool)>,
        more: Condvar,
    }
    let work = Arc::new(Work { files: Mutex::default(), more: Condvar::new() });
    let listing = work.clone();
    let list = move || {
        for (folder, wanted) in folders {
            for file in files_in(folder, wanted).filter(|(_, s)| s.size <= LARGE) {
                lock(&listing.files).0.push_back(file);
                listing.more.notify_one();
            }
        }
        lock(&listing.files).1 = true;
        listing.more.notify_all();
    };
    // Not being able to is only slower.
    let _ = std::thread::Builder::new().name("kept list".into()).spawn(list);
    for n in 0..(super::cores() * 2).clamp(4, 16) {
        let work = work.clone();
        let _ = std::thread::Builder::new().name(format!("kept {n}")).spawn(move || loop {
            let (path, stamp) = {
                let mut files = lock(&work.files);
                loop {
                    match files.0.pop_front() {
                        Some(file) => break file,
                        None if files.1 => return,
                        None => files = work.more.wait(files).unwrap_or_else(|e| e.into_inner()),
                    }
                }
            };
            let name = key(&path);
            if kept().as_ref().is_none_or(|k| k.asked.contains(&name) || k.entries.contains_key(&name)) {
                continue;
            }
            let Ok(data) = std::fs::read(&path) else { continue };
            if let (true, Some(k)) = (data.len() as u64 == stamp.size, &mut *kept_mut()) {
                if !k.asked.contains(&name) {
                    k.ahead.insert(name, (stamp, Arc::new(data)));
                }
            }
        });
    }
}

/// Keeps the small files of `folders`, for when they are asked for: there are
/// mods whose cars and smoke are thousands of pictures of a few bytes, and
/// opening one takes longer than reading a hundred. In a thread of its own,
/// with whoever plays before it.
pub fn keep_all(folders: Vec<Folder>) {
    // Not being able to is only slower.
    let thread = std::thread::Builder::new().name("kept all".into()).spawn(|| {
        super::lower_priority();
        keep_all_now(folders);
    });
    *lock(&KEEPING) = thread.ok();
}

/// The thread of the last [`keep_all`].
static KEEPING: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);

/// Waits for what [`keep_all`] began.
pub fn finish() {
    let thread = lock(&KEEPING).take();
    let _ = thread.map(std::thread::JoinHandle::join);
}

/// [`keep_all`], and waits for it.
pub fn keep_all_now(folders: Vec<Folder>) {
    for (folder, wanted) in folders {
        for (path, stamp) in files_in(folder, wanted) {
            let name = key(&path);
            // Those of another start are known by now to be the same.
            let known = kept().as_ref().map(|k| {
                k.seen(&path, stamp);
                k.asked.contains(&name) || k.entries.get(&name).is_some_and(|e| e.stamp == stamp)
            });
            match known {
                None => return,
                Some(false) if stamp.size <= SMALL => {}
                _ => continue,
            }
            let Ok(data) = std::fs::read(&path) else { continue };
            if let (true, Some(k)) = (data.len() as u64 == stamp.size, &mut *kept_mut()) {
                if k.asked.insert(name.clone()) {
                    let data = Arc::new(data);
                    k.ahead.insert(name.clone(), (stamp, data.clone()));
                    k.news.push(News::Made { name, stamp, data });
                }
            }
        }
    }
    settle_now();
}

/// The files of `folder` and of those inside it, folder by folder.
fn files_in(folder: PathBuf, wanted: fn(&Path) -> bool) -> impl Iterator<Item = (PathBuf, Stamp)> {
    let mut left = vec![folder];
    let folders = std::iter::from_fn(move || {
        let folder = left.pop()?;
        let mut files = Vec::new();
        for e in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                left.push(path);
            } else if wanted(&path) {
                // A link says its own size: what it leads to is asked.
                let meta = e.metadata().and_then(|m| if m.is_symlink() { std::fs::metadata(&path) } else { Ok(m) });
                files.extend(Stamp::of(meta).map(|s| (path, s)));
            }
        }
        Some(files)
    });
    folders.flatten()
}

/// Brings the contents to memory from beginning to end, the way a disk is
/// fastest, while the game asks for its first files.
fn read_ahead(contents: PathBuf) {
    let read = move || {
        let Ok(mut file) = File::open(contents) else { return };
        let mut piece = vec![0; 1 << 20];
        while matches!(file.read(&mut piece), Ok(n) if n > 0) {}
    };
    // Not being able to is only slower.
    let _ = std::thread::Builder::new().name("kept ahead".into()).spawn(read);
}

/// A folder's list says the size and the time of `path`: there is no need to
/// ask for them again.
pub fn seen(path: &Path, size: u64, time: io::Result<SystemTime>) {
    if let (Some(k), Some(stamp)) = (&*kept(), Stamp::new(size, time)) {
        k.seen(path, stamp);
    }
}

impl Kept {
    fn seen(&self, path: &Path, stamp: Stamp) {
        let name = key(path);
        let made = self.made.get(&name).into_iter().flatten();
        for e in made.chain([&name]).filter_map(|name| self.entries.get(name)) {
            if stamp == e.stamp {
                e.same.store(true, Ordering::Relaxed);
            }
        }
    }
}

/// Whether [`read`] would not need the game's own file.
pub fn has(path: &Path) -> bool {
    kept().as_ref().is_some_and(|k| k.entries.get(&key(path)).is_some_and(|e| e.same.load(Ordering::Relaxed)))
}

/// What is in `path`, a file of the game or of a mod: one that does not
/// change while it runs.
pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    if let Some(data) = find(path).or_else(|| gathered(path)) {
        return Ok(data);
    }
    let data = std::fs::read(path)?;
    if data.len() as u64 <= LARGE {
        if let Some(k) = &mut *kept_mut() {
            if k.asked.insert(key(path)) {
                k.news.push(News::File(path.to_path_buf()));
            }
        }
    }
    Ok(data)
}

/// [`read`], of a file that is not going to be asked for again: what matters
/// is what is made of it.
pub fn read_once(path: &Path) -> io::Result<Vec<u8>> {
    let gathered = || kept_mut().as_mut()?.ahead.remove(&key(path)).map(|(_, data)| data.to_vec());
    find(path).or_else(gathered).map_or_else(|| std::fs::read(path), Ok)
}

/// What [`gather`] read of `path`, which is kept from now on.
fn gathered(path: &Path) -> Option<Vec<u8>> {
    let name = key(path);
    if !kept().as_ref()?.ahead.contains_key(&name) {
        return None;
    }
    let mut k = kept_mut();
    let k = k.as_mut()?;
    let (stamp, data) = k.ahead.remove(&name)?;
    if k.asked.insert(name.clone()) {
        k.news.push(News::Made { name, stamp, data: data.clone() });
    }
    Some(data.to_vec())
}

/// The name of what was made of `path`: no file has that sign in its own.
fn made_name(path: &Path, form: &str) -> String {
    format!("{}|{form}", key(path))
}

/// What was made of `path` in another start ([`keep_made`]), if the file is
/// still the same. `form`: what it is, and all else it depends on.
pub fn made(path: &Path, form: &str) -> Option<Vec<u8>> {
    find_named(&made_name(path, form), path)
}

/// Whether there is something [`made`] of `path`, if it is still the same.
pub fn has_made(path: &Path, form: &str) -> bool {
    kept().as_ref().is_some_and(|k| k.entries.contains_key(&made_name(path, form)))
}

/// Keeps `data`, made of `path` as it is now, for the next starts.
pub fn keep_made(path: &Path, form: &str, data: Vec<u8>) {
    let Some(stamp) = Stamp::of(std::fs::metadata(path)) else { return };
    let name = made_name(path, form);
    if let Some(k) = &mut *kept_mut() {
        if k.asked.insert(name.clone()) {
            k.news.push(News::Made { name, stamp, data: Arc::new(data) });
        }
    }
}

fn find(path: &Path) -> Option<Vec<u8>> {
    find_named(&key(path), path)
}

fn find_named(name: &str, path: &Path) -> Option<Vec<u8>> {
    let (contents, at, want) = {
        let k = kept();
        let k = k.as_ref()?;
        let e = k.entries.get(name)?;
        if !e.same.load(Ordering::Relaxed) {
            // It is asked once for the file and all that was made of it.
            k.seen(path, Stamp::of(std::fs::metadata(path))?);
            if !e.same.load(Ordering::Relaxed) {
                return None;
            }
        }
        (k.contents.clone()?, (e.at, e.len as usize), e.sum)
    };
    read_at(&contents, at.0, at.1).ok().filter(|data| sum(data) == want)
}

/// [`read`], as text.
pub fn read_to_string(path: &Path) -> io::Result<String> {
    String::from_utf8(read(path)?).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Keeps what was read since the last time, in a thread of its own. For
/// when the game waits for nothing: in the menu, and once in the world.
pub fn settle() {
    if kept().as_ref().is_some_and(|k| !k.news.is_empty()) {
        // Not being able to is only slower the next time.
        let _ = std::thread::Builder::new().name("kept".into()).spawn(|| {
            super::lower_priority();
            settle_now();
        });
    }
}

/// [`settle`], and waits for it.
pub fn settle_now() {
    let _one = lock(&WRITING);
    let taken = kept_mut().as_mut().map(|k| {
        // What nobody has asked for by now nobody will.
        k.ahead = HashMap::new();
        (k.list.clone(), std::mem::take(&mut k.news))
    });
    let Some((list, news)) = taken else { return };
    if news.is_empty() {
        return;
    }
    if let Err(e) = append(&list, news) {
        eprintln!("[kept] {}: {e}", list.display());
    }
}

fn append(list: &Path, news: Vec<News>) -> io::Result<()> {
    if let Some(folder) = list.parent() {
        std::fs::create_dir_all(folder)?;
    }
    // Another game that is open may be writing too.
    let alone = File::create(list.with_extension("lock"))?;
    if alone.try_lock().is_err() {
        return Ok(());
    }
    let mut contents = File::options().create(true).truncate(false).write(true).open(contents_of(list))?;
    // The list in the disk, which that other game may have changed.
    let whole = |e: &Entries| worth(e, contents.metadata().map_or(0, |m| m.len())) && !old(e);
    let mut entries = read_list(list).filter(whole).unwrap_or_default();
    let (mut end, _) = ends(&entries);
    contents.set_len(end)?;
    contents.seek(SeekFrom::Start(end))?;
    let mut out = io::BufWriter::with_capacity(1 << 20, &mut contents);
    let mut count = 0;
    for it in news {
        let (name, stamp, data) = match it {
            News::Made { name, stamp, data } => (name, stamp, data),
            News::File(path) => {
                let Some(stamp) = Stamp::of(std::fs::metadata(&path)) else { continue };
                let Ok(data) = std::fs::read(&path) else { continue };
                if data.len() as u64 != stamp.size {
                    continue;
                }
                (key(&path), stamp, Arc::new(data))
            }
        };
        out.write_all(&data)?;
        let len = data.len() as u64;
        entries.insert(name, Entry { stamp, at: end, len, sum: sum(&data), same: AtomicBool::new(true) });
        end += len;
        count += 1;
    }
    out.flush()?;
    drop(out);
    write_list(list, &entries)?;
    println!("[kept] {count} files more, {} in all, {} MB", entries.len(), end >> 20);
    let contents = File::open(contents_of(list)).ok().map(Arc::new);
    if let Some(k) = &mut *kept_mut() {
        for (name, e) in &k.entries {
            if let (true, Some(new)) = (e.same.load(Ordering::Relaxed), entries.get(name)) {
                if new.stamp == e.stamp {
                    new.same.store(true, Ordering::Relaxed);
                }
            }
        }
        (k.entries, k.contents) = (entries, contents);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One test for all: what is kept is one for the whole program.
    #[test]
    fn a_file_is_read_from_the_whole_while_it_is_the_same() {
        let dir = std::env::temp_dir().join(format!("pz-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b, large, list) = (dir.join("a.txt"), dir.join("b.txt"), dir.join("large"), dir.join("arranque/juntos.idx"));
        std::fs::write(&a, "uno").unwrap();
        std::fs::write(&b, "").unwrap();
        std::fs::write(&large, vec![7; LARGE as usize + 1]).unwrap();
        open(&list);
        assert!(!has(&a));
        for f in [&a, &b, &large, &a] {
            read(f).unwrap();
        }
        assert!(read(&dir.join("none")).is_err());
        settle_now();
        assert!(has(&a) && has(&b) && !has(&large));

        // Another start: with the same size and time nobody looks inside.
        let time = std::fs::metadata(&a).unwrap().modified().unwrap();
        std::fs::write(&a, "dos").unwrap();
        File::options().write(true).open(&a).unwrap().set_modified(time).unwrap();
        open(&list);
        assert!(!has(&a));
        seen(&a, 3, Ok(time));
        assert!(has(&a));
        assert_eq!(read_to_string(&a).unwrap(), "uno");
        assert_eq!(read(&b).unwrap(), b"");

        // A change is seen, and kept in its turn.
        std::fs::write(&a, "tres").unwrap();

        // The first start, with threads that read before it asks.
        let _ = std::fs::remove_file(&list);
        open(&list);
        assert!(!any());
        gather(vec![(dir.clone(), |p| p.extension().is_some_and(|e| e == "txt"))]);
        let since = std::time::Instant::now();
        while kept().as_ref().unwrap().ahead.len() < 2 {
            assert!(since.elapsed().as_secs() < 20);
            std::thread::yield_now();
        }
        assert_eq!(read_to_string(&a).unwrap(), "tres");
        settle_now();
        assert!(has(&a) && !has(&b) && kept().as_ref().unwrap().ahead.is_empty());
        open(&list);
        seen(&a, 4, std::fs::metadata(&a).unwrap().modified());
        assert_eq!(read_to_string(&a).unwrap(), "tres");
        settle_now();
        open(&list);
        assert_eq!(read_to_string(&a).unwrap(), "tres");
        assert_eq!(kept().as_ref().unwrap().news.len(), 0);

        // Nobody asks for them, and they are kept; the large one is not.
        let many = dir.join("many");
        std::fs::create_dir_all(many.join("more")).unwrap();
        for n in 0..20 {
            std::fs::write(many.join(format!("more/{n}.png")), [n; 9]).unwrap();
        }
        std::fs::write(many.join("large.png"), vec![7; SMALL as usize + 1]).unwrap();
        std::fs::write(many.join("not.txt"), "").unwrap();
        fn pictures(path: &Path) -> bool {
            path.extension().is_some_and(|e| e == "png")
        }
        keep_all_now(vec![(many.clone(), pictures)]);
        assert!((0..20).all(|n| has(&many.join(format!("more/{n}.png")))) && !has(&many.join("large.png")) && !has(&many.join("not.txt")));
        std::fs::write(many.join("more/3.png"), [77; 5]).unwrap();
        open(&list);
        keep_all_now(vec![(many.clone(), pictures)]);
        assert_eq!((read(&many.join("more/3.png")).unwrap(), read(&many.join("more/4.png")).unwrap()), (vec![77; 5], vec![4; 9]));
        assert!(has(&many.join("more/3.png")) && has(&many.join("more/4.png")));

        // What was made of it goes with the file too.
        assert_eq!(made(&a, "long"), None);
        keep_made(&a, "long", vec![4]);
        settle_now();
        open(&list);
        seen(&a, 4, std::fs::metadata(&a).unwrap().modified());
        assert!(kept().as_ref().unwrap().entries.values().filter(|e| e.stamp.size == 4).all(|e| e.same.load(Ordering::Relaxed)));
        assert_eq!((made(&a, "long"), made(&a, "short"), read(&a).unwrap().len()), (Some(vec![4]), None, 4));
        std::fs::write(&a, "tres y").unwrap();
        assert!(made(&dir.join("b.txt"), "long").is_none());
        open(&list);
        assert_eq!(made(&a, "long"), None);
        std::fs::write(&a, "tres").unwrap();

        // The disk gives something else back: the game's own file.
        std::fs::write(contents_of(&list), "xxxxxxxxxxxx").unwrap();
        open(&list);
        assert_eq!(read_to_string(&a).unwrap(), "tres");
        std::fs::write(&list, "nothing").unwrap();
        open(&list);
        assert_eq!(read_to_string(&a).unwrap(), "tres");
        *kept_mut() = None;
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

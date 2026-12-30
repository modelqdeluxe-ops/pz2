//! Lists of files to look in by name. The game has twenty-five thousand and
//! several parts of it ask for them: the texts are in the lists, once, and
//! what is needed to find one is its place.

use std::hash::Hasher;
use std::ops::Deref;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

/// Places of a list by what is in them.
#[derive(Debug, Default)]
pub(crate) struct Places {
    /// One more than the place, or 0; a power of two of them.
    table: Vec<u32>,
}

impl Places {
    /// Those of `keys`. Of the ones that are `same`, the last is kept.
    pub(crate) fn of<K: AsRef<str>>(keys: impl ExactSizeIterator<Item = K>, same: impl Fn(usize, &str) -> bool) -> Self {
        let mut out = Places { table: vec![0; (keys.len() * 2).next_power_of_two()] };
        for (i, key) in keys.enumerate() {
            let at = out.slot(key.as_ref(), &same);
            out.table[at] = i as u32 + 1;
        }
        out
    }

    /// Where `key` is, or would be.
    fn slot(&self, key: &str, same: impl Fn(usize, &str) -> bool) -> usize {
        let mut hash = std::hash::DefaultHasher::new();
        hash.write(key.as_bytes());
        let last = self.table.len() - 1;
        let mut at = hash.finish() as usize & last;
        while self.table[at] != 0 && !same(self.table[at] as usize - 1, key) {
            at = (at + 1) & last;
        }
        at
    }

    pub(crate) fn find(&self, key: &str, same: impl Fn(usize, &str) -> bool) -> Option<usize> {
        if self.table.is_empty() {
            return None;
        }
        (self.table[self.slot(key, same)] as usize).checked_sub(1)
    }
}

/// Files by their path in lower case, from the folder that has the `media`.
#[derive(Debug, Default)]
pub struct FileList {
    files: Vec<(String, PathBuf)>,
    places: OnceLock<Places>,
}

impl FileList {
    pub fn new(files: Vec<(String, PathBuf)>) -> Self {
        FileList { files, places: OnceLock::new() }
    }

    pub fn get(&self, rel: &str) -> Option<&PathBuf> {
        let same = |i: usize, key: &str| self.files[i].0 == key;
        let places = self.places.get_or_init(|| Places::of(self.files.iter().map(|(rel, _)| rel), same));
        places.find(rel, same).map(|i| &self.files[i].1)
    }
}

impl Deref for FileList {
    type Target = [(String, PathBuf)];

    fn deref(&self) -> &Self::Target {
        &self.files
    }
}

pub type Files = Arc<FileList>;

/// The files of the game and those of the mods over them: what a later list
/// has takes the place of what an earlier one does.
#[derive(Clone, Debug, Default)]
pub struct Layers(pub Vec<Files>);

impl Layers {
    pub fn get(&self, rel: &str) -> Option<&PathBuf> {
        self.0.iter().rev().find_map(|list| list.get(rel))
    }

    /// Each file that counts, in no order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &PathBuf)> {
        self.0.iter().enumerate().flat_map(move |(i, list)| {
            let over = &self.0[i + 1..];
            list.iter()
                .filter(move |(rel, path)| list.get(rel).is_some_and(|p| std::ptr::eq(p, path)) && over.iter().all(|l| l.get(rel).is_none()))
                .map(|(rel, path)| (rel.as_str(), path))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_list_takes_the_place_of_an_earlier_one() {
        let list = |names: &[(&str, &str)]| Arc::new(FileList::new(names.iter().map(|(a, b)| (a.to_string(), b.into())).collect()));
        let game: Vec<_> = (0..500).map(|i| (format!("media/{i}.lua"), PathBuf::from(format!("/g/{i}")))).collect();
        let all = Layers(vec![Arc::new(FileList::new(game)), list(&[("media/7.lua", "/a/7"), ("media/x.lua", "/a/x"), ("media/x.lua", "/a/X")]), list(&[]), list(&[("media/7.lua", "/b/7")])]);
        let get = |rel: &str| all.get(rel).map(|p| p.to_str().unwrap());
        assert_eq!((get("media/7.lua"), get("media/x.lua"), get("media/499.lua"), get("media/500.lua")), (Some("/b/7"), Some("/a/X"), Some("/g/499"), None));
        assert_eq!(all.iter().count(), 501);
        assert!(all.iter().all(|(rel, path)| all.get(rel) == Some(path)));
        assert_eq!(Layers::default().get("media/7.lua"), None);
    }
}

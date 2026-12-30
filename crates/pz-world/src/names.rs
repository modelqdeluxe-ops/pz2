//! Texts the map repeats without end: its cells name nearly a million tiles
//! and a hundred thousand rooms with some thousands of different words. Each
//! is kept once and a [`Name`] says which it is.

use std::ops::Deref;
use std::sync::{OnceLock, PoisonError, RwLock};

use rustc_hash::FxHashMap;

const PAGE: usize = 1 << 12;
type Page = Box<[OnceLock<&'static str>]>;

static PAGES: [OnceLock<Page>; 1 << 10] = [const { OnceLock::new() }; 1 << 10];
static KNOWN: RwLock<Option<FxHashMap<&'static str, u32>>> = RwLock::new(None);

/// A text that is kept once and for good.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Name(u32);

impl Name {
    pub fn of(text: &str) -> Name {
        let mut out = Vec::with_capacity(1);
        Name::many([text], &mut out);
        out[0]
    }

    /// Those of many texts, onto `out`.
    pub fn many<T: AsRef<str>>(texts: impl IntoIterator<Item = T>, out: &mut Vec<Name>) {
        let mut known = Some(KNOWN.read().unwrap_or_else(PoisonError::into_inner));
        for text in texts {
            let text = text.as_ref();
            let seen = known.as_ref().and_then(|k| k.as_ref()?.get(text).copied());
            let at = seen.unwrap_or_else(|| {
                // Who writes needs everybody out.
                known = None;
                let at = keep(text);
                known = Some(KNOWN.read().unwrap_or_else(PoisonError::into_inner));
                at
            });
            out.push(Name(at));
        }
    }

    pub fn as_str(self) -> &'static str {
        let at = self.0 as usize;
        PAGES[at / PAGE].get().and_then(|p| p[at % PAGE].get()).expect("a name is kept before it is given")
    }
}

fn keep(text: &str) -> u32 {
    let mut known = KNOWN.write().unwrap_or_else(PoisonError::into_inner);
    let known = known.get_or_insert_with(Default::default);
    if let Some(&at) = known.get(text) {
        return at;
    }
    let (at, text): (_, &'static str) = (known.len(), Box::leak(text.into()));
    let page = PAGES[at / PAGE].get_or_init(|| (0..PAGE).map(|_| OnceLock::new()).collect());
    page[at % PAGE].get_or_init(|| text);
    known.insert(text, at as u32);
    at as u32
}

impl Default for Name {
    fn default() -> Self {
        Name::of("")
    }
}

impl Deref for Name {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl AsRef<str> for Name {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl From<&str> for Name {
    fn from(text: &str) -> Self {
        Name::of(text)
    }
}

impl From<String> for Name {
    fn from(text: String) -> Self {
        Name::of(&text)
    }
}

impl From<Name> for String {
    fn from(name: Name) -> Self {
        name.as_str().to_string()
    }
}

impl PartialEq<str> for Name {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for Name {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl std::fmt::Display for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::fmt::Debug for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self.as_str(), f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_text_is_the_same_name_from_any_thread() {
        let words: Vec<String> = (0..9000).map(|i| format!("names_test_{i}")).collect();
        let all: Vec<Vec<Name>> = std::thread::scope(|s| {
            let each: Vec<_> = (0..4)
                .map(|_| {
                    s.spawn(|| {
                        let mut out = Vec::new();
                        Name::many(&words, &mut out);
                        out
                    })
                })
                .collect();
            each.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert!(all.iter().all(|a| *a == all[0]));
        assert!(all[0].iter().zip(&words).all(|(n, w)| *n == **w));
        assert_eq!(Name::default(), "");
    }
}

//! What is worked out of a file before anybody asks for it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::{background, lock, Job};

/// Work of a kind on the threads that have nothing to do, by its file.
pub struct Ahead<T>(Mutex<Option<HashMap<PathBuf, Job<T>>>>);

impl<T: Send + 'static> Default for Ahead<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Send + 'static> Ahead<T> {
    pub const fn new() -> Self {
        Ahead(Mutex::new(None))
    }

    /// Does `work`, that somebody is going to [`Self::take`]; once, however
    /// many times it is said.
    pub fn begin(&self, path: PathBuf, work: impl FnOnce() -> T + Send + 'static) {
        lock(&self.0).get_or_insert_default().entry(path).or_insert_with(|| background(work));
    }

    /// What came of it, waiting if it is half done; nothing if nobody began it.
    pub fn take(&self, path: &Path) -> Option<T> {
        let job = lock(&self.0).as_mut()?.remove(path)?;
        job.wait()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_done_once_and_given_once() {
        static AHEAD: Ahead<u32> = Ahead::new();
        assert_eq!(AHEAD.take(Path::new("a")), None);
        AHEAD.begin("a".into(), || 1);
        AHEAD.begin("a".into(), || 2);
        assert_eq!((AHEAD.take(Path::new("b")), AHEAD.take(Path::new("a")), AHEAD.take(Path::new("a"))), (None, Some(1), None));
    }
}

//! The files of the map, read by other threads before anybody opens it:
//! some 30 MB of them, which who opens it for the first time would wait for.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use pz_classfile::Jar;
use pz_jobs::Job;

use crate::data::WorldMapCell;
use crate::streets::Street;

/// What each file has, by its path: `None` once somebody has it.
struct Ahead<T>(Mutex<Option<HashMap<String, Option<Job<T>>>>>);

impl<T: Send + 'static> Ahead<T> {
    const fn new() -> Self {
        Ahead(Mutex::new(None))
    }

    fn begin(&self, path: String, read: impl FnOnce(&str) -> T + Send + 'static) {
        let mut files = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        files.get_or_insert_default().entry(path.clone()).or_insert_with(|| Some(pz_jobs::background(move || read(&path))));
    }

    /// What `path` has, once, if it was asked for.
    fn take(&self, path: &str) -> Option<T> {
        let job = self.0.lock().unwrap_or_else(PoisonError::into_inner).as_mut()?.get_mut(path)?.take()?;
        job.wait()
    }
}

static CELLS: Ahead<Result<Vec<WorldMapCell>, String>> = Ahead::new();
static ARCHIVES: Ahead<Option<Jar>> = Ahead::new();
static STREETS: Ahead<Option<Vec<Street>>> = Ahead::new();

/// Begins to read what the map shows of the map directories `dirs`, each file
/// once. `resolve` gives the path of one of their files, as it will be asked
/// for.
pub fn read_ahead(dirs: &[String], resolve: impl Fn(&str) -> String) {
    let file = |dir: &str, name: &str| Some(resolve(&format!("{dir}/{name}"))).filter(|path| Path::new(path).exists());
    for dir in dirs {
        for path in ["worldmap-forest.xml", "worldmap.xml"].iter().filter_map(|name| file(dir, name)) {
            CELLS.begin(path, cells_of);
        }
        for path in ["pyramid.zip", "forest.pyramid.zip"].iter().filter_map(|name| file(dir, name)) {
            ARCHIVES.begin(path, archive_of);
        }
        if let Some(path) = file(dir, "streets.xml") {
            STREETS.begin(path, streets_of);
        }
    }
}

fn cells_of(path: &str) -> Result<Vec<WorldMapCell>, String> {
    let bin = format!("{path}.bin");
    if Path::new(&bin).exists() {
        crate::binary::read(Path::new(&bin))
    } else {
        crate::xml::read(Path::new(path))
    }
}

fn archive_of(path: &str) -> Option<Jar> {
    Jar::open_apart(path).ok()
}

fn streets_of(path: &str) -> Option<Vec<Street>> {
    let text = std::fs::read_to_string(path).ok()?;
    crate::streets::read(&text).inspect_err(|e| eprintln!("{path}: {e}")).ok()
}

/// The cells of a `worldmap.xml`: of its `.bin` if it has one.
pub(crate) fn cells(path: &str) -> Result<Vec<WorldMapCell>, String> {
    CELLS.take(path).unwrap_or_else(|| cells_of(path))
}

pub(crate) fn archive(path: &str) -> Option<Jar> {
    ARCHIVES.take(path).unwrap_or_else(|| archive_of(path))
}

/// The streets of a `streets.xml`; `None` if it cannot be read.
pub fn streets(path: &str) -> Option<Vec<Street>> {
    STREETS.take(path).unwrap_or_else(|| streets_of(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_read_ahead_is_the_same_file() {
        let dir = std::env::temp_dir().join(format!("pz-worldmap-ahead-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("streets.xml");
        let text = |name: &str| format!(r#"<streets><street name="{name}" width="6"><points><point x="1" y="2"/><point x="9" y="2"/></points></street></streets>"#);
        std::fs::write(&path, text("Elm St")).unwrap();
        std::fs::write(dir.join("worldmap.xml"), "<world version=\"1.0\"></world>").unwrap();
        let name = path.to_str().unwrap();
        let dirs = [dir.to_str().unwrap().to_owned(), "/nowhere".to_owned()];
        read_ahead(&dirs, str::to_owned);
        let first = streets(name).unwrap();
        assert_eq!((first.len(), first[0].name.as_str()), (1, "Elm St"));
        // It was given: the next one reads it, and asking again does not
        // read what nobody will take.
        std::fs::write(&path, text("Oak St")).unwrap();
        read_ahead(&dirs, str::to_owned);
        assert_eq!(streets(name).unwrap()[0].name, "Oak St");
        assert!(streets("/nowhere/streets.xml").is_none());
        assert!(archive("/nowhere/pyramid.zip").is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

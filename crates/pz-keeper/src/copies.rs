//! Copies of the world, each in a `.zip` that can be opened with anything.

use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};

use zip::write::SimpleFileOptions;

/// A copy that is not finished is called so.
const UNFINISHED: &str = "zip.parte";

fn all_files(root: &Path) -> io::Result<Vec<PathBuf>> {
    let (mut found, mut folders) = (Vec::new(), vec![root.to_path_buf()]);
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                folders.push(entry.path());
            } else {
                found.push(entry.path());
            }
        }
    }
    found.sort();
    Ok(found)
}

/// Copies the save in `save` into `folder`, called by the moment and by
/// `why`. The files of `instead` go in the place of those of the same name:
/// what the world has open is copied by itself.
pub fn make(save: &Path, folder: &Path, why: &str, instead: Option<&Path>) -> io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    let name = format!("{} {why}.zip", jiff::Zoned::now().strftime("%Y-%m-%d %H.%M.%S"));
    let done = folder.join(name.trim_start());
    let part = done.with_extension(UNFINISHED);
    let written = write(save, &part, instead);
    if let Err(e) = written.and_then(|()| std::fs::rename(&part, &done)) {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    Ok(done)
}

fn write(save: &Path, to: &Path, instead: Option<&Path>) -> io::Result<()> {
    let mut zip = zip::ZipWriter::new(BufWriter::with_capacity(256 << 10, File::create(to)?));
    let how = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).compression_level(Some(1));
    let mut buffer = vec![0; 64 << 10];
    for file in all_files(save)? {
        let Ok(inside) = file.strip_prefix(save) else { continue };
        let own = instead.map(|i| i.join(inside)).filter(|f| f.is_file());
        // What SQLite writes beside a database only counts for that one.
        if own.is_none() && inside.to_string_lossy().ends_with("-journal") {
            continue;
        }
        // One that has gone meanwhile is one the world has no more.
        let Ok(mut from) = File::open(own.as_ref().unwrap_or(&file)) else { continue };
        let large = from.metadata().is_ok_and(|m| m.len() >= u64::from(u32::MAX));
        zip.start_file(inside.to_string_lossy().replace('\\', "/"), how.large_file(large))?;
        loop {
            match from.read(&mut buffer)? {
                0 => break,
                n => zip.write_all(&buffer[..n])?,
            }
        }
    }
    zip.finish()?.into_inner()?.sync_all()
}

/// The copies there are, the newest first, with their size.
pub fn list(folder: &Path) -> Vec<(String, u64)> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut all: Vec<(String, u64)> = entries
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.metadata().ok()?.len())))
        .filter(|(name, _)| name.ends_with(".zip"))
        .collect();
    all.sort_by(|a, b| b.0.cmp(&a.0));
    all
}

/// Leaves the newest `keep` of those made by `why`.
pub fn tidy(folder: &Path, why: &str, keep: usize) {
    let end = format!(" {why}.zip");
    for (name, _) in list(folder).iter().filter(|(n, _)| n.ends_with(&end)).skip(keep) {
        let _ = std::fs::remove_file(folder.join(name));
    }
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    for left in entries.filter(|e| e.file_name().to_string_lossy().ends_with(UNFINISHED)) {
        let _ = std::fs::remove_file(left.path());
    }
}

/// Puts the world as it was in `copy`: if anything fails on the way, it stays
/// as it is.
pub fn put_back(copy: &Path, save: &Path) -> io::Result<()> {
    let new = save.with_extension("nuevo");
    let _ = std::fs::remove_dir_all(&new);
    let taken = take_out(copy, &new);
    if let Err(e) = taken {
        let _ = std::fs::remove_dir_all(&new);
        return Err(e);
    }
    let old = save.with_extension("viejo");
    let _ = std::fs::remove_dir_all(&old);
    if save.exists() {
        std::fs::rename(save, &old)?;
    }
    if let Err(e) = std::fs::rename(&new, save) {
        let _ = std::fs::rename(&old, save);
        return Err(e);
    }
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

fn take_out(copy: &Path, to: &Path) -> io::Result<()> {
    let mut zip = zip::ZipArchive::new(BufReader::new(File::open(copy)?))?;
    std::fs::create_dir_all(to)?;
    for i in 0..zip.len() {
        let mut from = zip.by_index(i)?;
        let inside = PathBuf::from(from.name());
        if from.is_dir() || inside.components().any(|c| !matches!(c, Component::Normal(_))) {
            continue;
        }
        let file = to.join(inside);
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        io::copy(&mut from, &mut File::create(file)?)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_world_comes_back_as_it_was() {
        let root = std::env::temp_dir().join(format!("copias-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (save, copies, own) = (root.join("mundo"), root.join("copias"), root.join("aparte"));
        std::fs::create_dir_all(save.join("map/3")).unwrap();
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(save.join("map/3/4.bin"), vec![7; 200_000]).unwrap();
        std::fs::write(save.join("vehicles.db"), "a medias").unwrap();
        std::fs::write(save.join("vehicles.db-journal"), "x").unwrap();
        std::fs::write(own.join("vehicles.db"), "entera").unwrap();
        let copy = make(&save, &copies, "auto", Some(&own)).unwrap();
        assert!(std::fs::metadata(&copy).unwrap().len() < 10_000);
        std::fs::write(save.join("map/3/4.bin"), "otra cosa").unwrap();
        std::fs::write(save.join("nuevo.bin"), "1").unwrap();
        put_back(&copy, &save).unwrap();
        assert_eq!(std::fs::read(save.join("map/3/4.bin")).unwrap(), vec![7; 200_000]);
        assert_eq!(std::fs::read_to_string(save.join("vehicles.db")).unwrap(), "entera");
        assert!(!save.join("nuevo.bin").exists() && !save.join("vehicles.db-journal").exists());
        for day in 1..5 {
            std::fs::write(copies.join(format!("2020-01-0{day} auto.zip")), "").unwrap();
        }
        std::fs::write(copies.join("2020-01-01 a mano.zip"), "").unwrap();
        tidy(&copies, "auto", 2);
        let left: Vec<String> = list(&copies).into_iter().map(|c| c.0).collect();
        assert_eq!(left.len(), 3, "{left:?}");
        assert!(left[1] == "2020-01-04 auto.zip" && left[2] == "2020-01-01 a mano.zip", "{left:?}");
        std::fs::remove_dir_all(&root).unwrap();
    }
}

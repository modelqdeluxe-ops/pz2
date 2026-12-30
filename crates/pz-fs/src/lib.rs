//! `zombie.ZomboidFileSystem`: locating game media and mod files.
//!
//! At start-up the original walks `media/` once and records every file (and
//! every directory under `media/maps/`) in `activeFileMap`, keyed by its
//! lower-cased path relative to the install (`media/lua/client/foo.lua`).
//! Loading a mod walks the mod's `common/` and version folders and overwrites
//! entries, so later mods override earlier ones and the game. Every lookup
//! (`getString`) goes through that map; nothing else touches the disk.
//!
//! Also here: mod discovery and load order (`ChooseGameInfo`, `loadMods`),
//! `LuaManager.LoadDirBase` ordering, and `.pack` reading
//! (`zombie.fileSystem.TexturePackDevice`).

pub use pz_jobs::{kept, progress};
mod files;
pub mod java;
pub mod jfile;
pub mod mods;
pub mod pack;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use files::Places;
pub use files::{FileList, Files, Layers};
use jfile::SEP;
pub use mods::{ActiveMods, GameVersion, ModInfo, PackFile, TileDef};

pub struct GameFs {
    /// Directory containing `media/` (the original's `base`), canonical.
    pub base: PathBuf,
    base_str: String,
    /// `base.lowercaseUri`'s path.
    base_lower_uri: String,
    /// `workdir`: `<base>/media`, canonical.
    media: String,
    /// `activeFileMap`: lower-cased relative path -> absolute path.
    /// (A copy of the file system shares it until one of them changes.)
    pub active_file_map: Arc<HashMap<String, Arc<str>>>,
    all_absolute_paths: Arc<HashSet<Arc<str>>>,
    /// `relativeMap`: memoised `getRelativeFile` results.
    relative_map: Mutex<HashMap<String, String>>,
    /// `Core.getGameVersion()`. The engine sets it from the installed
    /// `projectzomboid.jar`; until then it is the oldest version mods may
    /// target, so only `common/` and `42.0`-style folders are chosen.
    pub game_version: GameVersion,
    /// `TextureID.useCompressionOption`; feeds mod pack flags.
    pub texture_compression: bool,
    /// `getCacheDir()` / `Core.getMyDocumentFolder()`: `~/Zomboid-rs` by
    /// default (see [`GameFs::set_cache_dir`]).
    cache_dir: PathBuf,
    mod_folders_order: Vec<String>,
    /// Steam: `SteamWorkshop.GetInstalledItemFolders()` (each holds `mods/`).
    pub steam_item_folders: Vec<PathBuf>,
    /// Steam: `SteamWorkshop.getStageFolders()` (each holds `Contents/mods/`).
    pub workshop_stage_folders: Vec<PathBuf>,
    mod_folders: Option<Vec<String>>,
    mod_id_to_dir: HashMap<String, String>,
    /// `modDirToMod` (`getModInfoForDir`): one `Mod` per directory.
    mod_dir_to_mod: HashMap<String, ModInfo>,
    /// `ChooseGameInfo.Mods`: mod id -> directory of the chosen `Mod`.
    mods_by_id: HashMap<String, String>,
    missing_mods: HashSet<String>,
    /// `mods`: ids loaded by the last `load_mods`, in load order.
    mods: Vec<String>,
    loaded_packs: HashSet<String>,
    /// What the game's own folder has, and its name as [`folder_key`] puts it.
    folders: Arc<Listing>,
    media_key: String,
    /// The folders of [`GameFs::validate_prefix`], each by its names.
    bases: Mutex<Option<Vec<Vec<String>>>>,
}

/// Where Steam keeps the Workshop items of this game, each folder with one per item.
static WORKSHOP: std::sync::RwLock<Vec<PathBuf>> = std::sync::RwLock::new(Vec::new());

/// The folders of Workshop items to look for mods in, the ones that count
/// first; for every file system made from now on.
pub fn set_workshop_dirs(dirs: Vec<PathBuf>) {
    *WORKSHOP.write().unwrap_or_else(|e| e.into_inner()) = dirs;
}

/// The user folder whose mods count, if not that of the saves.
static MODS_OF: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

/// Takes the mods of `cache_dir`, wherever the saves are; for every file
/// system made from now on.
pub fn set_mods_of(cache_dir: PathBuf) {
    *MODS_OF.write().unwrap_or_else(|e| e.into_inner()) = Some(cache_dir);
}

/// The name every part of the game gives to a folder, and so to its files:
/// what one read or listed is there for the others.
pub fn canonical_dir(dir: &Path) -> PathBuf {
    let cwd = std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    PathBuf::from(jfile::canonical(&dir.to_string_lossy(), &cwd))
}

fn mods_of(cache_dir: &Path) -> PathBuf {
    MODS_OF.read().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(|| cache_dir.to_path_buf())
}

/// The Workshop items there are, an item once: the ones the launcher
/// downloaded, next to the saves, and the ones of [`set_workshop_dirs`].
fn workshop_items(cache_dir: &Path) -> Vec<PathBuf> {
    let mut dirs = WORKSHOP.read().unwrap_or_else(|e| e.into_inner()).clone();
    dirs.push(cache_dir.join("taller/steamapps/workshop/content/108600"));
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for dir in dirs {
        let mut here: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
        here.sort();
        items.extend(here.into_iter().filter(|p| p.join("mods").is_dir() && p.file_name().is_some_and(|n| seen.insert(n.to_owned()))));
    }
    items
}

impl GameFs {
    /// `ZomboidFileSystem.init()` with `base` as the working directory.
    pub fn new(base: impl Into<PathBuf>) -> Self {
        let base: PathBuf = base.into();
        let cwd = std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let base_str = jfile::canonical(&base.to_string_lossy(), &cwd);
        let base_lower_uri = jfile::uri_path(&java::lower(&base_str));
        let media = jfile::canonical(&format!("{base_str}{SEP}media"), &base_str);
        let mut fs = GameFs {
            base: PathBuf::from(&base_str),
            base_str,
            base_lower_uri,
            media,
            active_file_map: Arc::default(),
            all_absolute_paths: Arc::default(),
            relative_map: Mutex::new(HashMap::new()),
            game_version: GameVersion::min_required(),
            texture_compression: true,
            cache_dir: default_cache_dir(),
            mod_folders_order: vec!["workshop".into(), "steam".into(), "mods".into()],
            steam_item_folders: Vec::new(),
            workshop_stage_folders: Vec::new(),
            mod_folders: None,
            mod_id_to_dir: HashMap::new(),
            mod_dir_to_mod: HashMap::new(),
            mods_by_id: HashMap::new(),
            missing_mods: HashSet::new(),
            mods: Vec::new(),
            loaded_packs: HashSet::new(),
            folders: Arc::default(),
            media_key: String::new(),
            bases: Mutex::default(),
        };
        fs.folders = listing(&fs.media);
        let folders = fs.folders.clone();
        let (map, paths) = folders.known.get_or_init(|| {
            let files = fs.own_files();
            let files: Vec<(String, Arc<str>)> = files.into_iter().map(|(rel, abs)| (rel, abs.into())).collect();
            let paths = files.iter().map(|(_, abs)| abs.clone()).collect::<HashSet<_>>();
            (files.into_iter().collect::<HashMap<_, _>>().into(), paths.into())
        });
        (fs.active_file_map, fs.all_absolute_paths) = (map.clone(), paths.clone());
        fs.media_key = folder_key(&fs.media);
        fs
    }

    /// What the game's own folder puts in `activeFileMap`.
    fn own_files(&self) -> Vec<(String, String)> {
        let mut known = vec![(String::new(), String::new()); self.folders.files.len()];
        let mut both: Vec<_> = self.folders.files.iter().zip(&mut known).collect();
        pz_jobs::for_each(&mut both, 256, |((entry, is_dir), known)| {
            let mut abs = jfile::absolute(entry, &self.base_str);
            // A file is one whatever its case: nothing to ask the disk.
            let rel = if *is_dir { self.relative_file(entry) } else { self.relative_of(&self.base_lower_uri, entry, &abs, || false) };
            if *is_dir {
                abs.push(SEP);
            }
            **known = (java::lower(&rel), abs);
        });
        known
    }

    /// `setCacheDir`: the user folder holding `mods/`, `Saves/`, ...
    pub fn set_cache_dir(&mut self, dir: impl Into<PathBuf>) {
        self.cache_dir = dir.into();
        self.steam_item_folders = workshop_items(&mods_of(&self.cache_dir));
        self.reset_mod_folders();
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    /// `setModFoldersOrder("workshop,steam,mods")`.
    pub fn set_mod_folders_order(&mut self, s: &str) {
        self.mod_folders_order = s.split(',').map(str::to_string).collect();
    }

    /// `resetModFolders`.
    pub fn reset_mod_folders(&mut self) {
        self.mod_folders = None;
        self.forget_bases();
    }

    fn forget_bases(&mut self) {
        *self.bases.get_mut().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// `getMediaFile(sub)`.
    pub fn media_file(&self, sub: &str) -> PathBuf {
        PathBuf::from(&self.media).join(sub)
    }

    /// `getMediaRootPath()`.
    pub fn media_root(&self) -> &str {
        &self.media
    }

    /// `getRelativeFile(string)`: relative to the install when inside it,
    /// returned unchanged when outside.
    pub fn relative_file(&self, s: &str) -> String {
        self.relative_file_to(&self.base_lower_uri, s)
    }

    /// `getRelativeFile(URI root, String)`; `root` is a lower-case URI path.
    pub fn relative_file_to(&self, root: &str, s: &str) -> String {
        let abs = jfile::absolute(s, &self.base_str);
        self.relative_of(root, s, &abs, || self.is_folder(&java::lower(&abs)))
    }

    /// `new File(abs).isDirectory()`: under `media` the listing knows.
    fn is_folder(&self, abs: &str) -> bool {
        self.folder_of_media(abs).unwrap_or_else(|| Path::new(abs).is_dir())
    }

    /// Whether `abs`, as [`folder_key`] puts it, is a folder of `media`; `None` for what
    /// is not in it.
    fn folder_of_media(&self, abs: &str) -> Option<bool> {
        let rest = abs.strip_prefix(self.media_key.as_str()).filter(|_| !self.media_key.is_empty())?;
        let plain = rest.starts_with(SEP) && !rest.split(SEP).any(|p| p == "." || p == "..");
        plain.then(|| self.folders.folders.contains(&folder_key(abs)))
    }

    fn relative_of(&self, root: &str, s: &str, abs: &str, is_dir: impl FnOnce() -> bool) -> String {
        let uri = jfile::uri_path_of(&java::lower(abs), is_dir);
        match jfile::relativize(root, &uri) {
            None => s.to_string(),
            Some(mut rel) => {
                if s.ends_with('/') && !rel.ends_with('/') {
                    rel.push('/');
                }
                rel
            }
        }
    }

    fn relative_key(&self, s: &str) -> String {
        let lower = java::lower(s);
        let mut cache = self.relative_map.lock().unwrap();
        if let Some(rel) = cache.get(&lower) {
            return rel.clone();
        }
        let rel = java::lower(&self.relative_file(s));
        cache.insert(lower, rel.clone());
        rel
    }

    /// `getString(str)` when the path is known: the absolute path of the
    /// active (possibly mod-overridden) file.
    pub fn lookup(&self, s: &str) -> Option<&str> {
        self.active_file_map.get(&self.relative_key(s)).map(|p| &**p)
    }

    /// `getString(str)`: the known absolute path, or `s` itself.
    pub fn get_string(&self, s: &str) -> String {
        self.lookup(s).unwrap_or(s).to_string()
    }

    /// `getDirectoryString(str)` when known: also tries with or without a
    /// trailing '/'.
    pub fn directory_lookup(&self, s: &str) -> Option<&str> {
        if let Some(p) = self.lookup(s) {
            return Some(p);
        }
        match s.strip_suffix('/') {
            Some(t) => self.lookup(t),
            None => self.lookup(&format!("{s}/")),
        }
    }

    /// `getDirectoryString(str)`.
    pub fn get_directory_string(&self, s: &str) -> String {
        self.directory_lookup(s).unwrap_or(s).to_string()
    }

    /// `isKnownFile(str)`.
    pub fn is_known_file(&self, s: &str) -> bool {
        self.all_absolute_paths.contains(s) || self.lookup(s).is_some()
    }

    /// `getAbsolutePath(rel)`: direct map lookup of the lower-cased key.
    pub fn absolute_path(&self, rel: &str) -> Option<&str> {
        self.active_file_map.get(&java::lower(rel)).map(|p| &**p)
    }

    /// `validatePrefix(input)`: whether `input` lies inside the install, the
    /// user folder or a known mod folder. The original throws otherwise,
    /// which callers such as `Texture.getSharedTexture` treat as a failed
    /// load.
    pub fn validate_prefix(&self, input: &str) -> bool {
        let norm = |p: &str| -> Vec<String> {
            let abs = jfile::absolute(p, &self.base_str);
            // Only the names count: whether it is a folder says nothing.
            let uri = jfile::uri_normalize(&jfile::uri_path_of(&abs, || false));
            java::lower(&uri).split('/').filter(|c| !c.is_empty()).map(str::to_string).collect()
        };
        let input = norm(input);
        // The same dozens of folders for every picture there is.
        let mut bases = self.bases.lock().unwrap_or_else(|e| e.into_inner());
        let bases = bases.get_or_insert_with(|| {
            let mods = self.mod_folders.iter().flatten().map(|f| norm(f));
            mods.chain([norm(&self.cache_dir.to_string_lossy()), norm(&self.base_str)]).collect()
        });
        bases.iter().any(|b| input.starts_with(b))
    }

    /// `getAllPathsContaining(str)` (unordered, like the HashMap it scans).
    pub fn all_paths_containing(&self, s: &str) -> Vec<&str> {
        self.active_file_map.iter().filter(|(k, _)| k.contains(s)).map(|(_, v)| &**v).collect()
    }

    /// Opens a path the way the original does: `getString(rel)`, then a
    /// file relative to the working directory (the install). So
    /// "media/lua/client/Foo.lua" finds the active, possibly mod-overridden
    /// file in any case, and "stdlib.lua" finds the file beside `media/`.
    /// `None` when neither exists.
    pub fn resolve(&self, rel: &str) -> Option<PathBuf> {
        if let Some(p) = self.lookup(rel) {
            return Some(PathBuf::from(p));
        }
        let abs = jfile::absolute(rel, &self.base_str);
        // What is in `media` is known: only its folders are left.
        let there = self.folder_of_media(&folder_key(&abs)).unwrap_or_else(|| Path::new(&abs).exists());
        there.then(|| PathBuf::from(abs))
    }

    /// `LuaManager.LoadDirBase(sub)` order: game files under
    /// `media/lua/<sub>` sorted case-insensitively, then each loaded mod's
    /// files (common folder, then version folder) sorted per mod, with
    /// duplicates dropped. Entries are lower-cased keys; use
    /// [`GameFs::absolute_path`] to get the file that wins.
    pub fn lua_files(&self, sub: &str) -> Vec<String> {
        let within = format!("media/lua/{}/", java::lower(sub));
        let of = |root: &Path| -> Vec<String> {
            let files = media_files(root);
            files.iter().map(|(rel, _)| rel).filter(|rel| rel.starts_with(&within) && rel.ends_with(".lua")).cloned().collect()
        };
        let mut game = of(&self.base);
        let mut mod_files = Vec::new();
        for id in &self.mods {
            // `load_mods` already resolved and checked every loaded mod.
            let Some(m) = self.mods_by_id.get(id).and_then(|d| self.mod_dir_to_mod.get(d)) else { continue };
            if m.available != Some(true) {
                continue;
            }
            let mut list = of(m.common_dir.as_ref());
            list.extend(of(m.version_dir.as_ref()));
            list.sort_by(|a, b| java::case_insensitive_cmp(a, b));
            mod_files.extend(list);
        }
        game.sort_by(|a, b| java::case_insensitive_cmp(a, b));
        game.extend(mod_files);
        let mut seen = HashSet::new();
        game.retain(|s| seen.insert(s.clone()));
        game
    }

    // ---- mods -------------------------------------------------------------

    /// `getModVersionDirName(modDir)`: the newest `<major>.<minor>` folder not
    /// newer than the game, else "42.0".
    pub fn mod_version_dir_name(&self, mod_dir: &str) -> String {
        let game = self.game_version.as_int();
        let mut name = GameVersion::min_required().to_string();
        let mut best = GameVersion::min_required().as_int();
        if let Ok(rd) = std::fs::read_dir(mod_dir) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                let v = mods::game_version_int_from_name(&n);
                if v < best || v > game {
                    continue;
                }
                name = n;
                best = v;
            }
        }
        name
    }

    /// `getAllModFolders(out)`: mod directories (those with a mod.info in
    /// `common/` or the version folder) in search order.
    pub fn all_mod_folders(&mut self) -> Vec<String> {
        if let Some(f) = &self.mod_folders {
            return f.clone();
        }
        let mut roots: Vec<String> = Vec::new();
        for s in self.mod_folders_order.clone() {
            if s == "workshop" {
                for f in &self.workshop_stage_folders {
                    let p = f.join("Contents").join("mods");
                    if p.exists() {
                        roots.push(jfile::absolute(&p.to_string_lossy(), &self.base_str));
                    }
                }
            }
            if s == "steam" {
                for f in &self.steam_item_folders {
                    let p = f.join("mods");
                    if p.exists() {
                        roots.push(jfile::absolute(&p.to_string_lossy(), &self.base_str));
                    }
                }
            }
            if s == "mods" {
                let p = mods_of(&self.cache_dir).join("mods");
                if !p.exists() {
                    let _ = std::fs::create_dir_all(&p);
                }
                roots.push(jfile::absolute(&p.to_string_lossy(), &self.base_str));
            }
        }
        let mut result = Vec::new();
        for root in roots {
            let Ok(rd) = std::fs::read_dir(&root) else { continue };
            for e in rd.flatten() {
                let path = e.path();
                if !path.is_dir() {
                    continue;
                }
                if e.file_name().to_string_lossy().eq_ignore_ascii_case("examplemod") {
                    eprintln!("refusing to list {}", e.file_name().to_string_lossy());
                    continue;
                }
                let p = path.to_string_lossy().into_owned();
                let ver = self.mod_version_dir_name(&p);
                if !path.join("common").join("mod.info").exists() && !path.join(&ver).join("mod.info").exists() {
                    continue;
                }
                result.push(jfile::absolute(&p, &self.base_str));
            }
        }
        self.mod_folders = Some(result.clone());
        self.forget_bases();
        result
    }

    /// `getModInfoForDir(dir)`: creates the per-directory `Mod` on demand.
    fn mod_for_dir(&mut self, dir: &str) -> &mut ModInfo {
        if !self.mod_dir_to_mod.contains_key(dir) {
            let common = jfile::absolute(&format!("{dir}{SEP}common"), &self.base_str);
            let version = jfile::absolute(&format!("{dir}{SEP}{}", self.mod_version_dir_name(dir)), &self.base_str);
            self.mod_dir_to_mod.insert(dir.to_string(), ModInfo::new(dir, common, version));
        }
        self.mod_dir_to_mod.get_mut(dir).unwrap()
    }

    /// `ChooseGameInfo.readModInfoAux(dir)`; returns the mod's directory
    /// (its identity) when the mod.info was read successfully.
    fn read_mod_info_aux(&mut self, dir: &str) -> Option<String> {
        let compression = self.texture_compression;
        let m = self.mod_for_dir(dir);
        if m.read {
            return m.valid.then(|| dir.to_string());
        }
        m.read = true;
        let mut path = format!("{}{SEP}mod.info", m.version_dir);
        if !Path::new(&path).exists() {
            path = format!("{}{SEP}mod.info", m.common_dir);
            if !Path::new(&path).exists() {
                eprintln!("can't find \"{dir}\"");
                return None;
            }
        }
        let resolved = self.get_string(&path);
        let bytes = kept::read(Path::new(&resolved)).ok()?;
        let text = java::decode_utf8(&bytes);
        let m = self.mod_dir_to_mod.get_mut(dir).unwrap();
        if !m.apply_mod_info(&text, compression, |p| Path::new(p).exists()) {
            return None;
        }
        // TODO(pz-text): `Translator.readModTranslation(mod)`.
        m.valid = true;
        Some(dir.to_string())
    }

    /// `ChooseGameInfo.readModInfo(dir)`: also registers the mod by id,
    /// preferring the directory that comes first in the search order.
    pub fn read_mod_info(&mut self, dir: &str) -> Option<&ModInfo> {
        let dir = self.read_mod_info_aux(dir)?;
        self.register_mod(&dir);
        self.mod_dir_to_mod.get(&dir)
    }

    fn register_mod(&mut self, dir: &str) {
        let id = self.mod_dir_to_mod[dir].id.clone();
        match self.mods_by_id.get(&id).cloned() {
            None => {
                self.mods_by_id.insert(id, dir.to_string());
            }
            Some(existing) if existing != dir => {
                let folders = self.all_mod_folders();
                let idx = |d: &str| folders.iter().position(|f| f == d).map_or(-1, |i| i as i64);
                if idx(dir) < idx(&existing) {
                    self.mods_by_id.insert(id, dir.to_string());
                }
            }
            Some(_) => {}
        }
    }

    /// `ChooseGameInfo.getModDetails(id)`; returns the mod's directory.
    pub fn mod_details(&mut self, id: &str) -> Option<String> {
        if self.missing_mods.contains(id) {
            return None;
        }
        if let Some(dir) = self.mods_by_id.get(id) {
            return Some(dir.clone());
        }
        let dir = self.mod_id_to_dir.get(id).cloned();
        if dir.is_none() {
            for folder in self.all_mod_folders() {
                let Some(found) = self.read_mod_info_aux(&folder) else { continue };
                self.register_mod(&found);
                let found_id = self.mod_dir_to_mod[&found].id.clone();
                self.mod_id_to_dir.entry(found_id.clone()).or_insert_with(|| folder.clone());
                if found_id == id {
                    return Some(found);
                }
            }
        }
        match dir.and_then(|d| self.read_mod_info_aux(&d)) {
            Some(d) => {
                self.register_mod(&d);
                Some(d)
            }
            None => {
                self.missing_mods.insert(id.to_string());
                None
            }
        }
    }

    /// The `Mod` read from `dir` (see [`GameFs::mod_details`]).
    pub fn mod_info(&self, dir: &str) -> Option<&ModInfo> {
        self.mod_dir_to_mod.get(dir)
    }

    /// `ChooseGameInfo.getAvailableModDetails(id)`; returns the directory.
    pub fn available_mod_dir(&mut self, id: &str) -> Option<String> {
        let dir = self.mod_details(id)?;
        self.is_available(&dir).then_some(dir)
    }

    /// `Mod.isAvailable()`: version range of the mod and, recursively, of
    /// everything it requires. Cached per mod, as in the original.
    pub fn is_available(&mut self, dir: &str) -> bool {
        if let Some(a) = self.mod_dir_to_mod[dir].available {
            return a;
        }
        let game = self.game_version.clone();
        let ok = self.mod_dir_to_mod[dir].is_available_self(&game) && {
            let mut seen = vec![self.mod_dir_to_mod[dir].id.clone()];
            self.is_available_required(dir, &mut seen)
        };
        self.mod_dir_to_mod.get_mut(dir).unwrap().available = Some(ok);
        ok
    }

    fn is_available_required(&mut self, dir: &str, seen: &mut Vec<String>) -> bool {
        let Some(require) = self.mod_dir_to_mod[dir].require.clone() else { return true };
        let game = self.game_version.clone();
        for r in require {
            let id = java::trim(&r).to_string();
            if seen.contains(&id) {
                continue;
            }
            seen.push(id.clone());
            let Some(d) = self.mod_details(&id) else { return false };
            if !self.mod_dir_to_mod[&d].is_available_self(&game) || !self.is_available_required(&d, seen) {
                return false;
            }
        }
        true
    }

    /// `setModIdToDir(id, dir)`.
    pub fn set_mod_id_to_dir(&mut self, id: &str, dir: &str) {
        self.mod_id_to_dir.entry(id.to_string()).or_insert_with(|| dir.to_string());
    }

    /// `getModDir(id)`.
    pub fn mod_dir(&self, id: &str) -> Option<&str> {
        self.mod_id_to_dir.get(id).map(String::as_str)
    }

    /// `loadModAndRequired`: `Some(id)` names the mod that was missing.
    fn load_mod_and_required(&mut self, id: &str, ordered: &mut Vec<String>) -> Option<String> {
        if id.is_empty() {
            return None;
        }
        if id.eq_ignore_ascii_case("examplemod") {
            eprintln!("refusing to load {id}");
            return None;
        }
        if ordered.iter().any(|o| o == id) {
            return None;
        }
        let Some(dir) = self.available_mod_dir(id) else {
            eprintln!("required mod \"{id}\" not found");
            return Some(id.to_string());
        };
        if let Some(require) = self.mod_dir_to_mod[&dir].require.clone() {
            if let Some(fail) = self.load_mods_aux(&require, ordered) {
                return Some(fail);
            }
        }
        ordered.push(id.to_string());
        None
    }

    /// `loadModsAux(toLoad, ordered)`.
    pub fn load_mods_aux(&mut self, to_load: &[String], ordered: &mut Vec<String>) -> Option<String> {
        to_load.iter().find_map(|id| self.load_mod_and_required(id, ordered))
    }

    /// `loadMods(List)`: orders mods after their requirements, then lets each
    /// override files in the active file map.
    pub fn load_mods(&mut self, to_load: &[String]) {
        let mut ordered = Vec::new();
        for id in to_load {
            self.load_mod_and_required(id, &mut ordered);
        }
        self.mods = ordered.clone();
        // What each one has, all looked at once: they are apart in the disk.
        let mut roots = Vec::new();
        for id in &ordered {
            let Some(dir) = self.mod_id_to_dir.get(id).cloned() else { continue };
            let m = self.mod_for_dir(&dir);
            roots.extend([m.common_dir.clone(), m.version_dir.clone()].map(|root| (root, Arc::default())));
        }
        pz_jobs::for_each(&mut roots, 1, |(root, has)| *has = listing(root));
        let roots: HashMap<String, Arc<Listing>> = roots.into_iter().collect();
        for id in ordered {
            self.load_mod_from(&id, &roots);
        }
    }

    /// `getModIDs()`.
    pub fn mod_ids(&self) -> &[String] {
        &self.mods
    }

    /// `loadMod(id)`.
    pub fn load_mod(&mut self, id: &str) {
        self.load_mod_from(id, &HashMap::new());
    }

    fn load_mod_from(&mut self, id: &str, looked: &HashMap<String, Arc<Listing>>) {
        let Some(dir) = self.mod_id_to_dir.get(id).cloned() else { return };
        eprintln!("loading {id}");
        let (common, version) = {
            let m = self.mod_for_dir(&dir);
            (m.common_dir.clone(), m.version_dir.clone())
        };
        let mut map = std::mem::take(&mut self.active_file_map);
        let mut paths = std::mem::take(&mut self.all_absolute_paths);
        let (own_map, own_paths) = (Arc::make_mut(&mut map), Arc::make_mut(&mut paths));
        for root in [common, version] {
            // `new File(dir.toLowerCase()).toURI()`.
            let root_uri = jfile::uri_path(&jfile::absolute(&java::lower(&root), &self.base_str));
            let list = looked.get(&root).cloned().unwrap_or_else(|| listing(&root));
            for (entry, is_dir) in &list.files {
                let abs: Arc<str> = jfile::absolute(entry, &self.base_str).into();
                let rel = java::lower(&self.relative_of(&root_uri, entry, &abs, || *is_dir));
                if own_map.contains_key(&rel) && !rel.ends_with("mod.info") && !rel.ends_with("poster.png") {
                    eprintln!("mod \"{id}\" overrides {rel}");
                }
                own_map.insert(rel, abs.clone());
                own_paths.insert(abs);
            }
        }
        (self.active_file_map, self.all_absolute_paths) = (map, paths);
    }

    /// `readDefaultModsTxt`: `mods/default.txt`, after folding in (and
    /// deleting) a legacy `mods/loaded.txt`.
    pub fn read_default_mods(&mut self) -> ActiveMods {
        let dir = self.cache_dir.join("mods");
        let loaded = dir.join("loaded.txt");
        if loaded.exists() {
            if let Ok(bytes) = std::fs::read(&loaded) {
                let text = java::decode_utf8(&bytes);
                let mut current = mods::read_active_mods(&dir.join("default.txt")).unwrap_or_default();
                current.mods.extend(java::read_lines(&text).into_iter().map(java::trim).filter(|s| !s.is_empty()).map(str::to_string));
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::fs::write(dir.join("default.txt"), mods::active_mods_to_string(&current));
            }
            let _ = std::fs::remove_file(&loaded);
        }
        mods::read_active_mods(&dir.join("default.txt")).unwrap_or_default()
    }

    /// A second look at the same files, with the mods there are now.
    pub fn snapshot(&self) -> Self {
        Self {
            base: self.base.clone(),
            base_str: self.base_str.clone(),
            base_lower_uri: self.base_lower_uri.clone(),
            media: self.media.clone(),
            active_file_map: self.active_file_map.clone(),
            all_absolute_paths: self.all_absolute_paths.clone(),
            relative_map: Mutex::default(),
            game_version: self.game_version.clone(),
            texture_compression: self.texture_compression,
            cache_dir: self.cache_dir.clone(),
            mod_folders_order: self.mod_folders_order.clone(),
            steam_item_folders: self.steam_item_folders.clone(),
            workshop_stage_folders: self.workshop_stage_folders.clone(),
            mod_folders: self.mod_folders.clone(),
            mod_id_to_dir: self.mod_id_to_dir.clone(),
            mod_dir_to_mod: self.mod_dir_to_mod.clone(),
            mods_by_id: self.mods_by_id.clone(),
            missing_mods: self.missing_mods.clone(),
            mods: self.mods.clone(),
            loaded_packs: self.loaded_packs.clone(),
            folders: self.folders.clone(),
            media_key: self.media_key.clone(),
            bases: Mutex::default(),
        }
    }

    /// The folders of the loaded mods, in the order they are looked in:
    /// what a later one has takes the place of what an earlier one does.
    pub fn mod_roots(&mut self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for id in self.mods.clone() {
            let Some(dir) = self.available_mod_dir(&id) else { continue };
            let m = &self.mod_dir_to_mod[&dir];
            out.extend([&m.common_dir, &m.version_dir].map(PathBuf::from));
        }
        out
    }

    /// `loadModTileDefs`: the tile definitions the loaded mods bring, and
    /// the number of each. A number is of whoever asks for it first.
    pub fn mod_tile_definitions(&mut self) -> Vec<(PathBuf, i32)> {
        let mut out: Vec<(PathBuf, i32)> = Vec::new();
        for id in self.mods.clone() {
            let Some(dir) = self.available_mod_dir(&id) else { continue };
            for def in self.mod_dir_to_mod[&dir].tile_defs.clone() {
                if out.iter().any(|(_, n)| *n == def.file_number) {
                    eprintln!("tiledef fileNumber {} used by more than one mod", def.file_number);
                    continue;
                }
                let path = java::lower(&self.relative_file(&format!("media/{}.tiles", def.name)));
                match self.active_file_map.get(&path) {
                    Some(file) => out.push((PathBuf::from(&**file), def.file_number)),
                    None => eprintln!("tiledef file \"{}\" needed by {id} not found", def.name),
                }
            }
        }
        out
    }

    /// `loadModPackFiles`: the texture packs the loaded mods declare, as
    /// `(pack name, flags, mod id)` in the order `GameWindow.LoadTexturePack`
    /// should be called. Packs already returned are skipped.
    pub fn mod_pack_files(&mut self) -> Vec<(String, i32, String)> {
        let mut out = Vec::new();
        for id in self.mods.clone() {
            let Some(dir) = self.available_mod_dir(&id) else { continue };
            for pack in self.mod_dir_to_mod[&dir].packs.clone() {
                let path = format!("media/texturepacks/{}.pack", pack.name);
                if !self.active_file_map.contains_key(&java::lower(&self.relative_file(&path))) {
                    eprintln!("pack file \"{}\" needed by {id} not found", pack.name);
                    continue;
                }
                let file = self.get_string(&path);
                if self.loaded_packs.contains(&file) {
                    continue;
                }
                out.push((pack.name.clone(), pack.flags, id.clone()));
                self.loaded_packs.insert(file);
            }
        }
        out
    }
}

/// Default user folder. The original uses `<user.home>/Zomboid`; the port
/// keeps its own `<user.home>/Zomboid-rs` so it never writes into the
/// installed game's saves, options or mod lists. Engines may point it
/// elsewhere with [`GameFs::set_cache_dir`].
fn default_cache_dir() -> PathBuf {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).unwrap_or_default();
    PathBuf::from(home).join("Zomboid-rs")
}

/// What [`GameFs`] keeps of the game's own files.
type Known = (Arc<HashMap<String, Arc<str>>>, Arc<HashSet<Arc<str>>>);

/// What there is under a folder: asking the disk again for each file is what
/// most of a start went in, above all on Windows, where the antivirus looks
/// at every question.
#[derive(Default)]
struct Listing {
    /// Each file, and the folders below `media/maps/` (`true`).
    files: Vec<(String, bool)>,
    /// Every folder ([`folder_key`]).
    folders: HashSet<String>,
    /// [`media_files`].
    media: OnceLock<Files>,
    /// What [`GameFs::new`] makes of it.
    known: OnceLock<Known>,
    /// Each folder as it is written.
    dirs: Vec<String>,
    tree: OnceLock<Tree>,
}

/// What each folder has, and every file, by [`path_key`]: where they are in
/// `Listing::files` and, the folders, in `Listing::dirs`.
#[derive(Default)]
struct Tree {
    folders: HashMap<String, (Vec<u32>, Vec<u32>)>,
    files: Places,
}

/// A path as [`Tree`] compares it: as the system does, whether or not it
/// ends in a bar.
fn path_key(path: &Path) -> String {
    let path: PathBuf = path.components().collect();
    let path = path.to_string_lossy();
    if cfg!(windows) { java::lower(&path).replace('\\', "/") } else { path.into_owned() }
}

impl Listing {
    fn tree(&self) -> &Tree {
        self.tree.get_or_init(|| {
            let mut folders: HashMap<_, (Vec<u32>, Vec<u32>)> = self.dirs.iter().map(|d| (path_key(Path::new(d)), Default::default())).collect();
            for (i, (file, _)) in self.files.iter().enumerate().filter(|(_, (_, folder))| !folder) {
                if let Some(of) = Path::new(file).parent().and_then(|parent| folders.get_mut(&path_key(parent))) {
                    of.0.push(i as u32);
                }
            }
            for (i, dir) in self.dirs.iter().enumerate() {
                if let Some(of) = Path::new(dir).parent().and_then(|parent| folders.get_mut(&path_key(parent))) {
                    of.1.push(i as u32);
                }
            }
            let files = Places::of(self.files.iter().map(|(file, _)| path_key(Path::new(file))), |i, key| self.is_file_at(i, key));
            Tree { folders, files }
        })
    }

    fn is_file_at(&self, i: usize, key: &str) -> bool {
        path_key(Path::new(&self.files[i].0)) == key
    }

    fn entries(&self, folder: &Path) -> Vec<(PathBuf, bool)> {
        let Some((files, dirs)) = self.tree().folders.get(&path_key(folder)) else { return Vec::new() };
        let files = files.iter().map(|&i| (PathBuf::from(&self.files[i as usize].0), false));
        files.chain(dirs.iter().map(|&i| (PathBuf::from(&self.dirs[i as usize]), true))).collect()
    }

    fn is_file(&self, path: &Path) -> bool {
        self.tree().files.find(&path_key(path), |i, key| self.is_file_at(i, key)).is_some_and(|i| !self.files[i].1)
    }
}

/// The listing kept that has `path`, if one has.
fn listing_with(path: &Path) -> Option<Arc<Listing>> {
    if !KEEP.load(Ordering::Relaxed) || path.components().any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::CurDir)) {
        return None;
    }
    let kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let kept = kept.as_ref()?;
    path.ancestors().find_map(|folder| kept.get(&path_key(folder))).cloned()
}

/// What is in `folder`, and which of it are folders, in any order: of the
/// game's `media` and of the mods it is known without asking the disk.
pub fn entries(folder: &Path) -> Vec<(PathBuf, bool)> {
    if let Some(list) = listing_with(folder) {
        return list.entries(folder);
    }
    let is_folder = |e: &std::fs::DirEntry| e.file_type().is_ok_and(|t| if t.is_symlink() { e.path().is_dir() } else { t.is_dir() });
    std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| (e.path(), is_folder(&e))).collect()
}

/// Whether there is a file at `path`, asking the disk as [`entries`] does.
pub fn is_file(path: &Path) -> bool {
    listing_with(path).map_or_else(|| path.is_file(), |list| list.is_file(path))
}

/// A folder's path as the system compares it.
fn folder_key(abs: &str) -> String {
    if cfg!(windows) { java::lower(abs) } else { abs.to_string() }
}

/// Keep what the game's own folder and those of the mods have for as long as
/// the program runs: the menu and the game each look at them, and with dozens
/// of mods they are thousands of folders.
static KEEP: AtomicBool = AtomicBool::new(false);
static KEPT: Mutex<Option<HashMap<String, Arc<Listing>>>> = Mutex::new(None);

/// The game's folder and those of the mods will not change while this program runs.
pub fn keep_listing() {
    KEEP.store(true, Ordering::Relaxed);
}

fn listing(folder: &str) -> Arc<Listing> {
    let kept = || KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let keep = KEEP.load(Ordering::Relaxed);
    if keep {
        if let Some(l) = kept().as_ref().and_then(|k| k.get(&path_key(Path::new(folder)))) {
            return l.clone();
        }
    }
    let mut l = Listing::default();
    search_folders(Path::new(folder), &mut l);
    let l = Arc::new(l);
    if keep {
        kept().get_or_insert_default().insert(path_key(Path::new(folder)), l.clone());
    }
    l
}

/// Every file in the `media` of `root`, the game's folder or one of a mod
/// ([`GameFs::mod_roots`]): its path from `root` in lower case with `/`, and
/// where it is.
pub fn media_files(root: &Path) -> Files {
    let list = listed(root);
    let files = || within(root, list.files.iter().filter(|(_, folder)| !folder).map(|(file, _)| file.as_str()));
    list.media.get_or_init(|| Arc::new(FileList::new(files()))).clone()
}

/// Every folder in the `media` of `root`, as [`media_files`] gives the files.
pub fn media_folders(root: &Path) -> Vec<(String, PathBuf)> {
    within(root, listed(root).folders.iter().map(String::as_str))
}

/// The game is looked at from its `media`, a mod whole.
fn listed(root: &Path) -> Arc<Listing> {
    let root = root.to_string_lossy();
    let media = format!("{root}{SEP}media");
    let known = KEPT.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|k| [&*root, &media].iter().find_map(|f| k.get(&path_key(Path::new(f))))).cloned();
    known.unwrap_or_else(|| listing(&media))
}

fn within<'a>(root: &Path, paths: impl Iterator<Item = &'a str>) -> Vec<(String, PathBuf)> {
    let skip = root.to_string_lossy().trim_end_matches(['/', '\\']).len() + 1;
    let rel = |path: &str| Some(java::lower(path.get(skip..)?).replace('\\', "/")).filter(|r| r.starts_with("media/"));
    paths.filter_map(|path| Some((rel(path)?, PathBuf::from(path)))).collect()
}

/// `ZomboidFileSystem.searchFolders(File)`: every file, plus directories
/// whose path contains `media/maps/`. Paths use '/' and lose any "./".
fn search_folders(dir: &Path, out: &mut Listing) {
    search(dir, dir.is_dir(), out);
}

fn search(path: &Path, is_dir: bool, out: &mut Listing) {
    let abs = path.to_string_lossy();
    let shown = abs.replace('\\', "/").replace("./", "");
    if !is_dir {
        out.files.push((shown, false));
        return;
    }
    out.folders.insert(folder_key(&abs));
    out.dirs.push(shown.clone());
    if shown.contains("media/maps/") {
        out.files.push((shown, true));
    }
    let Ok(rd) = std::fs::read_dir(path) else { return };
    for e in rd.flatten() {
        let child = PathBuf::from(format!("{abs}{SEP}{}", e.file_name().to_string_lossy()));
        // The listing says what each one is, but for the links.
        let is_dir = match e.file_type() {
            Ok(t) if !t.is_symlink() => t.is_dir(),
            _ => child.is_dir(),
        };
        // In Windows the listing has the size and the time too, for free.
        #[cfg(windows)]
        if let (false, Ok(m)) = (is_dir, e.metadata()) {
            kept::seen(&child, m.len(), m.modified());
        }
        search(&child, is_dir, out);
    }
}

#[cfg(test)]
mod tests;

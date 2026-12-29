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
pub mod java;
pub mod jfile;
pub mod mods;
pub mod pack;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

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
    pub active_file_map: HashMap<String, String>,
    all_absolute_paths: HashSet<String>,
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
}

/// Where Steam keeps the Workshop items of this game, each folder with one per item.
static WORKSHOP: std::sync::RwLock<Vec<PathBuf>> = std::sync::RwLock::new(Vec::new());

/// The folders of Workshop items to look for mods in, the ones that count
/// first; for every file system made from now on.
pub fn set_workshop_dirs(dirs: Vec<PathBuf>) {
    *WORKSHOP.write().unwrap_or_else(|e| e.into_inner()) = dirs;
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
            active_file_map: HashMap::new(),
            all_absolute_paths: HashSet::new(),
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
        };
        let listed = listing(&fs.media);
        for (entry, is_dir) in &listed.files {
            let mut abs = jfile::absolute(entry, &fs.base_str);
            // A file is one whatever its case: nothing to ask the disk.
            let rel = if *is_dir { fs.relative_file(entry) } else { fs.relative_of(&fs.base_lower_uri, entry, &abs, || false) };
            if *is_dir {
                abs.push(SEP);
            }
            fs.active_file_map.insert(java::lower(&rel), abs.clone());
            fs.all_absolute_paths.insert(abs);
        }
        fs.folders = listed;
        fs.media_key = folder_key(&fs.media);
        fs
    }

    /// `setCacheDir`: the user folder holding `mods/`, `Saves/`, ...
    pub fn set_cache_dir(&mut self, dir: impl Into<PathBuf>) {
        self.cache_dir = dir.into();
        self.steam_item_folders = workshop_items(&self.cache_dir);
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
        self.active_file_map.get(&self.relative_key(s)).map(String::as_str)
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
        self.active_file_map.get(&java::lower(rel)).map(String::as_str)
    }

    /// `validatePrefix(input)`: whether `input` lies inside the install, the
    /// user folder or a known mod folder. The original throws otherwise,
    /// which callers such as `Texture.getSharedTexture` treat as a failed
    /// load.
    pub fn validate_prefix(&self, input: &str) -> bool {
        let norm = |p: &str| -> Vec<String> {
            let abs = jfile::absolute(p, &self.base_str);
            let uri = jfile::uri_normalize(&jfile::uri_path(&abs));
            java::lower(&uri).split('/').filter(|c| !c.is_empty()).map(str::to_string).collect()
        };
        let input = norm(input);
        let mut bases: Vec<String> = self.mod_folders.clone().unwrap_or_default();
        bases.push(self.cache_dir.to_string_lossy().into_owned());
        bases.push(self.base_str.clone());
        bases.iter().any(|b| input.starts_with(&norm(b)))
    }

    /// `getAllPathsContaining(str)` (unordered, like the HashMap it scans).
    pub fn all_paths_containing(&self, s: &str) -> Vec<&str> {
        self.active_file_map.iter().filter(|(k, _)| k.contains(s)).map(|(_, v)| v.as_str()).collect()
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
        let mut game = Vec::new();
        let dir = self.media_file(&format!("lua{SEP}{sub}"));
        let base_uri = self.base_lower_uri.clone();
        self.lua_search(&base_uri, &dir.to_string_lossy(), &mut game);
        let mut mod_files = Vec::new();
        for id in &self.mods {
            // `load_mods` already resolved and checked every loaded mod.
            let Some(m) = self.mods_by_id.get(id).and_then(|d| self.mod_dir_to_mod.get(d)) else { continue };
            if m.available != Some(true) {
                continue;
            }
            let (common, version) = (m.common_dir.clone(), m.version_dir.clone());
            let mut list = Vec::new();
            for root in [common, version] {
                let uri = jfile::uri_path(&java::lower(&jfile::canonical(&root, &self.base_str)));
                let media = canonical_child(&root, "media");
                let lua = canonical_child(&media, "lua");
                let subdir = canonical_child(&lua, sub);
                self.lua_search(&uri, &subdir, &mut list);
            }
            list.sort_by(|a, b| java::case_insensitive_cmp(a, b));
            mod_files.extend(list);
        }
        game.sort_by(|a, b| java::case_insensitive_cmp(a, b));
        game.extend(mod_files);
        let mut seen = HashSet::new();
        game.retain(|s| seen.insert(s.clone()));
        game
    }

    /// `LuaManager.searchFolders(URI, File)`.
    fn lua_search(&self, root: &str, path: &str, out: &mut Vec<String>) {
        let p = Path::new(path);
        if p.is_dir() {
            let Ok(rd) = std::fs::read_dir(p) else { return };
            let parent = jfile::canonical(path, &self.base_str);
            for e in rd.flatten() {
                let child = format!("{parent}{SEP}{}", e.file_name().to_string_lossy());
                self.lua_search(root, &child, out);
            }
        } else {
            let abs = jfile::absolute(path, &self.base_str);
            if abs.to_lowercase().ends_with(".lua") {
                out.push(java::lower(&self.relative_file_to(root, &abs)));
            }
        }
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
                let p = self.cache_dir.join("mods");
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
        for id in ordered {
            self.load_mod(&id);
        }
    }

    /// `getModIDs()`.
    pub fn mod_ids(&self) -> &[String] {
        &self.mods
    }

    /// `loadMod(id)`.
    pub fn load_mod(&mut self, id: &str) {
        let Some(dir) = self.mod_id_to_dir.get(id).cloned() else { return };
        eprintln!("loading {id}");
        let (common, version) = {
            let m = self.mod_for_dir(&dir);
            (m.common_dir.clone(), m.version_dir.clone())
        };
        for root in [common, version] {
            // `new File(dir.toLowerCase()).toURI()`.
            let root_uri = jfile::uri_path(&jfile::absolute(&java::lower(&root), &self.base_str));
            let mut list = Listing::default();
            search_folders(Path::new(&root), &mut list);
            for (entry, is_dir) in list.files {
                let rel = if is_dir {
                    self.relative_file_to(&root_uri, &entry)
                } else {
                    self.relative_of(&root_uri, &entry, &jfile::absolute(&entry, &self.base_str), || false)
                };
                let rel = java::lower(&rel);
                if self.active_file_map.contains_key(&rel) && !rel.ends_with("mod.info") && !rel.ends_with("poster.png") {
                    eprintln!("mod \"{id}\" overrides {rel}");
                }
                let abs = jfile::absolute(&entry, &self.base_str);
                self.active_file_map.insert(rel, abs.clone());
                self.all_absolute_paths.insert(abs);
            }
        }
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
        let relative = self.relative_map.lock().map(|m| m.clone()).unwrap_or_default();
        Self {
            base: self.base.clone(),
            base_str: self.base_str.clone(),
            base_lower_uri: self.base_lower_uri.clone(),
            media: self.media.clone(),
            active_file_map: self.active_file_map.clone(),
            all_absolute_paths: self.all_absolute_paths.clone(),
            relative_map: Mutex::new(relative),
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
                    Some(file) => out.push((PathBuf::from(file), def.file_number)),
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

/// `getCanonicalFile(parent, child)`: the first entry of `parent` whose name
/// equals `child` ignoring case, else `parent/child`.
fn canonical_child(parent: &str, child: &str) -> String {
    if let Ok(rd) = std::fs::read_dir(parent) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if java::case_insensitive_cmp(&n, child).is_eq() {
                return format!("{parent}{SEP}{n}");
            }
        }
    }
    format!("{parent}{SEP}{child}")
}

/// What there is under a folder: asking the disk again for each file is what
/// most of a start went in, above all on Windows, where the antivirus looks
/// at every question.
#[derive(Default)]
struct Listing {
    /// Each file, and the folders below `media/maps/` (`true`).
    files: Vec<(String, bool)>,
    /// Every folder ([`folder_key`]).
    folders: HashSet<String>,
}

/// A folder's path as the system compares it.
fn folder_key(abs: &str) -> String {
    if cfg!(windows) { java::lower(abs) } else { abs.to_string() }
}

/// Keep what the game's own folder has for as long as the program runs: the
/// menu and the game each look at it.
static KEEP: AtomicBool = AtomicBool::new(false);
static KEPT: Mutex<Option<(String, Arc<Listing>)>> = Mutex::new(None);

/// The game's folder will not change while this program runs.
pub fn keep_listing() {
    KEEP.store(true, Ordering::Relaxed);
}

fn listing(media: &str) -> Arc<Listing> {
    let keep = KEEP.load(Ordering::Relaxed);
    if keep {
        if let Some((of, l)) = &*KEPT.lock().unwrap_or_else(|e| e.into_inner()) {
            if of == media {
                return l.clone();
            }
        }
    }
    let mut l = Listing::default();
    search_folders(Path::new(media), &mut l);
    let l = Arc::new(l);
    if keep {
        *KEPT.lock().unwrap_or_else(|e| e.into_inner()) = Some((media.to_string(), l.clone()));
    }
    l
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

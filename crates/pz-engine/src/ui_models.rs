//! The engine's [`UIModelRenderer`]: `UI3DModel` avatars (character
//! creation's preview and friends) built from their `AnimatedModel` state
//! — the human visual and worn items as a [`ModelSlot`] with composited
//! textures, posed by the model's anim set and action group — and drawn
//! with [`ui_model_draws`] through the UI's own camera.
//!
//! The assets load on first use: the media index, the body skeletons with
//! the anim set's clips (from `anims_X/Bob` and `anims_X/Kate`), the
//! hair/beard styles and clothing item files. Texture compositing
//! (`ModelInstanceTextureCreator`) needs the GPU, so a rebuilt model's
//! jobs wait for [`UiModels::prepare`], which the frame calls before the UI
//! renders; until then the model it replaces stays on screen.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use pz_anim::library::ClipLibrary;
use pz_anim::{AnimationSet, SharedRig};
use pz_character_model::combine::run_jobs;
use pz_character_model::data::{
    ClothingItem, HumanModel, Population, ResolvedItemVisual,
};
use pz_character_model::items::{AttachedModel, EquippedModels, HeldItem};
use pz_character_model::model_tree::{human_body_script, CharacterModelInput, ModelInstance, ModelSlot, TextureSource};
use pz_character_model::render::{LoadedMesh, ModelResources};
use pz_character_model::resources::{MediaModelResources, MeshRead, MeshToRead, TextureLoader};
use pz_character_model::texture_creator::{create_textures, SmartTextureJob, TextureCreatorInput};
use pz_scripts::objects::models::{AnimationsMesh, ModelScript};
use pz_scripts::{ScriptManager, ScriptType};
use pz_character_model::ui_model::{ui_model_draws, AvatarAnimation, UiModelCamera};
use pz_characters::character::state::action::ActionGroups;
use pz_fs::GameFs;
use pz_lua_api::bind_ui3d::{AnimatedModel, UIModelRenderer, UIModelView};
use pz_model::assets::{resolve_clip, resolve_model_file, AssetKind, MediaIndex, ModelFileType};
use pz_model::loader::{load_animation, load_mesh, MeshParams};
use pz_model::SkinningData;
use pz_render::image::ImageData;
use rustc_hash::FxHashMap;
use pz_render::{flags, DrawCmd, Texture, TextureManager};

/// `GameTime.getTimeDelta()` with `fpsMultiplier` at 100, as
/// `setModelData` and `renderMain` force it for an instant pose.
const DT100: f32 = 100.0 / 60.0;

/// Texture files through the shared texture manager.
struct Files {
    tm: Rc<RefCell<TextureManager>>,
    cache: RefCell<HashMap<PathBuf, Option<Texture>>>,
    /// The ones on their way, read on threads of their own.
    coming: RefCell<Option<Pictures>>,
}

/// The pixels of a file, `None` for one that is not there or is no picture.
fn read_picture(path: &Path) -> Option<ImageData> {
    let file = pz_jobs::kept::read(path).ok()?;
    ImageData::from_png(std::io::Cursor::new(file), false).ok()
}

/// The threads that read pictures: unpacking those of the things of a street
/// one after the other stopped the game for half a second.
struct Pictures {
    ask: std::sync::mpsc::Sender<PathBuf>,
    done: std::sync::mpsc::Receiver<(PathBuf, Option<ImageData>)>,
    asked: std::collections::HashSet<PathBuf>,
}

impl Pictures {
    const THREADS: usize = 2;

    fn new() -> Option<Self> {
        let (ask, asked) = std::sync::mpsc::channel::<PathBuf>();
        let (tell, done) = std::sync::mpsc::channel();
        let asked = std::sync::Arc::new(std::sync::Mutex::new(asked));
        for _ in 0..Self::THREADS {
            let (asked, tell) = (asked.clone(), tell.clone());
            std::thread::Builder::new()
                .name("texturas".into())
                .spawn(move || loop {
                    let next = asked.lock().unwrap_or_else(|e| e.into_inner()).recv();
                    let Ok(path) = next else { break };
                    let read = std::panic::catch_unwind(|| read_picture(&path)).ok().flatten();
                    if tell.send((path, read)).is_err() {
                        break;
                    }
                })
                .ok()?;
        }
        Some(Pictures { ask, done, asked: Default::default() })
    }
}

impl Files {
    /// How many pictures at most become textures in one frame: each has to
    /// go to the card as well.
    const EACH_FRAME: usize = 4;

    fn keep(&self, path: PathBuf, read: Option<ImageData>) -> Option<Texture> {
        let t = read.map(|img| {
            let (w, h) = (img.width, img.height);
            self.tm.borrow_mut().texture_from_pixels(&path.to_string_lossy(), w, h, img.data.pixels, 0)
        });
        self.cache.borrow_mut().insert(path, t.clone());
        t
    }

    /// Whether a file can be had without waiting. If not, it is on its way.
    fn is_here(&self, path: &Path) -> bool {
        if self.cache.borrow().contains_key(path) {
            return true;
        }
        let mut coming = self.coming.borrow_mut();
        if coming.is_none() {
            *coming = Pictures::new();
        }
        // Without the threads it is read when it is asked for.
        let Some(c) = coming.as_mut() else { return true };
        if c.asked.contains(path) {
            return false;
        }
        c.asked.insert(path.to_path_buf());
        c.ask.send(path.to_path_buf()).is_err()
    }

    /// Once a frame: those that have been read.
    fn take_in(&self) {
        for _ in 0..Self::EACH_FRAME {
            let read = match self.coming.borrow_mut().as_mut() {
                Some(c) => c.done.try_recv().ok().inspect(|(path, _)| {
                    c.asked.remove(path);
                }),
                None => None,
            };
            let Some((path, read)) = read else { break };
            if !self.cache.borrow().contains_key(&path) {
                self.keep(path, read);
            }
        }
    }
}

impl TextureLoader for Files {
    fn file(&self, path: &Path) -> Option<Texture> {
        if let Some(t) = self.cache.borrow().get(path) {
            return t.clone();
        }
        self.keep(path.to_path_buf(), read_picture(path))
    }
    fn smart(&self, _job: usize) -> Option<Texture> {
        None
    }
}

/// One avatar.
struct Avatar {
    /// What it was built from.
    look: String,
    state: Option<String>,
    animate: bool,
    slot: ModelSlot,
    anim: AvatarAnimation,
    /// Texture jobs still to run (`textureCreator` not rendered).
    jobs: Option<Vec<SmartTextureJob>>,
}

/// The avatar of one element.
#[derive(Default)]
struct Shown {
    /// `model_serial` the look below was taken for.
    serial: Option<u64>,
    /// The one on screen.
    now: Option<Avatar>,
    /// Its replacement, whose textures are still to be made. The one on
    /// screen stays until then: menus change it often, some in every frame.
    next: Option<Avatar>,
}

impl Shown {
    /// The replacement takes over once its textures are made, going on
    /// with the movement of the one before.
    fn take_over(&mut self) {
        if self.next.as_ref().is_none_or(|n| n.jobs.is_some()) {
            return;
        }
        let mut next = self.next.take().expect("checked above");
        if let Some(old) = self.now.take() {
            if (&old.state, old.animate) == (&next.state, next.animate) && old.anim.moves_like(&next.anim) {
                next.anim = old.anim;
            }
        }
        self.now = Some(next);
    }

    /// Whether `look` is already shown or on its way.
    fn has(&self, look: &str) -> bool {
        self.next.as_ref().or(self.now.as_ref()).is_some_and(|a| a.look == look)
    }
}

/// Everything a model is built from: two equal ones need one build.
fn look_of(m: &AnimatedModel) -> Option<String> {
    let v = m.visual.as_ref()?;
    let mut look = format!("{} {:?} {} {:?} {:?}", m.anim_set_name, m.state, m.animate, v.human, v.items);
    look += &format!(" {} {} {}", v.female, v.zombie, v.skeleton);
    for (at, item) in &v.hung {
        look += &format!(" {at:?}={}", item.borrow().id);
    }
    Some(look)
}

fn rig_name(mesh: &str, set: &str) -> PathBuf {
    format!("{}|{}", mesh.to_lowercase(), set.to_lowercase()).into()
}

/// Every clip the animator can start from this set, including blend-field
/// tracks and transition tracks. Abstract nodes can still supply inherited
/// transition clips even though they have no primary animation.
fn animation_clip_names(set: &AnimationSet) -> Vec<&str> {
    let mut names = Vec::new();
    for state in set.states.values() {
        for node in state.nodes.iter().chain(&state.abstract_nodes) {
            names.push(node.anim_name.as_str());
            names.extend(node.alternate_anims.iter().map(String::as_str));
            names.extend(node.blends2d.iter().map(|blend| blend.anim_name.as_str()));
            names.extend(node.transitions.iter().filter_map(|transition| transition.anim_name.as_deref()));
        }
    }
    names.retain(|name| !name.trim().is_empty());
    names.sort_unstable();
    names.dedup();
    names
}

/// Where the movements of an `animationsMesh` come from.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MeshAnims {
    /// Folders of `anims_x`.
    pub(crate) dirs: Vec<String>,
    /// `keepMeshAnimations`: from inside the mesh too.
    pub(crate) own: bool,
}

impl MeshAnims {
    /// The mesh with the bones of the model script `name`, and what moves
    /// them.
    pub(crate) fn of_model(name: &str, sm: &ScriptManager) -> Option<(String, MeshAnims)> {
        let model = sm.get::<ModelScript>(ScriptType::Model, name)?;
        let model = model.borrow();
        let am = sm.get::<AnimationsMesh>(ScriptType::AnimationMesh, model.animations_mesh.as_deref()?)?;
        let am = am.borrow();
        let filled = |s: Option<&str>| s.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        let mesh = filled(am.mesh_file.as_deref()).or_else(|| filled(model.mesh_name.as_deref()))?;
        Some((mesh, MeshAnims { dirs: am.animation_directories.clone(), own: am.keep_mesh_animations }))
    }
}

/// The loaded assets.
pub(crate) struct Assets {
    game_dir: PathBuf,
    media: Rc<MediaIndex>,
    pub(crate) res: AssetResources,
    pub(crate) pop: Population,
    actions: ActionGroups,
    sets: HashMap<String, Rc<AnimationSet>>,
    clips: ClipLibrary,
    /// Body skeleton with the clips, per sex.
    skeletons: HashMap<(bool, String), Rc<SharedRig>>,
    /// Arbitrary skinned mesh skeletons (animals, etc.) with an anim set's clips.
    mesh_skeletons: HashMap<(String, String), Rc<SharedRig>>,
    clothing: FxHashMap<String, Option<Rc<ClothingItem>>>,
}

/// Own the index and file cache together without a self-referential
/// borrow or leaked application resources. A temporary loader performs
/// each first mesh import; this owner retains the imported mesh.
pub(crate) struct AssetResources {
    media: Rc<MediaIndex>,
    files: Files,
    meshes: RefCell<HashMap<(String, bool), Option<LoadedMesh>>>,
    /// The different skeletons the meshes loaded so far are skinned to.
    skeletons: RefCell<Vec<Rc<pz_anim::skeleton::Skeleton>>>,
    /// What each name led to, as it is written: every piece of every
    /// character asks for its mesh and its texture in every frame. (A file
    /// that is not there stays that way: neither the index nor the caches
    /// ever look again.)
    spelled_meshes: RefCell<FxHashMap<String, [Option<Option<LoadedMesh>>; 2]>>,
    spelled_textures: RefCell<FxHashMap<String, Option<Texture>>>,
    /// The meshes on their way, read on a thread of their own.
    coming: RefCell<Option<Coming>>,
    /// Whether what is not here is waited for or left for later; and whether
    /// something was left.
    patient: std::cell::Cell<bool>,
    left: std::cell::Cell<bool>,
}

type MeshKey = (String, bool);

/// The thread that reads meshes: the first of each piece of clothing, hair or
/// thing takes from the disk what a frame does not have.
struct Coming {
    ask: std::sync::mpsc::Sender<(MeshKey, MeshToRead)>,
    done: std::sync::mpsc::Receiver<(MeshKey, Option<MeshRead>)>,
    asked: std::collections::HashSet<MeshKey>,
}

impl Coming {
    fn new() -> Option<Self> {
        let (ask, asked) = std::sync::mpsc::channel::<(MeshKey, MeshToRead)>();
        let (tell, done) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("mallas".into())
            .spawn(move || {
                for (key, file) in asked {
                    let read = std::panic::catch_unwind(|| file.read()).ok().flatten();
                    if tell.send((key, read)).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Coming { ask, done, asked: Default::default() })
    }
}

impl ModelResources for AssetResources {
    fn mesh(&self, name: &str, is_static: bool) -> Option<LoadedMesh> {
        if let Some(m) = self.spelled_meshes.borrow().get(name).and_then(|m| m[usize::from(is_static)].as_ref()) {
            return m.clone();
        }
        if self.is_patient() && !self.is_here(name, is_static) {
            self.left.set(true);
            return None;
        }
        let mesh = self.find_mesh(name, is_static);
        self.spelled_meshes.borrow_mut().entry(name.to_string()).or_default()[usize::from(is_static)] = Some(mesh.clone());
        mesh
    }

    fn look_at_mesh(&self, name: &str, is_static: bool, look: &mut dyn FnMut(&LoadedMesh)) {
        let i = usize::from(is_static);
        if let Some(m) = self.spelled_meshes.borrow().get(name).and_then(|m| m[i].as_ref()) {
            if let Some(m) = m {
                look(m);
            }
            return;
        }
        if let Some(m) = self.mesh(name, is_static) {
            look(&m);
        }
    }

    fn texture(&self, source: &TextureSource) -> Option<Texture> {
        match source {
            TextureSource::File(name) => self.texture_file(name),
            _ => MediaModelResources::new(&self.media, &self.files).texture(source),
        }
    }

    fn texture_file(&self, name: &str) -> Option<Texture> {
        if let Some(t) = self.spelled_textures.borrow().get(name) {
            return t.clone();
        }
        if self.is_patient() && !self.is_texture_here(name) {
            self.left.set(true);
            return None;
        }
        let t = MediaModelResources::new(&self.media, &self.files).texture(&TextureSource::File(name.to_string()));
        self.spelled_textures.borrow_mut().insert(name.to_string(), t.clone());
        t
    }
}

impl AssetResources {
    /// While playing nothing waits for the disk: a hat comes some images
    /// after who wears it.
    fn is_patient(&self) -> bool {
        self.patient.get() || pz_render::is_patient()
    }

    fn find_mesh(&self, name: &str, is_static: bool) -> Option<LoadedMesh> {
        let key = (name.to_lowercase(), is_static);
        if let Some(m) = self.meshes.borrow().get(&key) {
            return m.clone();
        }
        let file = MediaModelResources::new(&self.media, &self.files).mesh_to_read(name, is_static);
        self.keep(key, file.and_then(MeshToRead::read))
    }

    /// Whether a texture file can be had without waiting. If not, it is on
    /// its way.
    fn is_texture_here(&self, name: &str) -> bool {
        self.spelled_textures.borrow().contains_key(name)
            || MediaModelResources::new(&self.media, &self.files).texture_file(name).is_none_or(|path| self.files.is_here(&path))
    }

    /// Whether a piece of a model can be drawn without waiting for the disk.
    /// If not, what it needs is on its way.
    pub(crate) fn is_piece_here(&self, piece: &ModelInstance) -> bool {
        let texture = match &piece.tex {
            TextureSource::File(name) => self.is_texture_here(name),
            _ => true,
        };
        self.is_here(&piece.mesh_name, piece.is_static) && texture
    }

    /// Once a frame: what the threads have read.
    pub(crate) fn take_in(&self) {
        self.files.take_in();
    }

    /// Whether a mesh can be had without waiting. If not, it is on its way.
    pub(crate) fn is_here(&self, name: &str, is_static: bool) -> bool {
        let spelled = |s: &Self| s.spelled_meshes.borrow().get(name).is_some_and(|m| m[usize::from(is_static)].is_some());
        if spelled(self) {
            return true;
        }
        let mut coming = self.coming.borrow_mut();
        if coming.is_none() {
            *coming = Coming::new();
        }
        // Without the thread it is read when it is asked for.
        let Some(c) = coming.as_mut() else { return true };
        while let Ok((key, read)) = c.done.try_recv() {
            c.asked.remove(&key);
            if !self.meshes.borrow().contains_key(&key) {
                self.keep(key, read);
            }
        }
        let key = (name.to_lowercase(), is_static);
        if self.meshes.borrow().contains_key(&key) {
            return true;
        }
        if c.asked.contains(&key) {
            return false;
        }
        let Some(file) = MediaModelResources::new(&self.media, &self.files).mesh_to_read(name, is_static) else { return true };
        c.asked.insert(key.clone());
        c.ask.send((key, file)).is_err()
    }

    /// Runs `look` leaving for later the meshes and textures that are not here: `None`
    /// when there was one.
    pub(crate) fn if_all_here<R>(&self, look: impl FnOnce() -> R) -> Option<R> {
        self.patient.set(true);
        self.left.set(false);
        let result = look();
        self.patient.set(false);
        (!self.left.get()).then_some(result)
    }

    fn keep(&self, key: MeshKey, read: Option<MeshRead>) -> Option<LoadedMesh> {
        let loaded = read.map(|m| {
            // Engine model assets share one GPU cache with each other.
            // Allocate ids across UI/world owners and world reloads.
            static NEXT_MESH: std::sync::atomic::AtomicU64 =
                std::sync::atomic::AtomicU64::new(1 << 60);
            let mut m = m.loaded(NEXT_MESH.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
            // The clothes are skinned to the body's bones: with one skeleton
            // for all, a character's bones go to the GPU once.
            if let Some(s) = &mut m.skeleton {
                let mut known = self.skeletons.borrow_mut();
                match known.iter().find(|k| k.skins_like(s)) {
                    Some(k) => *s = k.clone(),
                    None => known.push(s.clone()),
                }
            }
            m
        });
        self.meshes.borrow_mut().insert(key, loaded.clone());
        loaded
    }
}

/// All `UI3DModel`s' models.
pub struct UiModels {
    game_dir: PathBuf,
    fs: Rc<RefCell<GameFs>>,
    tm: Rc<RefCell<TextureManager>>,
    assets: Option<Assets>,
    avatars: HashMap<u64, Shown>,
    /// `GameTime.getTimeDelta()` for this frame.
    time_delta: f32,
}

impl UiModels {
    pub fn new(game_dir: &Path, fs: Rc<RefCell<GameFs>>, tm: Rc<RefCell<TextureManager>>) -> Self {
        // How far and how much everybody moves and turns with an animation:
        // for the avatars and for the bodies of the world.
        if let Some((motion, rotation)) = pz_anim::animset::load_defaults(&game_dir.join("media/AnimSets/Defaults.xml")) {
            pz_anim::set_scales(motion, rotation);
        }
        read_clothes_ahead(game_dir);
        UiModels {
            game_dir: game_dir.to_path_buf(),
            fs,
            tm,
            assets: None,
            avatars: HashMap::new(),
            time_delta: 1.0 / 60.0,
        }
    }

    fn assets(&mut self) -> Option<&mut Assets> {
        if self.assets.is_none() {
            self.assets = Some(Assets::load(&self.game_dir, &self.fs, &self.tm)?);
        }
        self.assets.as_mut()
    }

    /// The frame's `GameTime.getTimeDelta()` (seconds at the reference
    /// rate: `fpsMultiplier / 60`).
    pub fn set_time_delta(&mut self, dt: f32) {
        self.time_delta = dt;
    }

    /// Runs the texture jobs of rebuilt avatars on the combiner (the GPU).
    pub fn prepare(&mut self, combiner: &mut dyn pz_render::combiner::Combiner) {
        let fs = self.fs.clone();
        let tm = self.tm.clone();
        let model_flags = flags::COMPRESS | flags::LIMIT_TEXTURE_SIZE_1;
        for a in self.avatars.values_mut().filter_map(|s| s.next.as_mut()) {
            let Some(jobs) = a.jobs.take() else { continue };
            let mut tm = tm.borrow_mut();
            let fs = fs.borrow();
            let mut file =
                |tm: &mut TextureManager, p: &str| tm.shared_texture_flags(&fs, p, model_flags);
            let done = run_jobs(&jobs, &mut file, combiner, &mut tm);
            for inst in &mut a.slot.instances {
                if let TextureSource::Smart(j) = inst.tex {
                    inst.tex = match done.get(j).cloned().flatten() {
                        Some(t) => TextureSource::Combined(t),
                        None => TextureSource::None,
                    };
                }
            }
        }
    }
}

fn sets_dir(game_dir: &Path) -> PathBuf {
    game_dir.join("media").join("AnimSets")
}

/// A skeleton with its movements, read before anybody asks: those of an
/// animal took a twentieth of a second when the first one came.
struct RigParts {
    body: SkinningData,
    own: pz_anim::library::OwnClips,
    files: Vec<(PathBuf, pz_model::import::Format)>,
    clips: Vec<(PathBuf, Vec<pz_anim::clip::AnimClip>)>,
}

static RIGS: pz_jobs::ahead::Ahead<Option<RigParts>> = pz_jobs::ahead::Ahead::new();

/// The mesh with the bones, and none of the clips inside it that `anims` does
/// not want.
fn bones_of(media: &MediaIndex, mesh: &str, anims: Option<&MeshAnims>) -> Option<SkinningData> {
    let (path, ty) = resolve_model_file(media, mesh, AssetKind::Mesh)?;
    let scene = load_mesh(&pz_jobs::kept::read(&path).ok()?, ty.import_format()?, &MeshParams::default()).ok()?;
    let mut body = scene.skeleton?;
    if anims.is_some_and(|anims| !anims.own) {
        body.animation_clips.clear();
    }
    Some(body)
}

/// The files with the clips that `set` names, as `find` finds them.
fn files_of(set: &AnimationSet, find: impl Fn(&str) -> Option<(PathBuf, ModelFileType)>) -> Vec<(PathBuf, pz_model::import::Format)> {
    let found = animation_clip_names(set).into_iter().filter_map(find);
    found.filter_map(|(path, ty)| Some((path, ty.import_format()?))).collect()
}

fn clip_files(media: &MediaIndex, anims: Option<&MeshAnims>, set: &AnimationSet) -> Vec<(PathBuf, pz_model::import::Format)> {
    files_of(set, |name| match anims {
        Some(anims) => anims.dirs.iter().find_map(|d| resolve_clip(media, d, name)),
        None => resolve_clip(media, &set.name, name).or_else(|| resolve_model_file(media, name, AssetKind::Animation)),
    })
}

impl Assets {
    /// Other threads begin to read what [`Self::skeleton_for_mesh`] is going
    /// to be asked for.
    pub(crate) fn begin_rigs(&self, wanted: Vec<(String, Option<MeshAnims>, String)>, fs: &Rc<RefCell<GameFs>>) {
        let roots: Vec<_> = std::iter::once(self.game_dir.clone()).chain(fs.borrow_mut().mod_roots()).collect();
        let media = std::sync::Arc::new(std::sync::Mutex::new((*self.media).clone()));
        for (mesh, anims, set) in wanted {
            let dir = sets_dir(&self.game_dir).join(&set);
            if !self.sets.contains_key(&set.to_lowercase()) {
                AnimationSet::begin(&set, &dir, roots.clone());
            }
            let (media, roots) = (media.clone(), roots.clone());
            RIGS.begin(rig_name(&mesh, &set), move || {
                pz_anim::xml::set_roots(roots);
                let set = AnimationSet::read(&set, &dir);
                let index = || media.lock().unwrap_or_else(|e| e.into_inner());
                let mut body = bones_of(&index(), &mesh, anims.as_ref())?;
                let own = pz_anim::library::own_clips(&mut body);
                let files = clip_files(&index(), anims.as_ref(), &set);
                let clips = pz_anim::library::read(&body, &files);
                Some(RigParts { body, own, files, clips })
            });
        }
    }

    pub(crate) fn load(
        game_dir: &Path,
        fs: &Rc<RefCell<GameFs>>,
        tm: &Rc<RefCell<TextureManager>>,
    ) -> Option<Self> {
        let mods = fs.borrow_mut().mod_roots();
        pz_anim::xml::set_roots(std::iter::once(game_dir.to_path_buf()).chain(mods.iter().cloned()).collect());
        MediaIndex::set_mods(mods);
        let media = MediaIndex::shared(game_dir).ok()?;
        let files = Files {
            tm: tm.clone(),
            cache: RefCell::default(),
            coming: RefCell::default(),
        };
        let mut pop = Population::default();
        pop.init(&mut fs.borrow_mut());
        Some(Assets {
            game_dir: game_dir.to_path_buf(),
            media: media.clone(),
            res: AssetResources {
                media,
                files,
                meshes: RefCell::default(),
                skeletons: RefCell::default(),
                spelled_meshes: RefCell::default(),
                spelled_textures: RefCell::default(),
                coming: RefCell::default(),
                patient: Default::default(),
                left: Default::default(),
            },
            pop,
            actions: ActionGroups::from_media(game_dir.join("media")),
            sets: HashMap::new(),
            clips: ClipLibrary::default(),
            skeletons: HashMap::new(),
            mesh_skeletons: HashMap::new(),
            clothing: Default::default(),
        })
    }

    /// Stands `sd` in for both bodies, posed by `set`, without game files.
    #[cfg(test)]
    pub(crate) fn insert_test_body(&mut self, set: AnimationSet, sd: SkinningData, mesh: LoadedMesh) {
        let (rig, name) = (SharedRig::new(Rc::new(sd)), set.name.to_lowercase());
        for (female, body) in [(false, "skinned/malebody"), (true, "skinned/femalebody")] {
            self.skeletons.insert((female, name.clone()), rig.clone());
            self.res.meshes.borrow_mut().insert((body.into(), false), Some(mesh.clone()));
        }
        self.sets.insert(name, Rc::new(set));
    }

    /// An animal's body: its mesh, its bones and its anim set.
    #[cfg(test)]
    pub(crate) fn insert_test_animal(&mut self, name: &str, set: AnimationSet, sd: SkinningData, mesh: LoadedMesh) {
        let set_name = set.name.to_lowercase();
        self.mesh_skeletons.insert((name.to_lowercase(), set_name.clone()), SharedRig::new(Rc::new(sd)));
        self.sets.insert(set_name, Rc::new(set));
        self.insert_test_mesh(name, mesh);
    }

    #[cfg(test)]
    pub(crate) fn insert_test_mesh(&mut self, name: &str, mesh: LoadedMesh) {
        self.res.meshes.borrow_mut().insert((name.into(), false), Some(mesh));
    }

    /// `AnimationSet.GetAnimationSet(name)`: `media/AnimSets/<name>`.
    pub(crate) fn anim_set(&mut self, name: &str) -> Rc<AnimationSet> {
        let dir = sets_dir(&self.game_dir).join(name);
        self.sets
            .entry(name.to_lowercase())
            .or_insert_with(|| Rc::new(AnimationSet::load(name, &dir)))
            .clone()
    }

    /// The body's skeleton (`HumanVisual.getModel()`) with every clip the
    /// anim set's nodes name.
    pub(crate) fn skeleton(
        &mut self,
        female: bool,
        set: &AnimationSet,
    ) -> Option<Rc<SharedRig>> {
        let key = (female, set.name.to_lowercase());
        if let Some(s) = self.skeletons.get(&key) {
            return Some(s.clone());
        }
        let body = if female {
            "Skinned/FemaleBody"
        } else {
            "Skinned/MaleBody"
        };
        let (path, ty) = resolve_model_file(&self.media, body, AssetKind::Mesh)?;
        let scene = load_mesh(
            &pz_jobs::kept::read(&path).ok()?,
            ty.import_format()?,
            &MeshParams::default(),
        )
        .ok()?;
        let folders = if set.name.to_lowercase().starts_with("zombie") {
            &["Zombie", "Bob", "Kate"][..]
        } else {
            // Falling dead is the zombies' animation.
            &["Bob", "Kate", "Zombie"][..]
        };
        let files = files_of(set, |name| folders.iter().find_map(|f| resolve_clip(&self.media, f, name)));
        let rig = self.rig(scene.skeleton?, set, files);
        self.skeletons.insert(key, rig.clone());
        Some(rig)
    }

    /// `body` with the clips `set` names, from the files `find` says.
    fn rig(
        &mut self,
        body: SkinningData,
        set: &AnimationSet,
        files: Vec<(PathBuf, pz_model::import::Format)>,
    ) -> Rc<SharedRig> {
        let since = std::time::Instant::now();
        let before = self.clips.size().0;
        let rig = self.clips.rig(body, &files);
        let (clips, bytes) = self.clips.size();
        if clips > before {
            println!(
                "[animations] {}: {} clips read in {:.2} s; {clips} take {:.0} MB",
                set.name,
                clips - before,
                since.elapsed().as_secs_f32(),
                bytes as f32 / 1048576.0
            );
        }
        rig
    }

    /// Loads the `Skinned/MaleBody` skeleton and `Bob/Bob_TPose` clip used by
    /// `RagdollBuilder::initialize`.
    pub(crate) fn ragdoll_tpose(
        &self,
    ) -> Option<(pz_anim::skeleton::Skeleton, pz_anim::clip::AnimClip)> {
        let (mesh_path, mesh_ty) =
            resolve_model_file(&self.media, "Skinned/MaleBody", AssetKind::Mesh)?;
        let scene = load_mesh(
            &pz_jobs::kept::read(&mesh_path).ok()?,
            mesh_ty.import_format()?,
            &MeshParams::default(),
        )
        .ok()?;
        let sd = scene.skeleton?;
        let (anim_path, anim_ty) =
            resolve_model_file(&self.media, "Bob/Bob_TPose", AssetKind::Animation)?;
        let clips = load_animation(
            &pz_jobs::kept::read(&anim_path).ok()?,
            anim_ty.import_format()?,
            Some(&sd),
        )
        .ok()?;
        let clip = clips
            .values()
            .find(|c| c.name.eq_ignore_ascii_case("Bob_TPose"))
            .or_else(|| clips.values().next())?;
        Some((
            pz_anim::skeleton::Skeleton::from_skinning_data(&sd),
            pz_anim::clip::AnimClip::from_model(clip),
        ))
    }

    /// Skeleton for an arbitrary skinned mesh (e.g. an animal's `ModelScript`
    /// mesh or `AnimationsMesh`), populated with every clip `set` names from
    /// where `anims` says (without it, from the folder named as the set).
    pub(crate) fn skeleton_for_mesh(
        &mut self,
        mesh: &str,
        anims: Option<&MeshAnims>,
        set: &AnimationSet,
    ) -> Option<Rc<SharedRig>> {
        let key = (mesh.to_lowercase(), set.name.to_lowercase());
        if let Some(s) = self.mesh_skeletons.get(&key) {
            return Some(s.clone());
        }
        let rig = match RIGS.take(&rig_name(mesh, &set.name)).flatten() {
            Some(RigParts { body, own, files, clips }) => {
                self.clips.take_in(&body, clips);
                self.clips.rig_with(body, own, &files)
            }
            None => {
                let body = bones_of(&self.media, mesh, anims)?;
                let files = clip_files(&self.media, anims, set);
                self.rig(body, set, files)
            }
        };
        self.mesh_skeletons.insert(key, rig.clone());
        Some(rig)
    }

    /// `AnimationViewerState`'s `getClipNames`: the movements of the bones a
    /// model script goes with.
    fn clip_names(&mut self, model: &str) -> Option<Vec<String>> {
        let sm = pz_lua_api::bind_registry::shared_script_manager();
        let (mesh, anims) = MeshAnims::of_model(model, &sm)?;
        let mut names: Vec<String> = Vec::new();
        if anims.own {
            let (path, ty) = resolve_model_file(&self.media, &mesh, AssetKind::Mesh)?;
            let scene = load_mesh(&pz_jobs::kept::read(&path).ok()?, ty.import_format()?, &MeshParams::default()).ok()?;
            names.extend(scene.skeleton?.animation_clips.into_values().map(|c| c.name));
        }
        for dir in &anims.dirs {
            let files = self.media.list_dir(&format!("media/anims_x/{}", dir.to_lowercase()));
            names.extend(files.into_iter().filter_map(|(_, path)| Some(path.file_stem()?.to_string_lossy().into_owned())));
        }
        names.sort();
        names.dedup();
        Some(names)
    }

    /// `OutfitManager.getClothingItem(name)` from
    /// `media/clothing/clothingItems/<name>.xml`.
    pub(crate) fn clothing_item(&mut self, name: &str) -> Option<Rc<ClothingItem>> {
        if name.trim().is_empty() {
            return None;
        }
        if let Some(known) = self.clothing.get(name) {
            return known.clone();
        }
        let path = self
            .media
            .get(&format!("media/clothing/clothingItems/{name}.xml"))
            .cloned();
        self.clothing
            .entry(name.to_string())
            .or_insert_with(|| {
                let xml = pz_jobs::kept::read_to_string(&path?).ok()?;
                ClothingItem::parse(name, "", xml.trim_start_matches('\u{feff}')).map(Rc::new)
            })
            .clone()
    }
}

/// Each piece of clothing has some small files of its own, read when somebody
/// first wears it: a disk that turns takes a while to find each. Reading them
/// all aside, once, leaves them with the others that are kept together.
fn read_clothes_ahead(game_dir: &Path) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    let media = game_dir.join("media");
    ONCE.call_once(|| {
        let read = move || {
            let mut folders = ["textures/Clothes", "textures/Body", "clothing"].map(|f| media.join(f)).to_vec();
            while let Some(folder) = folders.pop() {
                let Ok(files) = std::fs::read_dir(folder) else { continue };
                for file in files.flatten() {
                    match file.file_type() {
                        Ok(kind) if kind.is_dir() => folders.push(file.path()),
                        Ok(kind) if kind.is_file() && !pz_jobs::kept::has(&file.path()) => drop(pz_jobs::kept::read(&file.path())),
                        _ => (),
                    }
                }
            }
        };
        // Not being able to is only slower.
        let _ = std::thread::Builder::new().name("ropa".into()).spawn(read);
    });
}

/// `setModelData`: the avatar for `m`'s current visual.
fn build(a: &mut Assets, m: &mut AnimatedModel) -> Option<Avatar> {
    let v = m.visual.clone()?;
    let set = a.anim_set(&m.anim_set_name);
    let rig = a.skeleton(v.female, &set)?;
    let mut anim = AvatarAnimation::new(rig, set);
    let visuals: Vec<ResolvedItemVisual> = v
        .items
        .iter()
        .map(|iv| {
            let c = a.clothing_item(&iv.clothing_item_name);
            let mut r = ResolvedItemVisual::new(&iv.full_type, c);
            r.visual = iv.clone();
            r
        })
        .collect();
    let mut hv = v.human.clone();
    let styles = a.pop.styles(&[], 0.0);
    let human = HumanModel::resolve(&mut hv, v.female, v.zombie, v.skeleton, &styles, &[]);
    let chars = pz_lua_api::bind_characters::shared_characters();
    let group = chars.borrow_mut().body_locations.get_group("Human").ok()?;
    let group = group.borrow();
    let scripts = pz_lua_api::bind_registry::shared_script_manager();
    let hung: Vec<_> = v.hung.iter().map(|(at, item)| (at, item.borrow())).collect();
    let equipped = EquippedModels {
        attached: hung
            .iter()
            .map(|(at, item)| AttachedModel { attachment_name: (*at).clone(), item: HeldItem::new(item) })
            .collect(),
        simple_weapon_textures: true,
        ..Default::default()
    };
    let player = &anim.player;
    let bone_index = |n: &str| player.skinning_bone_index(n, -1);
    let mut slot = ModelSlot::build(&CharacterModelInput {
        human: &human,
        item_visuals: &visuals,
        equipped: &equipped,
        body_locations: &group,
        hair_styles: a.pop.hair_styles.as_ref(),
        beard_styles: a.pop.beard_styles.as_ref(),
        scripts: &*scripts,
        body_model_script: human_body_script(&*scripts, v.female),
        bone_index: &bone_index,
    });
    let jobs = create_textures(
        &mut slot,
        &TextureCreatorInput {
            human: &human,
            item_visuals: &visuals,
            body_locations: &group,
            decals: &|_| None,
            simple_clothing_textures: false,
        },
    );
    let ag = a.actions.get(&m.anim_set_name);
    anim.reset(&ag, m.state.as_deref(), m.animate, &mut m.vars, DT100);
    Some(Avatar {
        look: look_of(m)?,
        state: m.state.clone(),
        animate: m.animate,
        slot,
        anim,
        jobs: Some(jobs.jobs),
    })
}

impl UIModelRenderer for UiModels {
    fn render(&mut self, key: u64, m: &mut AnimatedModel, view: &UIModelView) -> Vec<DrawCmd> {
        let mut shown = self.avatars.remove(&key).unwrap_or_default();
        if shown.serial != Some(m.model_serial) {
            match look_of(m) {
                Some(look) if shown.has(&look) => shown.serial = Some(m.model_serial),
                Some(_) => {
                    let Some(a) = self.assets() else {
                        self.avatars.insert(key, shown);
                        return Vec::new();
                    };
                    shown.next = build(a, m);
                    shown.serial = Some(m.model_serial);
                    if shown.next.is_none() {
                        shown.now = None;
                    }
                }
                None => shown = Shown { serial: Some(m.model_serial), ..Default::default() },
            }
        }
        shown.take_over();
        let dt = self.time_delta;
        let shown = self.avatars.entry(key).insert_entry(shown).into_mut();
        let Some(av) = shown.now.as_mut() else {
            m.events.clear();
            return Vec::new();
        };
        // updateInternal.
        for e in std::mem::take(&mut m.events) {
            av.anim.report_event(&e);
        }
        if m.animate {
            av.anim.update(m.angle, &mut m.vars, dt);
        } else {
            av.anim.update_still(m.angle, &mut m.vars, DT100, 0.0);
        }
        let cam = UiModelCamera {
            viewport: view.viewport,
            size_v: view.size_v,
            anim_player_angle: av.anim.player.rendered_angle(),
            isometric: m.isometric,
            flip_y: false,
            offset: m.offset,
        };
        let Some(a) = self.assets.as_ref() else {
            return Vec::new();
        };
        ui_model_draws(&av.slot, &av.anim.player, &cam, view.screen, &a.res)
    }

    fn release(&mut self, key: u64) {
        self.avatars.remove(&key);
    }
}

/// [`UiModels`] shared between the Lua thread's renderer slot and the frame.
pub struct SharedUiModels(pub Rc<RefCell<UiModels>>);

impl UIModelRenderer for SharedUiModels {
    fn render(&mut self, key: u64, m: &mut AnimatedModel, view: &UIModelView) -> Vec<DrawCmd> {
        self.0.borrow_mut().render(key, m, view)
    }
    fn release(&mut self, key: u64) {
        if let Ok(mut u) = self.0.try_borrow_mut() {
            u.release(key);
        }
    }
}

/// Install the UI model renderer; the frame calls `prepare` on the result.
pub fn install(game_dir: &Path, fs: Rc<RefCell<GameFs>>) -> Rc<RefCell<UiModels>> {
    let roots: Vec<_> = std::iter::once(game_dir.to_path_buf()).chain(fs.borrow_mut().mod_roots()).collect();
    for set in ["player", "zombie", "player-vehicle"] {
        AnimationSet::begin(set, &sets_dir(game_dir).join(set), roots.clone());
    }
    let tm = pz_lua_api::bind_render::textures();
    let u = Rc::new(RefCell::new(UiModels::new(game_dir, fs, tm)));
    pz_lua_api::bind_ui3d::install_renderer(Some(Box::new(SharedUiModels(u.clone()))));
    let models = Rc::downgrade(&u);
    pz_lua_api::bind_editor_states::install_clip_names(move |model| {
        let models = models.upgrade()?;
        let mut models = models.try_borrow_mut().ok()?;
        models.assets()?.clip_names(model)
    });
    u
}

#[cfg(test)]
mod clip_reference_tests {
    use super::*;

    #[test]
    fn collects_primary_alternate_blend_and_abstract_transition_clips() {
        let mut state = pz_anim::AnimState::new("synthetic");
        for xml in [
            "<animNode><m_Name>Live</m_Name><m_AnimName>Primary</m_AnimName>\
             <m_AlternateAnims>Alternate</m_AlternateAnims><m_AlternateAnims>Primary</m_AlternateAnims>\
             <m_2DBlends><m_AnimName>BlendOnly</m_AnimName></m_2DBlends>\
             <m_2DBlends><m_AnimName>Primary</m_AnimName></m_2DBlends>\
             <m_Transitions><m_AnimName>TransitionOnly</m_AnimName></m_Transitions>\
             <m_Transitions><m_Target>NoClip</m_Target></m_Transitions></animNode>",
            "<animNode><m_Name>Abstract</m_Name><m_AnimName> </m_AnimName>\
             <m_Transitions><m_AnimName>AbstractTransition</m_AnimName></m_Transitions>\
             <m_Transitions><m_AnimName>TransitionOnly</m_AnimName></m_Transitions></animNode>",
        ] {
            state.add_node(pz_anim::AnimNode::from_element(&pz_anim::xml::parse(xml).unwrap()));
        }
        assert_eq!(state.nodes.len(), 1);
        assert_eq!(state.abstract_nodes.len(), 1);
        let mut set = AnimationSet::default();
        set.add_state(state);
        assert_eq!(animation_clip_names(&set), ["AbstractTransition", "Alternate", "BlendOnly", "Primary", "TransitionOnly"]);
    }
}

#[cfg(test)]
mod shown_tests {
    use super::*;

    fn avatar(look: &str, rig: &Rc<SharedRig>, set: &Rc<AnimationSet>, ready: bool) -> Avatar {
        Avatar {
            look: look.into(),
            state: None,
            animate: true,
            slot: ModelSlot {
                instances: Vec::new(),
                model: 0,
                sub: Vec::new(),
                attached_models: Vec::new(),
                primary_hand: None,
                secondary_hand: None,
                mask_variables: Vec::new(),
            },
            anim: AvatarAnimation::new(rig.clone(), set.clone()),
            jobs: (!ready).then(Vec::new),
        }
    }

    #[test]
    fn the_old_avatar_stays_until_the_new_one_is_ready() {
        let rig = SharedRig::new(Rc::new(SkinningData::default()));
        let set = Rc::new(AnimationSet::load("synthetic", Path::new("/nowhere")));
        let mut shown = Shown { next: Some(avatar("a", &rig, &set, true)), ..Default::default() };
        shown.take_over();
        assert!(shown.has("a") && shown.next.is_none());
        shown.now.as_mut().unwrap().anim.actions.report_event(None, "moved");

        // Changed in every frame: there is always one to draw.
        for look in ["b", "c", "d"] {
            shown.next = Some(avatar(look, &rig, &set, false));
            shown.take_over();
            assert!(shown.now.as_ref().is_some_and(|a| a.look != look && a.jobs.is_none()));
            assert!(shown.has(look));
            // `prepare` makes its textures.
            shown.next.as_mut().unwrap().jobs = None;
            shown.take_over();
            assert_eq!(shown.now.as_ref().unwrap().look, look);
        }
    }

    /// A mesh nobody has read comes on its own thread; whoever cannot wait
    /// reads it there and then; one that is no model is not asked for again.
    #[test]
    fn a_mesh_is_read_aside_and_only_once() {
        let game = std::env::temp_dir().join(format!("pz-mallas-{}", std::process::id()));
        std::fs::create_dir_all(game.join("media/models_X/Skinned")).unwrap();
        for name in ["Hat", "Coat"] {
            std::fs::write(game.join(format!("media/models_X/Skinned/{name}.X")), "this is no model").unwrap();
        }
        let media = Rc::new(MediaIndex::scan(&game).unwrap());
        let files = Files { tm: Rc::new(RefCell::new(TextureManager::new())), cache: RefCell::default(), coming: RefCell::default() };
        let res = AssetResources {
            media,
            files,
            meshes: RefCell::default(),
            skeletons: RefCell::default(),
            spelled_meshes: RefCell::default(),
            spelled_textures: RefCell::default(),
            coming: RefCell::default(),
            patient: Default::default(),
            left: Default::default(),
        };
        assert!(res.is_here("Skinned/NoSuchThing", false));
        assert!(!res.is_here("Skinned/Hat", false));
        assert!(res.if_all_here(|| res.mesh("skinned/hat", false).is_none()).is_none_or(|none| none));
        let start = std::time::Instant::now();
        while !res.is_here("Skinned/Hat", false) {
            assert!(start.elapsed().as_secs() < 20, "it never came");
            std::thread::yield_now();
        }
        assert_eq!(res.if_all_here(|| res.mesh("Skinned/Hat", false).is_none()), Some(true));
        assert!(res.mesh("Skinned/Coat", false).is_none());
        assert!(res.is_here("Skinned/Coat", false));
        let _ = std::fs::remove_dir_all(game);
    }
}

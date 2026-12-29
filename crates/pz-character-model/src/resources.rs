//! [`ModelResources`] over the game's media files through pz-model's
//! loaders: `ModelManager`'s mesh assets (`FileTask_AbstractLoadModel`
//! extension probing, then `FileTask_LoadMesh`) and `Model`'s texture
//! paths. Textures themselves come from the caller (they need the
//! renderer's texture manager).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use pz_anim::skeleton::Skeleton;
use pz_model::assets::{
    resolve_model_file, split_mesh_path, texture_path, AssetKind, MediaIndex, ModelFileType,
};
use pz_model::loader::{load_mesh, MeshParams};
use pz_model::Mat4;
use pz_render::Texture;

use crate::model_tree::TextureSource;
use crate::render::{LoadedMesh, ModelResources};

/// Loads the textures an instance shows: a media file, or a smart
/// texture job's result.
pub trait TextureLoader {
    fn file(&self, path: &Path) -> Option<Texture>;
    fn smart(&self, job: usize) -> Option<Texture>;
}

/// Meshes from a [`MediaIndex`], loaded once per (name, static) and cached
/// (a failed load stays `None`, like an asset that failed).
pub struct MediaModelResources<'a> {
    pub media: &'a MediaIndex,
    pub textures: &'a dyn TextureLoader,
    meshes: RefCell<HashMap<(String, bool), Option<LoadedMesh>>>,
    next_id: Cell<u64>,
}

impl<'a> MediaModelResources<'a> {
    pub fn new(media: &'a MediaIndex, textures: &'a dyn TextureLoader) -> Self {
        MediaModelResources {
            media,
            textures,
            meshes: RefCell::new(HashMap::new()),
            next_id: Cell::new(1),
        }
    }

    /// `Model`'s texture file for a texture name, if the game has it.
    pub fn texture_file(&self, name: &str) -> Option<PathBuf> {
        self.media.get(&texture_path(name)).cloned()
    }

    /// The file a mesh name loads from and how it is read.
    pub fn mesh_file(&self, mesh_name: &str) -> Option<(PathBuf, ModelFileType)> {
        let (raw, _) = split_mesh_path(mesh_name);
        resolve_model_file(self.media, raw, AssetKind::Mesh)
    }

    /// What it takes to read a mesh, here or on another thread.
    pub fn mesh_to_read(&self, mesh_name: &str, is_static: bool) -> Option<MeshToRead> {
        let (raw, sub) = split_mesh_path(mesh_name);
        let (path, ty) = resolve_model_file(self.media, raw, AssetKind::Mesh)?;
        // TODO(model-load): legacy `.txt` meshes (pz_model::txt) are not
        // turned into render meshes yet.
        let format = ty.import_format()?;
        Some(MeshToRead { path, format, is_static, sub: sub.map(str::to_string) })
    }

    fn load(&self, mesh_name: &str, is_static: bool) -> Option<LoadedMesh> {
        let read = self.mesh_to_read(mesh_name, is_static)?.read()?;
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        Some(read.loaded(id))
    }
}

/// A mesh still in its file.
pub struct MeshToRead {
    path: PathBuf,
    format: pz_model::import::Format,
    is_static: bool,
    sub: Option<String>,
}

/// A mesh just read, which can still go from one thread to another.
pub struct MeshRead {
    mesh: pz_render::model::MeshData,
    transform: Option<Mat4>,
    skeleton: Option<Skeleton>,
    min_xyz: [f32; 3],
    max_xyz: [f32; 3],
}

impl MeshToRead {
    /// `None` for a file that is not there or is no model.
    pub fn read(self) -> Option<MeshRead> {
        let data = std::fs::read(self.path).ok()?;
        let params = MeshParams { is_static: self.is_static, mesh_name: self.sub, ..Default::default() };
        let read = load_mesh(&data, self.format, &params).ok()?.into_model_mesh(0)?;
        Some(MeshRead {
            mesh: Rc::try_unwrap(read.mesh).ok()?,
            transform: read.transform,
            skeleton: read.skinning.as_ref().map(Skeleton::from_skinning_data),
            min_xyz: read.min_xyz,
            max_xyz: read.max_xyz,
        })
    }
}

impl MeshRead {
    /// `id`: the mesh's own among those that share a GPU.
    pub fn loaded(mut self, id: u64) -> LoadedMesh {
        self.mesh.id = id;
        LoadedMesh {
            mesh: Rc::new(self.mesh),
            transform: self.transform,
            skeleton: self.skeleton.map(Rc::new),
            min_xyz: self.min_xyz,
            max_xyz: self.max_xyz,
        }
    }
}

impl ModelResources for MediaModelResources<'_> {
    fn mesh(&self, mesh_name: &str, is_static: bool) -> Option<LoadedMesh> {
        let key = (mesh_name.to_lowercase(), is_static);
        if let Some(m) = self.meshes.borrow().get(&key) {
            return m.clone();
        }
        let m = self.load(mesh_name, is_static);
        self.meshes.borrow_mut().insert(key, m.clone());
        m
    }

    fn texture(&self, source: &TextureSource) -> Option<Texture> {
        match source {
            TextureSource::None => None,
            TextureSource::File(name) => self.textures.file(&self.texture_file(name)?),
            TextureSource::Smart(job) => self.textures.smart(*job),
            TextureSource::Combined(t) => Some(t.clone()),
        }
    }
}

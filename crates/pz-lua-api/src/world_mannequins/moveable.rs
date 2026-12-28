//! ItemCodeOnCreate's detached mannequins and IsoMannequin.setCustomSettingsToItem.
use super::*;
use pz_inventory::io::{self, NativeWriterFault, SaveResult, Writer};
use pz_kahlua::{LuaError, LuaResult};
use pz_world::save::{SaveCtx, SaveHooks, SaveSettings, SaveTables, WORLD_VERSION};
use std::path::PathBuf;

struct ItemSource {
    game_dir: PathBuf,
    tables: SaveTables,
}

thread_local! {
    static SOURCE: RefCell<Option<Rc<ItemSource>>> = const { RefCell::new(None) };
    // SliceY.SliceBuffer is reused on the serial game thread.
    static SLICE: io::NativeSaveBufferRef = io::native_save_buffer_with_capacity(0xA00000);
}

pub(crate) fn install_item_source(game_dir: PathBuf, jar: Option<&pz_classfile::Jar>) {
    let source = jar
        .and_then(|jar| SaveTables::from_jar(jar).ok())
        .map(|tables| Rc::new(ItemSource { game_dir, tables }));
    SOURCE.with(|slot| *slot.borrow_mut() = source);
}

/// The tables things are saved with, inside an item too.
pub(crate) fn with_save_tables<R>(f: impl FnOnce(&SaveTables) -> R) -> Option<R> {
    let source = SOURCE.with(|slot| slot.borrow().clone())?;
    Some(f(&source.tables))
}

struct DetachedSave;
impl SaveHooks for DetachedSave {
    fn mannequin_wear_item(&self, object: &IsoObjectRef, item: &ItemRef) -> SaveResult<()> {
        wear_item_for_save(object, item).map(|_| ())
    }
}

/// `new IsoMannequin(cell)` with a picture, that is nowhere yet.
pub(super) fn bare(name: &str) -> LuaResult<Option<IsoObjectRef>> {
    let Some(source) = SOURCE.with(|slot| slot.borrow().clone()) else { return Ok(None) };
    let sprites = crate::bind_sprites::manager()?;
    let sprite = {
        let mut sprites = sprites
            .try_borrow_mut()
            .map_err(|_| LuaError::runtime("mannequin sprite manager is borrowed"))?;
        sprites
            .named_map
            .get(name)
            .copied()
            .unwrap_or_else(|| sprites.add_sprite_named(name))
    };
    let body = IsoMannequin::new(source.tables.blood_body_parts);
    let object = pz_world::ObjectSlot::new(pz_world::IsoObject::new(
        0,
        ObjectKind::Mannequin(Box::new(body)),
        Some(sprite),
    ))
    .ref_handle();
    Ok(Some(object))
}

pub(crate) fn create_moveable(
    thread: &mut Thread,
    target: Option<&ItemRef>,
    name: &str,
) -> LuaResult<()> {
    let Some(object) = bare("location_shop_mall_01_68")? else { return Ok(()) };
    if crate::bind_registry::shared_script_manager()
        .get::<MannequinScript>(ScriptType::Mannequin, name)
        .is_some()
    {
        start(thread, &object, InitialSettings::Script(name))?;
    }
    match target {
        Some(item) => write_settings(&object, item),
        None => Ok(()),
    }
}

/// `initOutfit()` and what follows it, of a mannequin of the live game.
pub(super) fn start(thread: &mut Thread, object: &IsoObjectRef, settings: InitialSettings<'_>) -> LuaResult<()> {
    let source = SOURCE
        .with(|slot| slot.borrow().clone())
        .ok_or_else(|| LuaError::runtime("missing mannequin save tables"))?;
    let no_black = crate::bind_sandbox::current_bool("NoBlackClothes").unwrap_or(false);
    crate::bind_items::with_factory_env(|env, _| {
        initialize(thread, object, settings, &source.game_dir, no_black, Some(env))
    })
    .map_err(|e| LuaError::runtime(format!("mannequin initialization: {e}")))
}

/// `setCustomSettingsToItem(item)`: the mannequin goes inside the item, with
/// all it wears, and the item weighs as much.
pub(super) fn write_settings(object: &IsoObjectRef, item: &ItemRef) -> LuaResult<()> {
    let source = SOURCE
        .with(|slot| slot.borrow().clone())
        .ok_or_else(|| LuaError::runtime("missing mannequin save tables"))?;
    let sprites = crate::bind_sprites::manager()?;
    if !matches!(
        item.try_borrow()
            .map_err(|_| LuaError::runtime("moveable item is borrowed"))?
            .kind,
        pz_inventory::ItemKind::Moveable(_) | pz_inventory::ItemKind::Radio(_, _)
    ) {
        return Ok(());
    }
    let sprites = sprites
        .try_borrow()
        .map_err(|_| LuaError::runtime("mannequin sprite manager is borrowed"))?;
    let buffer = SLICE.with(Rc::clone);
    io::native_buffer_clear(&buffer).map_err(|e| LuaError::runtime(format!("{e:?}")))?;
    let _deferral = pz_kahlua::gc::defer_collection();
    let result = Writer::write_native(&buffer, |writer| {
        writer.i32(WORLD_VERSION);
        crate::bind_items::with_factory_env(|items, _| {
            let ctx = SaveCtx {
                sprites: &sprites,
                tables: &source.tables,
                settings: &SaveSettings::default(),
                items,
                hooks: &DetachedSave,
                meta: None,
            };
            pz_world::save::object_io::save_object_ref(writer, &ctx, &object)
        })
    });
    drop(sprites);
    match result {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            eprintln!("Couldn't set the custom settings of a mannequin: {error}");
            return Ok(());
        }
        Err(NativeWriterFault::Overflow) => {
            return Err(LuaError::runtime("java.nio.BufferOverflowException"))
        }
        Err(NativeWriterFault::Host(error)) => return Err(LuaError::runtime(format!("{error:?}"))),
    }
    let end =
        io::native_buffer_position(&buffer).map_err(|e| LuaError::runtime(format!("{e:?}")))?;
    let bytes = io::native_buffer_bytes(&buffer, 0, end)
        .map_err(|e| LuaError::runtime(format!("{e:?}")))?;
    item.try_borrow_mut()
        .map_err(|_| LuaError::runtime("moveable item is borrowed"))?
        .byte_data = Some(bytes);
    let container = match &object.borrow().kind {
        ObjectKind::Mannequin(m) => m.runtime_container.clone(),
        _ => None,
    };
    if let Some(container) = container {
        let weight = crate::bind_item_container::contents_weight(&container);
        let mut item = item
            .try_borrow_mut()
            .map_err(|_| LuaError::runtime("moveable item is borrowed"))?;
        item.actual_weight = (item.get_actual_weight() + weight).max(0.0);
    }
    Ok(())
}

/// `getCustomSettingsFromItem(item)`: the mannequin that is inside the item.
/// `false`, and as it was, when there is none.
pub(super) fn read_settings(object: &IsoObjectRef, item: &ItemRef) -> LuaResult<bool> {
    let bytes = match item.try_borrow() {
        Ok(i) => i.byte_data.clone(),
        Err(_) => return Err(LuaError::runtime("moveable item is borrowed")),
    };
    let Some(bytes) = bytes else { return Ok(false) };
    let source = SOURCE
        .with(|slot| slot.borrow().clone())
        .ok_or_else(|| LuaError::runtime("missing mannequin save tables"))?;
    let sprites = crate::bind_sprites::manager()?;
    let sprites = sprites
        .try_borrow()
        .map_err(|_| LuaError::runtime("mannequin sprite manager is borrowed"))?;
    let read = crate::bind_items::with_factory_env(|items, _| {
        let ctx = SaveCtx {
            sprites: &sprites,
            tables: &source.tables,
            settings: &SaveSettings::default(),
            items,
            hooks: &DetachedSave,
            meta: None,
        };
        let mut r = io::Reader::new(&bytes);
        let version = r.i32()?;
        pz_world::save::object_io::load_object(&mut r, &ctx, version, 0)
    });
    drop(sprites);
    let read = read.map_err(|e| LuaError::runtime(format!("the mannequin of an item: {e}")))?;
    let Some(read) = read else { return Ok(false) };
    if !matches!(read.kind, ObjectKind::Mannequin(_)) {
        return Ok(false);
    }
    let old = {
        let mut object = object.try_borrow_mut().map_err(|_| LuaError::runtime("IsoMannequin is borrowed"))?;
        std::mem::replace(&mut object.kind, read.kind)
    };
    drop(old);
    // What it holds and wears, at once.
    let scripts = crate::bind_registry::shared_script_manager();
    crate::bind_items::with_factory_env(|env, _| promote_loaded_inventory(object, &scripts, Some(env)))
        .map_err(|e| LuaError::runtime(format!("the clothes of a mannequin: {e}")))?;
    // Only what is its own goes with it; the rest is its script's.
    let mut object = object.try_borrow_mut().map_err(|_| LuaError::runtime("IsoMannequin is borrowed"))?;
    if let ObjectKind::Mannequin(m) = &mut object.kind {
        if m.texture_name.is_none() {
            m.texture_name = m.human_visual.skin_texture_name.clone();
        }
        init_script(m, &scripts);
    }
    Ok(true)
}

use super::*;
use crate::template::ScriptItemRef;
use crate::{InventoryItem, ItemClass, ItemEnv, ItemTemplate};
use pz_scripts::{ScriptLoadMode, ScriptManager, ScriptObject};
use std::cell::RefCell;
use std::rc::Rc;
struct Boundary;
impl Drop for Boundary {
    fn drop(&mut self) {
        crate::component_host::drain_retired_components();
    }
}
struct Env;
impl ItemEnv for Env {}
fn actual() -> (ItemRef, ScriptItemRef, Rc<ScriptManager>) {
    let manager = Rc::new(ScriptManager::new());
    manager.enable_texture_capture();
    manager
        .parse_script(ScriptLoadMode::Init, "module Base {}")
        .unwrap();
    let mut script = pz_scripts::objects::items::Item::new();
    script.set_module(&manager.get_module("Base").unwrap());
    script.init_load_pp(&manager, "ReadFlag");
    script
        .load(&manager, "ReadFlag", "item ReadFlag {}")
        .unwrap();
    assert!(script.texture_capture_complete());
    let script = ScriptItemRef(Rc::new(RefCell::new(script)));
    let mut template = ItemTemplate::new(ItemClass::Normal, "Base", "ReadFlag");
    template.script = Some(script.clone());
    let item = crate::env::create_from_template_ref(&Env, Rc::new(template), 1).unwrap();
    (item, script, manager)
}
#[test]
fn a_recording_is_watched_or_listened_to_by_its_category() {
    let _boundary = Boundary;
    let (item, script, _manager) = actual();
    let both = || (recording_ref(&item, true), recording_ref(&item, false));
    let held = script.0.borrow_mut();
    for index in [-1, i16::MIN] {
        item.borrow_mut().recorded_media_index = index;
        assert!(matches!(both(), (Ok(None), Ok(None))));
    }
    item.borrow_mut().recorded_media_index = 3;
    assert!(matches!(
        recording_ref(&item, true),
        Err(RuntimeHostError::Borrowed(
            "InventoryItem media read script category"
        ))
    ));
    drop(held);
    assert!(matches!(both(), (Ok(None), Ok(None))));
    for category in ["Retail-VHS", "Home-VHS"] {
        script.0.borrow_mut().recorded_media_cat = Some(category.into());
        assert!(matches!(both(), (Ok(Some(3)), Ok(None))));
    }
    for category in ["retail-vhs", "CDs"] {
        script.0.borrow_mut().recorded_media_cat = Some(category.into());
        assert!(matches!(both(), (Ok(None), Ok(Some(3)))));
    }
}
#[test]
fn needed_item_body_and_null_actual_script_remain_faults_not_false() {
    let _boundary = Boundary;
    let (item, _script, _manager) = actual();
    let held = item.borrow_mut();
    assert!(matches!(
        recording_ref(&item, true),
        Err(RuntimeHostError::Borrowed(
            "InventoryItem media read recordedMediaIndex"
        ))
    ));
    drop(held);
    {
        let mut b = item.borrow_mut();
        b.recorded_media_index = 1;
        let crate::item_texture::ItemTextures::Live(live) = &mut b.textures else {
            panic!("actual");
        };
        live.script_item = None;
    }
    assert!(matches!(
        recording_ref(&item, false),
        Err(RuntimeHostError::Unsupported {
            operation: "InventoryItem media read null scriptItem receiver",
            ..
        })
    ));
}
#[test]
fn a_map_is_the_stash_it_leads_to_or_else_the_map_it_is() {
    let _boundary = Boundary;
    // Explicit owned-map fixture tests only shared physical stash fields and
    // the selected nullable native MapID boundary, not full Map construction.
    let item = crate::shared::try_new_item(InventoryItem::create(
        Rc::new(ItemTemplate::new(ItemClass::Map, "Base", "Map")),
        1,
    ))
    .unwrap();
    {
        let mut body = item.borrow_mut();
        let ItemKind::Map { map_id, .. } = &mut body.kind else {
            unreachable!()
        };
        *map_id = "ArchiveShadow".into();
    }
    assert_eq!(map_media_id_ref(&item).unwrap().as_deref(), Some("ArchiveShadow"));
    for stash in ["", "RealCase"] {
        item.borrow_mut().stash_map = Some(stash.into());
        assert_eq!(map_media_id_ref(&item).unwrap().as_deref(), Some(stash));
    }
    let held = item.borrow_mut();
    assert!(matches!(
        map_media_id_ref(&item),
        Err(RuntimeHostError::Borrowed("MapItem media-id stash field"))
    ));
    drop(held);
}

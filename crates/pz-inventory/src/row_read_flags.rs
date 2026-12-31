//! Native row read-state prefixes over actual item fields. What the recording
//! has and who knows it is for the caller, who has the radio and the players.
use crate::shared::ItemRef;
use crate::ItemKind;
use pz_entity::runtime_load::{HostResult, RuntimeHostError};
use pz_entity::{EntityOwner, RetiredComponents};

struct Pins(RetiredComponents);
impl Pins {
    fn new(item: &ItemRef) -> Self {
        let mut pins = RetiredComponents::new();
        pins.push_owner(EntityOwner::from_ref(item));
        Self(pins)
    }
}
impl Drop for Pins {
    fn drop(&mut self) {
        crate::component_host::retire_components(std::mem::take(&mut self.0));
    }
}
fn unsupported(operation: &'static str) -> RuntimeHostError {
    RuntimeHostError::Unsupported {
        operation,
        kind: None,
    }
}
fn category(item: &ItemRef, pins: &mut Pins) -> HostResult<Option<String>> {
    let script = crate::item_texture::get_script_item_ref(item)?
        .ok_or_else(|| unsupported("InventoryItem media read null scriptItem receiver"))?;
    pins.0.push_payload(Box::new(script.clone()));
    let value = script
        .0
        .try_borrow()
        .map_err(|_| RuntimeHostError::Borrowed("InventoryItem media read script category"))?
        .recorded_media_cat
        .clone();
    Ok(value)
}
/// Whether `item` is a recording that is watched (`seen`) or listened to, and
/// then which: who knows all of its lines has seen or heard it.
pub fn recording_ref(item: &ItemRef, seen: bool) -> HostResult<Option<i16>> {
    let mut pins = Pins::new(item);
    let index = item
        .try_borrow()
        .map_err(|_| RuntimeHostError::Borrowed("InventoryItem media read recordedMediaIndex"))?
        .recorded_media_index;
    if index < 0 {
        return Ok(None);
    }
    if category(item, &mut pins)?.is_none() {
        return Ok(None);
    }
    // Native re-reads the current field for each Objects.equals argument. No
    // script/template/category cache may replace these separate field phases.
    let retail = category(item, &mut pins)?.as_deref() == Some("Retail-VHS");
    let video = retail || category(item, &mut pins)?.as_deref() == Some("Home-VHS");
    Ok((video == seen).then_some(index))
}

/// `MapItem.getMediaId`: the stash it leads to, or else the map it is. The
/// caller must first select the actual Map class.
pub fn map_media_id_ref(item: &ItemRef) -> HostResult<Option<String>> {
    let _pins = Pins::new(item);
    let body = item
        .try_borrow()
        .map_err(|_| RuntimeHostError::Borrowed("MapItem media-id stash field"))?;
    let ItemKind::Map { map_id, .. } = &body.kind else {
        return Err(RuntimeHostError::InvalidHostState(
            "MapItem media-id receiver kind",
        ));
    };
    if body.stash_map.is_some() {
        return Ok(body.stash_map.clone());
    }
    Ok((!map_id.is_empty()).then(|| map_id.clone()))
}
#[cfg(test)]
mod tests;

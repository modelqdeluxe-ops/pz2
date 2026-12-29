//! The zones of a world that is shared: what the copies tell each other.

use super::*;

/// A zone as it travels.
#[derive(Clone, Debug, PartialEq)]
pub struct ZoneNow {
    pub id: f64,
    pub kind: String,
    pub name: String,
    /// `x, y, z, w, h`.
    pub place: [i32; 5],
}

fn all() -> LuaResult<Vec<DesignationZoneRef>> {
    let registry = registry(&capture_context()?)?;
    let list = registry.try_borrow().map_err(|_| borrowed("Designation registry"))?.all_zones_slot().cloned();
    let Some(list) = list else { return Ok(Vec::new()) };
    let list = list.try_borrow().map_err(|_| borrowed("Designation zone list"))?;
    Ok(match &*list {
        designation::DesignationList::Zones(zones) => zones.clone(),
        _ => Vec::new(),
    })
}

/// Every zone there is; nothing without a world.
pub fn zones_now() -> Vec<ZoneNow> {
    let one = |z: &DesignationZoneRef| {
        let z = z.try_borrow().ok()?;
        Some(ZoneNow {
            id: z.id,
            kind: z.zone_type.clone().unwrap_or_default(),
            name: z.name.clone().unwrap_or_default(),
            place: [z.x, z.y, z.z, z.w, z.h],
        })
    };
    all().unwrap_or_default().iter().filter_map(one).collect()
}

/// A zone somebody else has made or changed.
pub fn zone_is(now: &ZoneNow) -> LuaResult<()> {
    let known = all()?.into_iter().find(|z| z.try_borrow().is_ok_and(|z| z.id == now.id));
    let [x, y, z, w, h] = now.place;
    let zone = match known {
        Some(zone) => zone,
        None => {
            let kind = if now.kind == "AnimalZone" { DesignationZoneKind::Animal } else { DesignationZoneKind::Base };
            let context = capture_context()?;
            let registry = registry(&context)?;
            let mut retired = RetiredComponents::new();
            let (x2, y2) = (x.saturating_add(w.max(0)), y.saturating_add(h.max(0)));
            let made = designation::try_new_zone(
                &registry, kind, Some(&now.kind), Some(&now.name), x, y, z, x2, y2, false, &mut LazyHost(context), &mut retired,
            );
            farm::look_again();
            finish(retired, made)?
        }
    };
    let mut zone = zone.try_borrow_mut().map_err(|_| borrowed("Designation zone"))?;
    zone.id = now.id;
    zone.name = Some(now.name.clone());
    (zone.x, zone.y, zone.z, zone.w, zone.h) = (x, y, z, w, h);
    Ok(())
}

/// One that somebody else has taken away.
pub fn zone_gone(id: f64) -> LuaResult<()> {
    match all()?.into_iter().find(|z| z.try_borrow().is_ok_and(|z| z.id == id)) {
        Some(zone) => farm::remove(&zone, false),
        None => Ok(()),
    }
}

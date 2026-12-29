//! What a square is to the path finder besides its tiles: barricades, lit
//! campfires, crops, fences that bend, safehouses. Whoever tells the path
//! finder that a square changed describes it with [`PathSquares`].

use std::rc::Rc;

use pz_world::{IsoCell, IsoSpriteManager};

use crate::global_objects::{none_near, system_by_name, GlobalObject, Side};

/// The [`pz_pathfind::square_bits::SquareBitsHooks`] of the game: loaded
/// barricades (`pz_world::ObjectHooks`), campfire/farming global objects,
/// `BentFences`, and `SafeHouse` rectangles.
pub struct PathSquares<'a> {
    objects: pz_world::ObjectHooks<'a>,
    sprites: &'a IsoSpriteManager,
}

impl<'a> PathSquares<'a> {
    pub fn new(cell: &'a IsoCell, sprites: &'a IsoSpriteManager) -> Self {
        Self {
            objects: pz_world::ObjectHooks::new(cell, sprites),
            sprites,
        }
    }

    fn sprite_name<'b>(&'b self, obj: &'b pz_world::IsoObject) -> Option<&'b str> {
        if let Some(idx) = obj.sprite.tile_projection() {
            let n = self.sprites.sprites[idx].name();
            if !n.is_empty() {
                return Some(n);
            }
        }
        if let Some(pz_world::objects::SpriteName::Str(s)) = &obj.sprite_name {
            if !s.is_empty() {
                return Some(s.as_str());
            }
        }
        None
    }
}

impl pz_pathfind::square_bits::SquareBitsHooks for PathSquares<'_> {
    fn is_barricaded(&self, sq: &pz_world::IsoGridSquare, obj: &pz_world::IsoObject) -> bool {
        self.objects.object_barricaded(sq, obj)
    }

    fn has_lit_campfire(&self, sq: &pz_world::IsoGridSquare) -> bool {
        if lit_campfire_at((sq.x, sq.y, sq.z)) {
            return true;
        }
        sq.objects.iter().any(|slot| {
            slot.owner_slot().try_borrow().is_ok_and(|o| {
                matches!(o.kind, pz_world::ObjectKind::Fire(ref f) if f.perm && !f.smoke)
            })
        })
    }

    fn has_farming_plant(&self, sq: &pz_world::IsoGridSquare) -> bool {
        global_object_at("farming", sq.x, sq.y, sq.z).is_some()
    }

    fn bent_fences_enabled(&self) -> bool {
        crate::bind_bent_fences::shared_bent_fences()
            .try_borrow()
            .is_ok_and(|bf| bf.is_enabled())
    }

    fn is_unbent_object(&self, _sq: &pz_world::IsoGridSquare, obj: &pz_world::IsoObject) -> bool {
        let Some(name) = self.sprite_name(obj) else {
            return false;
        };
        crate::bind_bent_fences::shared_bent_fences()
            .try_borrow()
            .is_ok_and(|bf| bf.is_unbent_tile(name))
    }

    fn in_safehouse(&self, sq: &pz_world::IsoGridSquare) -> bool {
        crate::bind_safehouse::is_in_safehouse(sq.x, sq.y)
    }
}

/// Whether a campfire burns there.
pub fn lit_campfire_at((x, y, z): (i32, i32, i32)) -> bool {
    global_object_at("campfire", x, y, z)
        .is_some_and(|o| matches!(o.mod_data.get_str("isLit"), pz_kahlua::Value::Bool(true)))
}

/// The object of the global system `name` on a square, of either side.
pub fn global_object_at(
    name: &str,
    x: i32,
    y: i32,
    z: i32,
) -> Option<Rc<GlobalObject>> {
    for side in [Side::Client, Side::Server] {
        if none_near(side, x, y) {
            continue;
        }
        if let Some(sys) = system_by_name(side, name) {
            if let Ok(Some(obj)) = sys.get_object_at(x, y, z) {
                return Some(obj);
            }
        }
    }
    None
}

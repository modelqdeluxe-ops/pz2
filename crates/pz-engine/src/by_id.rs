//! The zombie with an id, without walking a whole horde to find it.

use pz_characters::CharacterList;
use pz_lua_api::bind_character_sim::LuaGameCharacter;
use pz_lua_api::bind_characters::LuaItem;
use pz_world_states::place_of;

pub(crate) fn of(list: &CharacterList<LuaItem>, id: i32) -> Option<&LuaGameCharacter> {
    place_of(list, id).map(|i| &*list[i])
}

pub(crate) fn of_mut(list: &mut CharacterList<LuaItem>, id: i32) -> Option<&mut LuaGameCharacter> {
    place_of(list, id).map(|i| &mut *list[i])
}

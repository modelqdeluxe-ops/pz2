//! What the crafting window's search box asks for. A name fits a text in
//! five ways, and the recipes come out in that order, each group sorted by
//! the window's own choice: the whole name, how it starts, all the words
//! whole, all the words begun, and the text anywhere in it.

use super::{class_cast, null_or_whitespace};
use crate::item_tooltip::chr::call_or;
use pz_kahlua::{LuaResult, Thread, Value};
use pz_scripts::objects::definitions::FluidDefinitionScript;
use pz_scripts::objects::entity::components::crafting::CraftRecipe;
use pz_scripts::objects::items::Item;
use pz_scripts::{ScriptRef, ScriptType};

/// How well a name fits the text, the best first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(super) enum Fit {
    Whole,
    Starts,
    WholeWords,
    StartedWords,
    Inside,
}

pub(super) const FITS: [Fit; 5] = [Fit::Whole, Fit::Starts, Fit::WholeWords, Fit::StartedWords, Fit::Inside];

/// Both in lower case.
pub(super) fn fit(name: &str, text: &str, only_whole: bool) -> Option<Fit> {
    if name == text {
        return Some(Fit::Whole);
    }
    if only_whole {
        return None;
    }
    if name.starts_with(text) {
        return Some(Fit::Starts);
    }
    let words: Vec<&str> = name.split(' ').collect();
    let (mut whole, mut started) = (true, true);
    for part in text.split(' ') {
        whole &= words.contains(&part);
        started &= words.iter().any(|w| w.starts_with(part));
    }
    match (whole, started) {
        (true, _) => Some(Fit::WholeWords),
        (_, true) => Some(Fit::StartedWords),
        _ => name.contains(text).then_some(Fit::Inside),
    }
}

/// Where the text is looked for.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Place {
    Name,
    Mod,
    Tags,
    Inputs,
    Outputs,
}

/// A text of the search box, read: `!` before it asks for an item by its full
/// type, `@` for a mod's name, `$` for a tag, and `-@-` after it says where to
/// look (the window's own menu adds it).
#[derive(Debug)]
pub(super) struct Search {
    text: String,
    place: Place,
    full_type: bool,
    /// The text is the name of a fluid's type.
    fluid: bool,
}

impl Search {
    /// `None` for a text that asks for nothing.
    pub fn read(filter: Option<&str>) -> Option<Search> {
        let mut text = filter.filter(|f| !null_or_whitespace(Some(f)))?;
        let full_type = text.starts_with('!');
        text = text.strip_prefix('!').unwrap_or(text);
        let mut place = Place::Name;
        if let Some(rest) = text.strip_prefix('@') {
            (text, place) = (rest, Place::Mod);
        } else if let Some(rest) = text.strip_prefix('$') {
            (text, place) = (rest, Place::Tags);
        } else if let Some((rest, at)) = text.split_once("-@-") {
            text = rest;
            if at.eq_ignore_ascii_case("InputName") {
                place = Place::Inputs;
            } else if at.eq_ignore_ascii_case("OutputName") {
                place = Place::Outputs;
            }
        }
        let text = text.to_lowercase();
        let sm = crate::bind_registry::shared_script_manager();
        let fluid = matches!(place, Place::Inputs | Place::Outputs)
            && sm
                .get_all::<FluidDefinitionScript>(ScriptType::FluidDefinition)
                .iter()
                .any(|f| f.borrow().fluid_type_string().is_some_and(|n| n.eq_ignore_ascii_case(&text)));
        Some(Search { text, place, full_type, fluid })
    }

    fn fit(&self, name: &str) -> Option<Fit> {
        fit(&name.to_lowercase(), &self.text, false)
    }

    fn item(&self, script: &ScriptRef) -> Option<Fit> {
        let item = script.downcast::<Item>()?;
        let item = item.borrow();
        let name = if self.full_type { item.full_name() } else { item.display_name().to_string() };
        fit(&name.to_lowercase(), &self.text, self.full_type)
    }

    /// How well the recipe fits, if it does.
    pub fn of(&self, thread: &mut Thread, script: &ScriptRef) -> LuaResult<Option<Fit>> {
        let recipe = script.downcast::<CraftRecipe>().ok_or_else(class_cast)?;
        if self.fluid {
            return self.of_fluids(thread, &recipe.borrow());
        }
        let recipe = recipe.borrow();
        Ok(match self.place {
            Place::Name => recipe.translation_name().and_then(|n| self.fit(n)),
            Place::Mod => self.fit(if recipe.is_vanilla() { "Project Zomboid" } else { recipe.mod_id().unwrap_or_default() }),
            Place::Tags => recipe.tags().iter().filter_map(|t| self.fit(t)).min(),
            Place::Inputs => recipe.inputs().flat_map(|i| i.possible_input_items()).filter_map(|s| self.item(s)).min(),
            Place::Outputs => recipe
                .outputs()
                .filter_map(|o| recipe.output_mapper_for(o))
                .flat_map(|m| m.result_items().iter())
                .filter_map(|s| self.item(s))
                .min(),
        })
    }

    fn of_fluids(&self, thread: &mut Thread, recipe: &CraftRecipe) -> LuaResult<Option<Fit>> {
        let mut fluids: Vec<Value> = Vec::new();
        if self.place == Place::Inputs {
            let sm = crate::bind_registry::shared_script_manager();
            for input in recipe.io_lines().iter().filter_map(|l| l.as_input()) {
                fluids.extend(crate::bind_scripts::crafting::possible_input_fluids(&sm, input));
            }
        } else {
            for output in recipe.io_lines().iter().filter_map(|l| l.as_output()) {
                if let Some(name) = output.loaded_fluid() {
                    let fluid = pz_entity::FluidRef::named(name);
                    fluids.push(crate::bind_fluid_barricade_regions::fluid_of_ref(&fluid));
                }
            }
        }
        let mut best = None;
        for fluid in fluids.iter().filter(|f| !f.is_nil()) {
            let name = call_or(thread, fluid, "getTranslatedName", &[], Value::Nil)?;
            let found = name.as_str().and_then(|n| fit(&n.to_lowercase(), &self.text, self.full_type));
            best = [best, found].into_iter().flatten().min();
        }
        Ok(best)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_fits_in_the_order_of_the_game() {
        assert_eq!(fit("make stone axe", "make stone axe", false), Some(Fit::Whole));
        assert_eq!(fit("make stone axe", "make st", false), Some(Fit::Starts));
        assert_eq!(fit("make stone axe", "axe stone", false), Some(Fit::WholeWords));
        assert_eq!(fit("make stone axe", "ax ma", false), Some(Fit::StartedWords));
        assert_eq!(fit("make stone axe", "tone", false), Some(Fit::Inside));
        assert_eq!(fit("make stone axe", "wood", false), None);
        assert_eq!(fit("base.axe", "base.ax", true), None, "a full type is asked for whole");
    }

    #[test]
    fn the_marks_say_where_to_look() {
        assert!(Search::read(Some("  ")).is_none());
        let s = Search::read(Some("@Mod")).unwrap();
        assert_eq!((s.text.as_str(), s.place), ("mod", Place::Mod));
        let s = Search::read(Some("!Base.Axe-@-OutputName")).unwrap();
        assert_eq!((s.text.as_str(), s.place, s.full_type), ("base.axe", Place::Outputs, true));
    }
}

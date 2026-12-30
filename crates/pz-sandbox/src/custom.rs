//! `CustomSandboxOptions`: the options mods add to a game's, from the
//! `media/sandbox-options.txt` of each.

use pz_script_parser::Block;

use crate::defs::{OptionDef, OptionKind};

/// An option of a mod and the page it is shown in.
#[derive(Clone, Debug, PartialEq)]
pub struct Custom {
    pub def: OptionDef,
    pub page: Option<String>,
}

/// `CustomSandboxOptions.readFile`: what `text` adds. Something wrong ends
/// it there, with what came before; an option that lacks something is left
/// out. Both are told in `problems`.
pub fn read(text: &str, problems: &mut Vec<String>) -> Vec<Custom> {
    let mut out = Vec::new();
    // Line by line and without what ends them.
    let whole: String = text.trim_start_matches('\u{feff}').lines().collect();
    let block = pz_script_parser::parse(&pz_script_parser::strip_comments(&whole));
    if value(&block, "VERSION").and_then(|v| v.parse().ok()) != Some(1) {
        problems.push("invalid or missing VERSION".into());
        return out;
    }
    for option in &block.children {
        if !option.type_str().eq_ignore_ascii_case("option") {
            problems.push(format!("unknown block type \"{}\"", option.type_str()));
            break;
        }
        match parse(option) {
            Some(custom) => out.push(custom),
            None => problems.push(format!("failed to parse custom sandbox option \"{}\"", option.id.as_deref().unwrap_or_default())),
        }
    }
    out
}

fn value(block: &Block, key: &str) -> Option<String> {
    block.get_value(key).map(|v| v.get_value().trim().to_string())
}

fn number(block: &Block, key: &str) -> Option<f64> {
    // `Double.parseDouble` takes the letter of the type.
    value(block, key)?.trim_end_matches(['f', 'F', 'd', 'D']).parse().ok()
}

fn whole(block: &Block, key: &str) -> Option<i32> {
    value(block, key)?.parse().ok()
}

fn parse(block: &Block) -> Option<Custom> {
    let name = block.id.as_deref().filter(|id| !id.trim().is_empty() && !id.contains('='))?;
    let text = |key| value(block, key).filter(|v| !v.is_empty());
    let kind = match value(block, "type")?.as_str() {
        "boolean" => OptionKind::Boolean { default: value(block, "default")?.eq_ignore_ascii_case("true") },
        "integer" => OptionKind::Integer { min: whole(block, "min")?, max: whole(block, "max")?, default: whole(block, "default")? },
        "double" => OptionKind::Double { min: number(block, "min")?, max: number(block, "max")?, default: number(block, "default")? },
        "string" => OptionKind::String { default: value(block, "default")?, max_length: -1 },
        "enum" => OptionKind::Enum {
            num_values: whole(block, "numValues").filter(|n| *n > 0)?,
            default: whole(block, "default").filter(|n| *n > 0)?,
        },
        _ => return None,
    };
    let def = OptionDef { name: name.to_string(), kind, translation: text("translation"), value_translation: text("valueTranslation") };
    Some(Custom { def, page: text("page") })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SandboxOptions;

    #[test]
    fn a_mod_adds_its_options() {
        let text = "VERSION = 1,\r\n/* what it does */\r\noption Power.Speed\r\n{\r\n type = double, min = 0.25, max = 4.0f, default = 1.5,\r\n page = Power, translation = Power_Speed,\r\n}\r\noption Power.On { type = boolean, default = true, }\noption Power.How { type = enum, numValues = 3, default = 2, valueTranslation = Hows, }\noption Power.Bad { type = integer, default = 3, }\noption Alone { type = integer, min = 0, max = 9, default = 3, }\noption Power.List { type = string, default = Base.Axe;Base.Saw, }";
        let mut problems = Vec::new();
        let customs = read(text, &mut problems);
        assert_eq!(problems, ["failed to parse custom sandbox option \"Power.Bad\""]);
        assert_eq!(customs.iter().map(|c| c.def.name.as_str()).collect::<Vec<_>>(), ["Power.Speed", "Power.On", "Power.How", "Alone", "Power.List"]);
        assert_eq!(customs[0].page.as_deref(), Some("Power"));
        assert_eq!(customs[2].def.value_translation.as_deref(), Some("Hows"));
        let mut options = SandboxOptions::new(&[]);
        for c in &customs {
            options.new_custom_option(&c.def, c.page.as_deref());
        }
        let vars = pz_kahlua::TableRef::new();
        options.to_lua(&vars);
        let number = |t: &pz_kahlua::TableRef, key: &str| match t.get_str(key) {
            pz_kahlua::Value::Num(n) => n,
            other => panic!("{key}: {other:?}"),
        };
        let pz_kahlua::Value::Table(power) = vars.get_str("Power") else { panic!("no table of the mod's") };
        assert_eq!(number(&power, "Speed"), 1.5);
        assert_eq!(number(&power, "How"), 2.0);
        assert_eq!(number(&vars, "Alone"), 3.0);
        options.remove_custom_options();
        assert!(options.option_by_name("Power.Speed").is_none());
        // Without a version it is not one of these files.
        assert!(read("option A { type = boolean, default = true, }", &mut problems).is_empty());
    }
}

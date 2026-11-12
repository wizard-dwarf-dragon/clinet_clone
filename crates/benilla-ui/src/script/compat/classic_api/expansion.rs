//! ClassicAPI's `Expansion` namespace: bare globals an addon feature-detects the client era with.
//! benilla is 1.12.1, so the level is always `LE_EXPANSION_CLASSIC` (0) — these are constants, and
//! deliberately so: a fork that ever targeted a later era would change the constant here, not the
//! three comparisons.

use mlua::{Lua, Value};

/// `LE_EXPANSION_CLASSIC`. Vanilla is expansion 0 on the modern scale.
const CLASSIC: i64 = 0;

/// The level cap of the era [`CLASSIC`] names.
const MAX_PLAYER_LEVEL: i64 = 60;

/// `LE_EXPANSION_*`: the modern client's era scale. `LEVEL_CURRENT` is the era this client is.
const EXPANSIONS: &[(&str, i64)] = &[
    ("LE_EXPANSION_LEVEL_CURRENT", CLASSIC),
    ("LE_EXPANSION_CLASSIC", CLASSIC),
    ("LE_EXPANSION_BURNING_CRUSADE", 1),
    ("LE_EXPANSION_WRATH_OF_THE_LICH_KING", 2),
    ("LE_EXPANSION_CATACLYSM", 3),
    ("LE_EXPANSION_MISTS_OF_PANDARIA", 4),
    ("LE_EXPANSION_WARLORDS_OF_DRAENOR", 5),
    ("LE_EXPANSION_LEGION", 6),
    ("LE_EXPANSION_BATTLE_FOR_AZEROTH", 7),
    ("LE_EXPANSION_SHADOWLANDS", 8),
    ("LE_EXPANSION_DRAGONFLIGHT", 9),
    ("LE_EXPANSION_WAR_WITHIN", 10),
    ("LE_EXPANSION_MIDNIGHT", 11),
];

/// `LE_ITEM_QUALITY_*` and `LE_UNIT_STAT_*`: the flat-global spellings of two scales 1.12 already
/// uses. The quality ramp is `ITEM_QUALITY<n>_DESC`'s index; the stat ids are `UnitStat`'s.
/// The script-binding and insert-mode rows are names only: nothing here takes them as an
/// argument, and a mixin library that reads them at file scope must not find nil.
const FLAT_ENUMS: &[(&str, i64)] = &[
    ("LE_ITEM_QUALITY_POOR", 0),
    ("LE_ITEM_QUALITY_COMMON", 1),
    ("LE_ITEM_QUALITY_UNCOMMON", 2),
    ("LE_ITEM_QUALITY_RARE", 3),
    ("LE_ITEM_QUALITY_EPIC", 4),
    ("LE_ITEM_QUALITY_LEGENDARY", 5),
    ("LE_ITEM_QUALITY_ARTIFACT", 6),
    ("LE_ITEM_QUALITY_HEIRLOOM", 7),
    ("LE_ITEM_QUALITY_WOWTOKEN", 8),
    ("LE_UNIT_STAT_STRENGTH", 1),
    ("LE_UNIT_STAT_AGILITY", 2),
    ("LE_UNIT_STAT_STAMINA", 3),
    ("LE_UNIT_STAT_INTELLECT", 4),
    ("LE_UNIT_STAT_SPIRIT", 5),
    ("LE_SCRIPT_BINDING_TYPE_INTRINSIC_PRECALL", 0),
    ("LE_SCRIPT_BINDING_TYPE_EXTRINSIC", 1),
    ("LE_SCRIPT_BINDING_TYPE_INTRINSIC_POSTCALL", 2),
    ("SCROLLING_MESSAGE_FRAME_INSERT_MODE_TOP", 1),
    ("SCROLLING_MESSAGE_FRAME_INSERT_MODE_BOTTOM", 2),
];

/// The comparison argument: a number or a numeric string, else the function's usage error.
fn level_arg(value: &Value, usage: &'static str) -> mlua::Result<f64> {
    match value {
        Value::Integer(i) => Ok(*i as f64),
        Value::Number(n) => Ok(*n),
        Value::String(s) => s
            .to_str()
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .ok_or_else(|| mlua::Error::runtime(usage)),
        _ => Err(mlua::Error::runtime(usage)),
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    for (name, value) in EXPANSIONS.iter().chain(FLAT_ENUMS) {
        g.set(*name, *value)?;
    }
    for name in [
        "GetClassicExpansionLevel",
        "GetExpansionLevel",
        "GetAccountExpansionLevel",
    ] {
        g.set(name, lua.create_function(|_, ()| Ok(CLASSIC))?)?;
    }
    g.set(
        "GetMaxPlayerLevel",
        lua.create_function(|_, ()| Ok(MAX_PLAYER_LEVEL))?,
    )?;
    // Booleans, not the 1.12 `1`/nil predicate shape: these are ClassicAPI's own additions, and
    // the upstream documents them as returning booleans, so a caller's `if ClassicExpansionAtLeast(1)`
    // reads the same here as it does there.
    g.set(
        "ClassicExpansionAtLeast",
        lua.create_function(|_, level: Value| {
            let level = level_arg(&level, "Usage: ClassicExpansionAtLeast(expansionLevel)")?;
            Ok(CLASSIC as f64 >= level)
        })?,
    )?;
    g.set(
        "ClassicExpansionAtMost",
        lua.create_function(|_, level: Value| {
            let level = level_arg(&level, "Usage: ClassicExpansionAtMost(expansionLevel)")?;
            Ok(CLASSIC as f64 <= level)
        })?,
    )?;
    // The game VM is never the glue screen's.
    let glue = lua.create_table()?;
    glue.set("IsOnGlueScreen", lua.create_function(|_, ()| Ok(false))?)?;
    g.set("C_Glue", glue)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::raised;
    use crate::script::UiScript;

    #[test]
    fn the_era_is_classic_and_the_comparisons_follow_it() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>("return GetClassicExpansionLevel()").unwrap(),
            0
        );

        assert!(s.eval::<bool>("return ClassicExpansionAtLeast(0)").unwrap());
        assert!(
            !s.eval::<bool>("return ClassicExpansionAtLeast(1)").unwrap(),
            "vanilla is not TBC or later"
        );
        assert!(s.eval::<bool>("return ClassicExpansionAtMost(0)").unwrap());
        assert!(s.eval::<bool>("return ClassicExpansionAtMost(2)").unwrap());
    }

    #[test]
    fn a_missing_or_non_numeric_level_is_a_usage_error() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            raised(&s, "ClassicExpansionAtLeast()"),
            "Usage: ClassicExpansionAtLeast(expansionLevel)"
        );
        assert_eq!(
            raised(&s, "ClassicExpansionAtMost({})"),
            "Usage: ClassicExpansionAtMost(expansionLevel)"
        );
        assert!(s
            .eval::<bool>(r#"return ClassicExpansionAtMost("1")"#)
            .unwrap());
    }

    #[test]
    fn the_modern_getters_and_flat_constants_describe_a_classic_client() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<Vec<i64>>(
                "return { GetExpansionLevel(), GetAccountExpansionLevel(), GetMaxPlayerLevel(),
                          LE_EXPANSION_LEVEL_CURRENT, LE_EXPANSION_CLASSIC, LE_EXPANSION_MIDNIGHT,
                          LE_ITEM_QUALITY_POOR, LE_ITEM_QUALITY_WOWTOKEN,
                          LE_UNIT_STAT_STRENGTH, LE_UNIT_STAT_SPIRIT }"
            )
            .unwrap(),
            vec![0, 0, 60, 0, 0, 11, 0, 8, 1, 5]
        );
        assert!(!s.eval::<bool>("return C_Glue.IsOnGlueScreen()").unwrap());
    }
}

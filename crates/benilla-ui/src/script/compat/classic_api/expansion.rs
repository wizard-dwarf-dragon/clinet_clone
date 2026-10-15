//! ClassicAPI's `Expansion` namespace: bare globals an addon feature-detects the client era with.
//! benilla is 1.12.1, so the level is always `LE_EXPANSION_CLASSIC` (0) — these are constants, and
//! deliberately so: a fork that ever targeted a later era would change the constant here, not the
//! three comparisons.

use mlua::Lua;

/// `LE_EXPANSION_CLASSIC`. Vanilla is expansion 0 on the modern scale.
const CLASSIC: i64 = 0;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    g.set(
        "GetClassicExpansionLevel",
        lua.create_function(|_, ()| Ok(CLASSIC))?,
    )?;
    // Booleans, not the 1.12 `1`/nil predicate shape: these are ClassicAPI's own additions, and
    // the upstream documents them as returning booleans, so a caller's `if ClassicExpansionAtLeast(1)`
    // reads the same here as it does there.
    g.set(
        "ClassicExpansionAtLeast",
        lua.create_function(|_, level: Option<i64>| Ok(CLASSIC >= level.unwrap_or(0)))?,
    )?;
    g.set(
        "ClassicExpansionAtMost",
        lua.create_function(|_, level: Option<i64>| Ok(CLASSIC <= level.unwrap_or(0)))?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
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
}

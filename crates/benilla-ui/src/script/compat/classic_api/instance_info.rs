//! ClassicAPI's `Instance` pair: `GetInstanceInfo` and `IsActiveBattlefieldArena`, bare globals
//! over the same `Map.dbc` row the stock `IsInInstance` reads (`script/instance.rs`).

use mlua::{Lua, MultiValue, Value};

use crate::script::Model;

/// `Map.dbc`'s `InstanceType` for an arena map. 1.12's own `IsInInstance` has no word for it and
/// says `"none"`; the later API these two belong to does.
const ARENA: u32 = 4;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    // GetInstanceInfo() -> name, instanceType, difficultyID, difficultyName, maxPlayers,
    // dynamicDifficulty, isDynamic, instanceID, instanceGroupSize. Always nine values. The
    // difficulty fields are the constants of a client with one difficulty; `maxPlayers` is the
    // map *type's* cap, because no per-map cap reaches the client (so a 20-player raid reads 40).
    // `name` and `instanceID` are nil outside the world, where there is no map to name.
    g.set(
        "GetInstanceInfo",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let ty = model.instance_type.unwrap_or(0);
            let (word, cap) = match ty {
                1 => ("party", 5),
                2 => ("raid", 40),
                3 => ("pvp", 40),
                ARENA => ("arena", 0),
                _ => ("none", 0),
            };
            let (name, id) = match &model.instance_map {
                Some((id, name)) => (
                    Value::String(lua.create_string(name)?),
                    Value::Integer(i64::from(*id)),
                ),
                None => (Value::Nil, Value::Nil),
            };
            Ok(MultiValue::from_vec(vec![
                name,
                Value::String(lua.create_string(word)?),
                Value::Integer(1),
                Value::String(lua.create_string("Normal")?),
                Value::Integer(cap),
                Value::Integer(0),
                Value::Boolean(false),
                id,
                Value::Integer(cap),
            ]))
        })?,
    )?;

    // IsActiveBattlefieldArena() -> isArena, isRegistered. The map's type is the authority, so
    // an open-world pit is not an arena; nothing tells the client a match is rated.
    g.set(
        "IsActiveBattlefieldArena",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok((model.instance_type == Some(ARENA), false))
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    #[test]
    fn instance_info_is_nine_values_with_the_type_cap_and_the_map_row() {
        let mut s = UiScript::new().unwrap();
        assert_eq!(s.arity("GetInstanceInfo()").unwrap(), 9);
        assert_eq!(
            s.eval::<(Option<String>, String, i64, String, i64)>("return GetInstanceInfo()")
                .unwrap(),
            (None, "none".into(), 1, "Normal".into(), 0)
        );

        s.set_instance_type(Some(2));
        s.set_instance_map(Some((409, "Molten Core")));
        assert_eq!(
            s.eval::<String>(
                r#"local n, t, d, dn, max, dyn, isDyn, id, size = GetInstanceInfo()
                return table.concat({n, t, d, dn, max, dyn, tostring(isDyn), id, size}, ",")"#
            )
            .unwrap(),
            "Molten Core,raid,1,Normal,40,0,false,409,40"
        );
    }

    #[test]
    fn only_an_arena_map_is_an_arena() {
        let mut s = UiScript::new().unwrap();
        s.set_instance_type(Some(3));
        assert_eq!(
            s.eval::<(bool, bool)>("return IsActiveBattlefieldArena()")
                .unwrap(),
            (false, false)
        );
        s.set_instance_type(Some(4));
        assert_eq!(
            s.eval::<(bool, bool)>("return IsActiveBattlefieldArena()")
                .unwrap(),
            (true, false)
        );
        assert_eq!(
            s.eval::<String>("return (select(2, GetInstanceInfo()))")
                .unwrap(),
            "arena"
        );
    }
}

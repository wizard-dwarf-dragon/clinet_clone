//! The `ClassicAPI` table: every function this layer adds, bound a second time under a name no
//! later file writes to.
//!
//! A Lua global belongs to whoever assigns it last, and FrameXML and every addon load after this
//! layer, so any of its names can be replaced silently. `ClassicAPI.X` holds the function the
//! layer installed: `ClassicAPI.GetServerTime == GetServerTime` reads false once something else
//! has taken the global, and the original stays callable. A namespaced function keeps its
//! namespace as a subtable (`ClassicAPI.C_Item.IsBound`, `ClassicAPI.coroutine.create`).
//!
//! The membership is measured, not listed: [`Before`] records the globals as they stand ahead of
//! the layer's first install, and [`install`] mirrors each function that is new or different
//! after its last. Values are left out (a mirrored constant or enum table would be a stale copy),
//! and so are the `*Mixin` tables, whose functions are methods and not calls.

use std::collections::HashMap;
use std::ffi::c_void;

use mlua::{Lua, Table, Value};

/// A function's identity, or null for anything that is not a function.
fn function_id(value: &Value) -> *const c_void {
    match value {
        Value::Function(_) => value.to_pointer(),
        _ => std::ptr::null(),
    }
}

/// The string-keyed functions of one table, by key.
fn functions_of(table: &Table) -> mlua::Result<HashMap<String, *const c_void>> {
    let mut out = HashMap::new();
    for pair in table.pairs::<Value, Value>() {
        let (key, value) = pair?;
        let (Value::String(key), Value::Function(_)) = (&key, &value) else {
            continue;
        };
        if let Ok(key) = key.to_str() {
            out.insert(key.to_string(), function_id(&value));
        }
    }
    Ok(out)
}

/// The global functions, and the functions one level inside each global table, as they stand at
/// one moment.
pub(super) struct Before {
    globals: HashMap<String, *const c_void>,
    tables: HashMap<String, HashMap<String, *const c_void>>,
}

impl Before {
    pub(super) fn capture(lua: &Lua) -> mlua::Result<Self> {
        let g = lua.globals();
        let mut tables = HashMap::new();
        for pair in g.pairs::<Value, Value>() {
            let (key, value) = pair?;
            let (Value::String(key), Value::Table(table)) = (&key, &value) else {
                continue;
            };
            if *table == g {
                continue;
            }
            if let Ok(key) = key.to_str() {
                tables.insert(key.to_string(), functions_of(table)?);
            }
        }
        Ok(Self {
            globals: functions_of(&g)?,
            tables,
        })
    }
}

/// Build `ClassicAPI` from what changed since `before` was captured.
pub(super) fn install(lua: &Lua, before: &Before) -> mlua::Result<()> {
    let g = lua.globals();
    let mirror = lua.create_table()?;
    for pair in g.pairs::<Value, Value>() {
        let (key, value) = pair?;
        let Value::String(key) = &key else { continue };
        let Ok(name) = key.to_str().map(|s| s.to_string()) else {
            continue;
        };
        match &value {
            Value::Function(_) => {
                if before.globals.get(&name).copied() != Some(function_id(&value)) {
                    mirror.raw_set(name, value)?;
                }
            }
            Value::Table(table) if *table != g && !name.ends_with("Mixin") => {
                let known = before.tables.get(&name);
                let mut added: Option<Table> = None;
                for (field, id) in functions_of(table)? {
                    if known.and_then(|k| k.get(&field)).copied() == Some(id) {
                        continue;
                    }
                    let sub = match &added {
                        Some(sub) => sub.clone(),
                        None => {
                            let sub = lua.create_table()?;
                            added = Some(sub.clone());
                            sub
                        }
                    };
                    sub.raw_set(field.as_str(), table.raw_get::<Value>(field.as_str())?)?;
                }
                if let Some(sub) = added {
                    mirror.raw_set(name, sub)?;
                }
            }
            _ => {}
        }
    }
    // `wipe` is the client's own global from before this layer, and the DLL publishes its own
    // copy here as `ClassicAPI.wipe` for code that must not depend on a global an addon may
    // replace.
    if mirror.raw_get::<Value>("wipe")?.is_nil() {
        if let Value::Function(wipe) = g.raw_get::<Value>("wipe")? {
            mirror.raw_set("wipe", wipe)?;
        }
    }
    g.set("ClassicAPI", mirror)
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    #[test]
    fn the_mirror_holds_the_layers_functions_and_survives_a_replaced_global() {
        let s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>(
                "return ClassicAPI.GetClassicExpansionLevel == GetClassicExpansionLevel
                    and ClassicAPI.C_Timer.After == C_Timer.After
                    and ClassicAPI.C_CVar.SetCVar == C_CVar.SetCVar
                    and ClassicAPI.strsplit == strsplit
                    and ClassicAPI.BreakUpLargeNumbers == BreakUpLargeNumbers
                    and ClassicAPI.string.split == string.split
                    and ClassicAPI.table.wipe == table.wipe
                    and ClassicAPI.wipe == wipe"
            )
            .unwrap());
        s.run("Kept = GetClassicExpansionLevel GetClassicExpansionLevel = function() return 9 end")
            .unwrap();
        assert!(s
            .eval::<bool>(
                "return ClassicAPI.GetClassicExpansionLevel == Kept
                    and ClassicAPI.GetClassicExpansionLevel ~= GetClassicExpansionLevel
                    and ClassicAPI.GetClassicExpansionLevel() == 0"
            )
            .unwrap());
    }

    #[test]
    fn stock_functions_values_enums_and_mixins_are_not_mirrored() {
        let s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>(
                "return ClassicAPI.UnitName == nil and ClassicAPI.string.format == nil
                    and ClassicAPI.CLASSIC_API_VERSION == nil and ClassicAPI.Enum == nil
                    and ClassicAPI.ColorMixin == nil and ClassicAPI.ClassicAPI == nil
                    and ClassicAPI._G == nil"
            )
            .unwrap());
        assert!(s
            .eval::<bool>(
                "for name, value in pairs(ClassicAPI) do
                   if type(value) == 'table' then
                     for _, f in pairs(value) do
                       if type(f) ~= 'function' then return false end
                     end
                   elseif type(value) ~= 'function' then
                     return false
                   end
                 end
                 return true"
            )
            .unwrap());
    }
}

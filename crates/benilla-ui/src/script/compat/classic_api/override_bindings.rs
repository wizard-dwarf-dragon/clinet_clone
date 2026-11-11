//! The override-binding globals: `SetOverrideBinding` and its four typed siblings, and
//! `ClearOverrideBindings`.
//!
//! An override is a second, unsaved binding table a frame owns. It outranks the saved table
//! (`script/keybind.rs`) while it stands: for one key the newest priority override wins, then the
//! newest normal one, then the saved binding, and removing an override uncovers the one beneath.
//! `ClearOverrideBindings(owner)` drops everything one frame set. Nothing is written to the
//! binding files, and the table dies with the VM, which is what a reload is.
//!
//! The table lives in the keybind state so one generation counter covers both layers: any change
//! here makes the app rebuild its dispatch map and fire `UPDATE_BINDINGS`, exactly as a saved
//! rebind does. An override's command is either a registered command's name or one of the four
//! direct actions (`SPELL name`, `ITEM name`, `MACRO name`, `CLICK button:mouse`); the typed
//! setters only spell that command for the caller.
//!
//! The `SecureHandler*` half (`compat/classic_api/secure.rs`'s `SetBindingClick` and friends) is
//! the same table seen from inside a snippet and stays a no-op: there are no snippets to run.

use mlua::{Lua, Table, Value};

use crate::script::keybind::{click_command, text_arg};
use crate::script::object::decode_id;
use crate::script::Model;

/// The owning frame's id; a usage error names the verb when the first argument is not a frame.
fn owner_id(owner: &Value, usage: &'static str) -> mlua::Result<u32> {
    match owner {
        Value::Table(t) => decode_id(t).map_err(|_| mlua::Error::runtime(usage)),
        _ => Err(mlua::Error::runtime(usage)),
    }
}

fn truthy(v: &Value) -> bool {
    !matches!(v, Value::Nil | Value::Boolean(false))
}

/// Store or remove one override and answer nothing, as every setter of the family does.
fn store(
    lua: &Lua,
    owner: u32,
    priority: bool,
    key: &str,
    command: Option<String>,
) -> mlua::Result<()> {
    let mut model = lua.app_data_mut::<Model>().expect("model app_data");
    model
        .keybinds
        .set_override(owner, priority, key, command.as_deref());
    Ok(())
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    g.set(
        "SetOverrideBinding",
        lua.create_function(
            |lua, (owner, priority, key, command): (Value, Value, Value, Value)| {
                const USAGE: &str =
                    "Usage: SetOverrideBinding(owner, isPriority, \"KEY\" [, \"COMMAND\"])";
                let owner = owner_id(&owner, USAGE)?;
                let key = text_arg(&key).ok_or_else(|| mlua::Error::runtime(USAGE))?;
                store(lua, owner, truthy(&priority), &key, text_arg(&command))
            },
        )?,
    )?;
    for (name, prefix, usage) in [
        (
            "SetOverrideBindingSpell",
            "SPELL",
            "Usage: SetOverrideBindingSpell(owner, isPriority, \"KEY\" [, \"spellname\"])",
        ),
        (
            "SetOverrideBindingItem",
            "ITEM",
            "Usage: SetOverrideBindingItem(owner, isPriority, \"KEY\" [, \"itemname\"])",
        ),
        (
            "SetOverrideBindingMacro",
            "MACRO",
            "Usage: SetOverrideBindingMacro(owner, isPriority, \"KEY\" [, \"macroname\"|macroId])",
        ),
    ] {
        g.set(
            name,
            lua.create_function(
                move |lua, (owner, priority, key, what): (Value, Value, Value, Value)| {
                    let owner = owner_id(&owner, usage)?;
                    let key = text_arg(&key).ok_or_else(|| mlua::Error::runtime(usage))?;
                    let command = text_arg(&what)
                        .filter(|w| !w.is_empty())
                        .map(|w| format!("{prefix} {w}"));
                    store(lua, owner, truthy(&priority), &key, command)
                },
            )?,
        )?;
    }
    g.set(
        "SetOverrideBindingClick",
        lua.create_function(
            |lua, (owner, priority, key, button, mouse): (Value, Value, Value, Value, Value)| {
                const USAGE: &str = "Usage: SetOverrideBindingClick(owner, isPriority, \"KEY\" [, \"buttonName\" [, \"mouseButton\"]])";
                let owner = owner_id(&owner, USAGE)?;
                let key = text_arg(&key).ok_or_else(|| mlua::Error::runtime(USAGE))?;
                let command = text_arg(&button)
                    .filter(|b| !b.is_empty())
                    .map(|b| click_command(&b, text_arg(&mouse)));
                store(lua, owner, truthy(&priority), &key, command)
            },
        )?,
    )?;
    g.set(
        "ClearOverrideBindings",
        lua.create_function(|lua, owner: Table| {
            let Ok(owner) = decode_id(&owner) else {
                return Err(mlua::Error::runtime("Usage: ClearOverrideBindings(owner)"));
            };
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            model.keybinds.clear_overrides(owner);
            Ok(())
        })?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::keybind::KeybindCommand;
    use crate::script::UiScript;

    fn script() -> UiScript {
        let mut s = UiScript::new().unwrap();
        s.register_bindings(&[
            KeybindCommand {
                name: "JUMP",
                category: "BINDING_HEADER_MOVEMENT",
                run_on_up: false,
                default1: Some("SPACE"),
                default2: None,
            },
            KeybindCommand {
                name: "TOGGLESHEATH",
                category: "BINDING_HEADER_MISC",
                run_on_up: false,
                default1: Some("Z"),
                default2: None,
            },
        ]);
        s.run(r#"A = CreateFrame("Frame") B = CreateFrame("Frame")"#)
            .unwrap();
        s
    }

    #[test]
    fn an_override_outranks_the_saved_binding_until_it_is_removed() {
        let s = script();
        s.run(r#"SetOverrideBinding(A, false, "space", "TOGGLESHEATH")"#)
            .unwrap();
        // The saved layer is untouched; the layered read sees the override.
        assert_eq!(
            s.eval::<String>(r#"return GetBindingAction("SPACE")"#)
                .unwrap(),
            "JUMP"
        );
        assert_eq!(
            s.eval::<String>(r#"return GetBindingAction("SPACE", true)"#)
                .unwrap(),
            "TOGGLESHEATH"
        );
        assert_eq!(
            s.eval::<String>(r#"return GetBindingByKey("SPACE")"#)
                .unwrap(),
            "TOGGLESHEATH"
        );
        assert_eq!(
            s.keybind_layered(),
            vec![("SPACE".to_owned(), "TOGGLESHEATH".to_owned())]
        );
        s.run(r#"SetOverrideBinding(A, false, "SPACE", nil)"#)
            .unwrap();
        assert_eq!(
            s.eval::<String>(r#"return GetBindingAction("SPACE", true)"#)
                .unwrap(),
            "JUMP"
        );
        assert!(s.keybind_layered().is_empty());
    }

    #[test]
    fn the_newest_priority_override_wins_then_the_newest_normal_one() {
        let mut s = script();
        s.run(
            r#"
            SetOverrideBindingSpell(A, true, "T", "Frostbolt")
            SetOverrideBindingItem(B, false, "T", "Hearthstone")
            SetOverrideBindingClick(B, false, "Y", "SomeButton")
            SetOverrideBindingMacro(B, false, "U", "Burst")
        "#,
        )
        .unwrap();
        let at = |s: &mut UiScript, key: &str| {
            s.eval::<String>(&format!(r#"return GetBindingAction("{key}", true)"#))
                .unwrap()
        };
        assert_eq!(at(&mut s, "T"), "SPELL Frostbolt");
        assert_eq!(at(&mut s, "Y"), "CLICK SomeButton:LeftButton");
        assert_eq!(at(&mut s, "U"), "MACRO Burst");
        // Clearing one owner uncovers the other's.
        s.run("ClearOverrideBindings(A)").unwrap();
        assert_eq!(at(&mut s, "T"), "ITEM Hearthstone");
        s.run("ClearOverrideBindings(B)").unwrap();
        assert_eq!(at(&mut s, "T"), "");
        assert_eq!(s.take_errors(), Vec::<String>::new());
    }

    #[test]
    fn every_change_moves_the_generation_the_dispatch_watches() {
        let s = script();
        let before = s.keybinds_generation();
        s.run(r#"SetOverrideBinding(A, true, "F5", "JUMP")"#)
            .unwrap();
        let set = s.keybinds_generation();
        assert!(set > before);
        s.run("ClearOverrideBindings(A)").unwrap();
        assert!(s.keybinds_generation() > set);
        // Clearing an owner with nothing set is not a change.
        let idle = s.keybinds_generation();
        s.run("ClearOverrideBindings(A)").unwrap();
        assert_eq!(s.keybinds_generation(), idle);
    }

    #[test]
    fn an_owner_that_is_not_a_frame_is_a_usage_error() {
        let s = script();
        let err: String = s
            .eval(r#"local ok, e = pcall(SetOverrideBinding, "A", true, "T", "JUMP") return tostring(e)"#)
            .unwrap();
        assert!(err.contains("Usage: SetOverrideBinding"), "{err}");
    }
}

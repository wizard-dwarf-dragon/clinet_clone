//! Modified clicks: named actions that are live while a set of modifier keys, and optionally a
//! mouse button, is held. `IsModifiedClick`, `GetModifiedClick`, `SetModifiedClick`,
//! `GetNumModifiedClickActions`, `GetModifiedClickAction`.
//!
//! The table is the eighteen stock actions with their default bindings, in a fixed order the two
//! enumerating verbs index. A binding is modifier names joined with `-`, optionally ending in
//! `BUTTON1`..`BUTTON5`, or `NONE`, which nothing held can satisfy.
//!
//! The held state is what the stock key tests read (`Model::modifiers`, one bit per pair: this
//! client does not tell a left modifier from a right one, so `LSHIFT` and `RSHIFT` both read the
//! shift bit). A binding that names a mouse button is matched against the button of the click
//! handler running right now, and against the device when none is.
//!
//! A change lasts for the session. The binding files hold key bindings only, so `SaveBindings`
//! does not keep it, and an addon's `<ModifiedClick>` element in `Bindings.xml` is not read.

use mlua::{Lua, Value};

use crate::script::binding_abi::flag;
use crate::script::Model;

/// The stock actions and their defaults, in enumeration order.
const DEFAULTS: [(&str, &str); 18] = [
    ("SELFCAST", "ALT"),
    ("FOCUSCAST", "NONE"),
    ("AUTOLOOTTOGGLE", "SHIFT"),
    ("MAILAUTOLOOTTOGGLE", "SHIFT"),
    ("STICKYCAMERA", "CTRL"),
    ("CHATLINK", "SHIFT-BUTTON1"),
    ("DRESSUP", "CTRL-BUTTON1"),
    ("SOCKETITEM", "SHIFT-BUTTON2"),
    ("SPLITSTACK", "SHIFT"),
    ("PICKUPACTION", "SHIFT"),
    ("PICKUPITEM", "SHIFT"),
    ("COMPAREITEMS", "SHIFT"),
    ("OPENALLBAGS", "SHIFT"),
    ("QUESTWATCHTOGGLE", "SHIFT"),
    ("TOKENWATCHTOGGLE", "SHIFT"),
    ("SHOWITEMFLYOUT", "ALT"),
    ("SHOWMULTICASTFLYOUT", "ALT"),
    ("TRADESEARCHADD", "SHIFT"),
];

/// The live table, `(action, binding)`, kept beside the model as VM app data.
struct ModifiedClicks(Vec<(String, String)>);

/// One parsed binding: which of shift, ctrl and alt it needs, and a mouse button index if any.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Need {
    mods: [bool; 3],
    button: Option<usize>,
}

/// The modifier bit a name reads; both sides of a pair read the same one.
fn modifier_bit(name: &str) -> Option<usize> {
    match name {
        "SHIFT" | "LSHIFT" | "RSHIFT" => Some(0),
        "CTRL" | "LCTRL" | "RCTRL" => Some(1),
        "ALT" | "LALT" | "RALT" => Some(2),
        _ => None,
    }
}

/// Parse a binding string; `None` for `NONE` and for anything that is not a binding.
fn parse(binding: &str) -> Option<Need> {
    let mut need = Need {
        mods: [false; 3],
        button: None,
    };
    let mut any = false;
    let mut parts = binding.split('-').peekable();
    while let Some(part) = parts.next() {
        if let Some(bit) = modifier_bit(part) {
            need.mods[bit] = true;
        } else {
            // A mouse button closes the binding and is `BUTTON1`..`BUTTON5`.
            let n: usize = part.strip_prefix("BUTTON")?.parse().ok()?;
            if !(1..=5).contains(&n) || parts.peek().is_some() {
                return None;
            }
            need.button = Some(n - 1);
        }
        any = true;
    }
    any.then_some(need)
}

/// Whether `need` is met by what is held now.
fn met(model: &Model, need: Need) -> bool {
    let held = [model.modifiers.0, model.modifiers.1, model.modifiers.2];
    if need.mods.iter().zip(held).any(|(n, h)| *n && !h) {
        return false;
    }
    match need.button {
        None => true,
        Some(i) => match model.click_stack.last() {
            Some(clicked) => button_index(clicked) == Some(i),
            None => model.mouse_buttons[i],
        },
    }
}

/// The device index of a click handler's button name.
fn button_index(name: &str) -> Option<usize> {
    match name {
        "LeftButton" => Some(0),
        "RightButton" => Some(1),
        "MiddleButton" => Some(2),
        "Button4" => Some(3),
        "Button5" => Some(4),
        _ => None,
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(ModifiedClicks(
        DEFAULTS
            .iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect(),
    ));
    let g = lua.globals();

    // `IsModifiedClick([action])` → 1 or nil. An action's binding, a bare modifier name, or with
    // no argument any modifier at all. A name that is neither answers nil.
    g.set(
        "IsModifiedClick",
        lua.create_function(|lua, action: Option<String>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(action) = action else {
                let (s, c, a) = model.modifiers;
                return Ok(flag(s || c || a));
            };
            let action = action.to_ascii_uppercase();
            let table = lua
                .app_data_ref::<ModifiedClicks>()
                .expect("modified clicks");
            let need = match table.0.iter().find(|(a, _)| *a == action) {
                Some((_, binding)) => parse(binding),
                None => parse(&action).filter(|n| n.button.is_none()),
            };
            Ok(flag(need.is_some_and(|n| met(&model, n))))
        })?,
    )?;

    // `GetModifiedClick(action)` → the action's binding, nil for a name the table does not hold.
    g.set(
        "GetModifiedClick",
        lua.create_function(|lua, action: String| {
            let action = action.to_ascii_uppercase();
            let table = lua
                .app_data_ref::<ModifiedClicks>()
                .expect("modified clicks");
            Ok(table
                .0
                .iter()
                .find(|(a, _)| *a == action)
                .map(|(_, b)| b.clone()))
        })?,
    )?;

    // `SetModifiedClick(action, binding)`: raises on an action the table does not hold and on a
    // string that is not a binding.
    g.set(
        "SetModifiedClick",
        lua.create_function(|lua, (action, binding): (Value, Value)| {
            const USAGE: &str = "Usage: SetModifiedClick(\"action\", \"binding\")";
            let (Value::String(action), Value::String(binding)) = (action, binding) else {
                return Err(mlua::Error::runtime(USAGE));
            };
            let action = action.to_string_lossy().to_ascii_uppercase();
            let binding = binding.to_string_lossy().to_ascii_uppercase();
            if binding != "NONE" && parse(&binding).is_none() {
                return Err(mlua::Error::runtime(format!(
                    "SetModifiedClick: \"{binding}\" is not a modified-click binding"
                )));
            }
            let mut table = lua
                .app_data_mut::<ModifiedClicks>()
                .expect("modified clicks");
            match table.0.iter_mut().find(|(a, _)| *a == action) {
                Some(row) => {
                    row.1 = binding;
                    Ok(())
                }
                None => Err(mlua::Error::runtime(format!(
                    "SetModifiedClick: unknown action \"{action}\""
                ))),
            }
        })?,
    )?;

    g.set(
        "GetNumModifiedClickActions",
        lua.create_function(|lua, ()| {
            let table = lua
                .app_data_ref::<ModifiedClicks>()
                .expect("modified clicks");
            Ok(table.0.len())
        })?,
    )?;

    // `GetModifiedClickAction(index)` → the action name at a 1-based index, nil past the end.
    g.set(
        "GetModifiedClickAction",
        lua.create_function(|lua, index: Option<f64>| {
            let table = lua
                .app_data_ref::<ModifiedClicks>()
                .expect("modified clicks");
            let at = index
                .filter(|i| *i >= 1.0)
                .and_then(|i| table.0.get(i as usize - 1));
            Ok(at.map(|(a, _)| a.clone()))
        })?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{parse, Need};
    use crate::script::UiScript;

    #[test]
    fn a_binding_string_parses_or_is_refused() {
        assert_eq!(
            parse("SHIFT-BUTTON1"),
            Some(Need {
                mods: [true, false, false],
                button: Some(0)
            })
        );
        assert_eq!(
            parse("ALT-CTRL"),
            Some(Need {
                mods: [false, true, true],
                button: None
            })
        );
        for bad in ["NONE", "", "BUTTON6", "BUTTON1-SHIFT", "WOBBLE", "SHIFT-"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_stock_table_is_enumerated_with_its_defaults() {
        let mut s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<u32>("return GetNumModifiedClickActions()")
                .unwrap(),
            18
        );
        assert_eq!(
            s.eval::<String>("return GetModifiedClickAction(1)")
                .unwrap(),
            "SELFCAST"
        );
        assert_eq!(
            s.eval::<String>("return GetModifiedClickAction(18)")
                .unwrap(),
            "TRADESEARCHADD"
        );
        assert!(s
            .eval::<bool>("return GetModifiedClickAction(19) == nil")
            .unwrap());
        assert_eq!(
            s.eval::<String>(r#"return GetModifiedClick("chatlink")"#)
                .unwrap(),
            "SHIFT-BUTTON1"
        );
        assert_eq!(
            s.eval::<String>(r#"return GetModifiedClick("FOCUSCAST")"#)
                .unwrap(),
            "NONE"
        );
        assert!(s
            .eval::<bool>(r#"return GetModifiedClick("NOPE") == nil"#)
            .unwrap());
        assert_eq!(s.take_errors(), Vec::<String>::new());
    }

    #[test]
    fn is_modified_click_reads_the_held_keys_in_the_one_or_nil_shape() {
        let mut s = UiScript::new().unwrap();
        assert!(s.eval::<bool>("return IsModifiedClick() == nil").unwrap());
        assert!(s
            .eval::<bool>(r#"return IsModifiedClick("SPLITSTACK") == nil"#)
            .unwrap());
        s.set_modifiers(true, false, false);
        assert_eq!(s.eval::<i64>("return IsModifiedClick()").unwrap(), 1);
        assert_eq!(
            s.eval::<i64>(r#"return IsModifiedClick("SPLITSTACK")"#)
                .unwrap(),
            1
        );
        assert_eq!(
            s.eval::<i64>(r#"return IsModifiedClick("SHIFT")"#).unwrap(),
            1
        );
        assert_eq!(
            s.eval::<i64>(r#"return IsModifiedClick("lshift")"#)
                .unwrap(),
            1
        );
        assert!(s
            .eval::<bool>(r#"return IsModifiedClick("LCTRL") == nil"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return IsModifiedClick("SELFCAST") == nil"#)
            .unwrap());
        // `NONE` is never held, and a name the table lacks is nil rather than a raise.
        assert!(s
            .eval::<bool>(r#"return IsModifiedClick("FOCUSCAST") == nil"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return IsModifiedClick("NOPE") == nil"#)
            .unwrap());
    }

    #[test]
    fn a_button_binding_reads_the_running_click_then_the_device() {
        let mut s = UiScript::new().unwrap();
        s.set_modifiers(true, false, false);
        // No click running and no button down.
        assert!(s
            .eval::<bool>(r#"return IsModifiedClick("CHATLINK") == nil"#)
            .unwrap());
        s.set_mouse_buttons([true, false, false, false, false]);
        assert_eq!(
            s.eval::<i64>(r#"return IsModifiedClick("CHATLINK")"#)
                .unwrap(),
            1
        );
        // Inside a click handler the handler's own button decides.
        s.run(
            r#"
            seen = {}
            local b = CreateFrame("Button", "ModClickProbe", UIParent)
            b:SetScript("OnClick", function() seen[arg1] = IsModifiedClick("CHATLINK") end)
            b:Click("LeftButton")
            b:Click("RightButton")
        "#,
        )
        .unwrap();
        assert_eq!(s.eval::<i64>("return seen.LeftButton").unwrap(), 1);
        assert!(s.eval::<bool>("return seen.RightButton == nil").unwrap());
        assert_eq!(s.take_errors(), Vec::<String>::new());
    }

    #[test]
    fn set_modified_click_rebinds_and_raises_on_what_it_does_not_know() {
        let mut s = UiScript::new().unwrap();
        s.run(r#"SetModifiedClick("SELFCAST", "ctrl-alt")"#)
            .unwrap();
        assert_eq!(
            s.eval::<String>(r#"return GetModifiedClick("SELFCAST")"#)
                .unwrap(),
            "CTRL-ALT"
        );
        s.set_modifiers(false, true, true);
        assert_eq!(
            s.eval::<i64>(r#"return IsModifiedClick("SELFCAST")"#)
                .unwrap(),
            1
        );
        s.run(r#"SetModifiedClick("SELFCAST", "NONE")"#).unwrap();
        assert!(s
            .eval::<bool>(r#"return IsModifiedClick("SELFCAST") == nil"#)
            .unwrap());
        assert!(!s
            .eval::<bool>(r#"return (pcall(SetModifiedClick, "NOPE", "SHIFT"))"#)
            .unwrap());
        assert!(!s
            .eval::<bool>(r#"return (pcall(SetModifiedClick, "SELFCAST", "WOBBLE"))"#)
            .unwrap());
    }
}

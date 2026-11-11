//! The host half of the macro language (`lua/macros.lua`): the four facts that file cannot read
//! through a global, and the entry points the app drives.
//!
//! The language itself is Lua: `SecureCmdOptionParse`, the commands a macro line may name, the
//! runner behind `RunMacroText` and an action-bar macro, and what a macro's button shows
//! (`#showtooltip`, `#show`, `SetMacroSpell`, `SetMacroItem`, `C_Macro.SetMacroDisplay`). It is
//! loaded here rather than through `lua_half.rs` because it takes a host table and hands back the
//! table [`UiScript`]'s entry points call.
//!
//! Every command ends in a verb another binding already owns, called through its Lua global, so
//! a macro line asks the client for nothing a click or a typed stock command could not. Two
//! commands the specification lists are absent for that reason: `/startattack` and `/stopattack`
//! (and their `StartAttack`/`StopAttack` functions) need an attack request that cannot turn the
//! swing the other way, and the only attack request here is `AttackTarget`'s toggle.
//!
//! A line that uses an item does nothing while a merchant or bank window is open or the repair
//! cursor is up ([`use_blocked`]): the app's drain for a bag-slot use sells, deposits or repairs
//! there, as a right click does, and a macro line means "use".

use mlua::{Function, Lua, MultiValue, Table, Value};

use super::item;
use crate::script::tick::fire_event_into;
use crate::script::{Model, ScriptValue, UiScript};

/// The registry slot holding the table `lua/macros.lua` returns.
const LAYER: &str = "benilla.macro_layer";

/// What a macro's button shows, as the macro language reads the body
/// ([`UiScript::macro_shown`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MacroShown {
    /// The body says nothing the language reads (no directive and no action line), or names a
    /// condition this client does not know: the caller's own reading of the body stands.
    Defer,
    /// The macro's own icon and name, with no spell or item state.
    Own,
    /// An action line names a spell the book does not hold: the button is greyed.
    Unresolved,
    /// The button follows this spell.
    Spell(u32),
    /// The button follows this item.
    Item(u32),
}

/// Whether a bag-slot use would be something other than a use: the app's drain sells the stack
/// at an open merchant, moves it at an open bank, and repairs it under the repair cursor.
fn use_blocked(model: &Model) -> bool {
    model.merchant.is_some() || model.bank.is_some() || model.repair_mode
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let host = lua.create_table()?;

    // fire_line(text): one macro line, as the event the chat edit box runs lines from.
    host.set(
        "fire_line",
        lua.create_function(|lua, line: String| {
            fire_event_into(lua, "EXECUTE_CHAT_LINE", vec![ScriptValue::Str(line)]);
            Ok(())
        })?,
    )?;

    // find_item(text) → kind, a, b, itemID, equippable: `"inv", slot, 0, …` for a worn item,
    // `"bag", bag, slot, …` for a carried one, nothing when `text` names neither.
    host.set(
        "find_item",
        lua.create_function(|lua, text: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(hit) = item::named_item(&model, &text) else {
                return Ok(MultiValue::new());
            };
            let (kind, a, b) = match hit.loc {
                item::ItemLoc::Equipment { slot } => ("inv", slot as i64, 0),
                item::ItemLoc::Bag { bag, slot } => ("bag", bag, i64::from(slot)),
            };
            Ok(MultiValue::from_vec(vec![
                Value::String(lua.create_string(kind)?),
                Value::Integer(a),
                Value::Integer(b),
                Value::Integer(i64::from(hit.item_id)),
                Value::Boolean(hit.equippable),
            ]))
        })?,
    )?;

    host.set(
        "use_blocked",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(use_blocked(&model))
        })?,
    )?;

    // spell_id(name) → the id `CastSpellByName` would cast for that name, nil for a name the
    // book does not hold.
    host.set(
        "spell_id",
        lua.create_function(|lua, name: Value| {
            let Value::String(name) = name else {
                return Ok(None);
            };
            let Ok(name) = name.to_str() else {
                return Ok(None);
            };
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(
                crate::script::resolve_spell_by_name(&model.spellbook, &name)
                    .map(|slot| slot.spell_id),
            )
        })?,
    )?;

    // body(index) → the macro's body, nil for an empty slot.
    host.set(
        "body",
        lua.create_function(|lua, index: usize| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model.macros.get(index).map(|m| m.body.clone()))
        })?,
    )?;

    let layer: Table = lua
        .load(include_str!("lua/macros.lua"))
        .set_name("benilla:classic_api/macros.lua")
        .call(host)?;
    lua.set_named_registry_value(LAYER, layer)
}

fn layer_fn(lua: &Lua, name: &str) -> mlua::Result<Function> {
    lua.named_registry_value::<Table>(LAYER)?.get(name)
}

impl UiScript {
    /// Register the macro commands with `SlashCmdList`. For the app to call once FrameXML has
    /// loaded, since the stock `ChatFrame.lua` assigns that table afresh; a VM with no such
    /// table is left alone.
    pub fn install_macro_commands(&self) -> Result<(), String> {
        layer_fn(&self.lua, "install_commands")
            .and_then(|f| f.call::<()>(()))
            .map_err(|e| e.to_string())
    }

    /// Run the macro at `index` line by line, as the chat edit box runs a typed line; `false`
    /// when there is no such macro or no line of it runs. `button` is what
    /// `GetRunningMacroButton` answers (a key binding's `"LeftButton"`, `None` for an action
    /// button), `mouse` the mouse button behind an action-button press, which a `[button:…]`
    /// condition reads.
    pub fn run_macro(&mut self, index: u32, button: Option<&str>, mouse: Option<&str>) -> bool {
        let Some(body) = self
            .model_mut()
            .macros
            .get(index as usize)
            .map(|m| m.body.clone())
        else {
            return false;
        };
        let ran =
            layer_fn(&self.lua, "run").and_then(|f| f.call::<bool>((index, body, button, mouse)));
        match ran {
            Ok(ran) => ran,
            Err(e) => {
                self.push_error(e);
                false
            }
        }
    }

    /// What the macro at `index` shows on its button, [`MacroShown::Defer`] for an empty slot.
    pub fn macro_shown(&mut self, index: u32) -> MacroShown {
        let Some(body) = self
            .model_mut()
            .macros
            .get(index as usize)
            .map(|m| m.body.clone())
        else {
            return MacroShown::Defer;
        };
        let answer = layer_fn(&self.lua, "shown")
            .and_then(|f| f.call::<(Option<String>, Option<u32>)>((index, body)));
        match answer {
            Ok((Some(kind), id)) => match (kind.as_str(), id) {
                ("spell", Some(id)) => MacroShown::Spell(id),
                ("item", Some(id)) => MacroShown::Item(id),
                ("unresolved", _) => MacroShown::Unresolved,
                _ => MacroShown::Own,
            },
            Ok((None, _)) => MacroShown::Defer,
            Err(e) => {
                self.push_error(e);
                MacroShown::Defer
            }
        }
    }

    /// Whether a script changed what some macro shows since the last call (`SetMacroSpell`,
    /// `SetMacroItem`, `C_Macro.SetMacroDisplay`, a cast sequence moving a step).
    pub fn take_macro_display_dirty(&mut self) -> bool {
        let Ok(layer) = self.lua.named_registry_value::<Table>(LAYER) else {
            return false;
        };
        let dirty = layer.get::<bool>("dirty").unwrap_or(false);
        if dirty {
            // A failed write only costs a repeated evaluation.
            let _ = layer.set("dirty", false);
        }
        dirty
    }

    /// Push each macro's shown item id by 1-based index, the item twin of
    /// [`Self::set_macro_bound_spells`]; `GetMacroItem` reads it.
    pub fn set_macro_bound_items(&mut self, bound: std::collections::HashMap<u32, u32>) {
        self.model_mut().macro_bound_items = bound;
    }
}

#[cfg(test)]
mod tests;

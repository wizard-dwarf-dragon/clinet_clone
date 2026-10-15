//! ClassicAPI's `Input` namespace: the left/right modifier split and `IsModifierKeyDown`.
//!
//! **The engine tracks no left/right split.** `Model::modifiers` is one `(shift, ctrl, alt)` triple,
//! fed per frame by `UiScript::set_modifiers` and read by the stock `IsShiftKeyDown`/
//! `IsControlKeyDown`/`IsAltKeyDown` (`script/object.rs`) — 1.12 itself exposes no sided getter, so
//! there is no sided state to expose. Each `Left`/`Right` pair therefore answers the combined
//! state, which is what ClassicAPI itself does on a client that cannot tell the two apart: a
//! caller asking "is left shift down" gets "is shift down", never a fabricated `false` for the
//! half the engine does not model.
//!
//! Not built, for want of state rather than by choice:
//! - `IsMouseButtonDown([button])`: the only mouse-press state here is `Model::mouse_down_on`, a
//!   button-to-frame map the pointer layer fills *only* for a press that landed on a frame and
//!   clears otherwise (`script/pointer.rs`). A press on the world would read as not-down, so
//!   answering from it would be wrong more often than right.
//! - `GetMouseButtonClicked()`: wants the button that triggered the handler currently running.
//!   Handler dispatch (`script/event.rs`) passes the button to `OnClick` as an argument and keeps
//!   no ambient "current event's button", which this getter would read.

use mlua::Lua;

use crate::script::binding_abi::flag;
use crate::script::Model;

/// Which of the `(shift, ctrl, alt)` triple a name reads.
fn held(lua: &Lua, pick: usize) -> mlua::Value {
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    let m = [model.modifiers.0, model.modifiers.1, model.modifiers.2];
    flag(m[pick])
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    // Both sides of each pair read the same bit; see this file's header for why.
    for (name, pick) in [
        ("IsLeftShiftKeyDown", 0usize),
        ("IsRightShiftKeyDown", 0),
        ("IsLeftControlKeyDown", 1),
        ("IsRightControlKeyDown", 1),
        ("IsLeftAltKeyDown", 2),
        ("IsRightAltKeyDown", 2),
    ] {
        g.set(
            name,
            lua.create_function(move |lua, ()| Ok(held(lua, pick)))?,
        )?;
    }

    // Any of the three. Answered in the 1.12 `1`/nil shape its siblings use, not a boolean.
    g.set(
        "IsModifierKeyDown",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let (s, c, a) = model.modifiers;
            Ok(flag(s || c || a))
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    #[test]
    fn each_side_reads_the_combined_bit_the_engine_actually_tracks() {
        let mut s = UiScript::new().unwrap();

        assert_eq!(
            s.eval::<Option<i64>>("return IsLeftShiftKeyDown()")
                .unwrap(),
            None,
            "nothing held: nil, the 1.12 predicate shape"
        );
        assert_eq!(
            s.eval::<Option<i64>>("return IsModifierKeyDown()").unwrap(),
            None
        );

        s.set_modifiers(true, false, false);
        // Both sides answer, because the engine models one shift, not two.
        assert_eq!(s.eval::<i64>("return IsLeftShiftKeyDown()").unwrap(), 1);
        assert_eq!(s.eval::<i64>("return IsRightShiftKeyDown()").unwrap(), 1);
        assert_eq!(s.eval::<i64>("return IsModifierKeyDown()").unwrap(), 1);
        assert_eq!(
            s.eval::<Option<i64>>("return IsLeftControlKeyDown()")
                .unwrap(),
            None,
            "a different modifier is untouched"
        );

        s.set_modifiers(false, false, true);
        assert_eq!(s.eval::<i64>("return IsLeftAltKeyDown()").unwrap(), 1);
        assert_eq!(s.eval::<i64>("return IsRightAltKeyDown()").unwrap(), 1);
        assert_eq!(s.eval::<i64>("return IsModifierKeyDown()").unwrap(), 1);

        // Agrees with the stock sideless getters it shares state with.
        assert_eq!(
            s.eval::<i64>("return IsAltKeyDown()").unwrap(),
            s.eval::<i64>("return IsLeftAltKeyDown()").unwrap()
        );
    }
}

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
//! **`IsMouseButtonDown([button])` is now built, and the old reason for leaving it out is why it
//! needed a feed first.** That reason stands: `Model::mouse_down_on` is a button-to-frame map the
//! pointer layer fills *only* for a press that landed on a frame, so a press on the world reads as
//! not-down there and answering from it would be wrong more often than right — and wrong for the
//! very caller that wanted it, since `Cinematic/Camera.lua:612` asks in order to spot a right-drag
//! **on the world**. So the verb reads `Model::mouse_buttons` instead, the host's own button state
//! pushed per frame beside the modifiers (`ui_script/input.rs`), which is the device rather than
//! the UI.
//!
//! `GetMouseButtonClicked()` reads `Model::click_stack`, which the click dispatch
//! (`script/button.rs`'s `with_click`) pushes around each of the six handlers that have a button
//! behind them.

use mlua::Lua;

use crate::script::binding_abi::flag;
use crate::script::Model;

/// The index into [`Model::mouse_buttons`] a button name reads, or `None` for a name no device
/// has. Both spellings: `LeftButton` is what this client's own click path passes a handler, and
/// `Button1`..`Button5` is the numbered form later clients accept.
fn button_index(name: &str) -> Option<usize> {
    match name {
        "LeftButton" | "Button1" => Some(0),
        "RightButton" | "Button2" => Some(1),
        "MiddleButton" | "Button3" => Some(2),
        "Button4" => Some(3),
        "Button5" => Some(4),
        _ => None,
    }
}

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

    // `IsMouseButtonDown([button])`: the device's own state, `Model::mouse_buttons`. With no
    // argument, any button, as upstream's does. The `1`/nil shape its siblings use.
    //
    // A name no device has answers nil rather than raising: an addon probing `"Button6"` on a
    // three-button mouse is asking a fair question and the answer is "not down".
    g.set(
        "IsMouseButtonDown",
        lua.create_function(|lua, name: Option<String>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let down = match name.as_deref() {
                None => model.mouse_buttons.iter().any(|b| *b),
                Some(n) => button_index(n).is_some_and(|i| model.mouse_buttons[i]),
            };
            Ok(flag(down))
        })?,
    )?;

    // `GetMouseButtonClicked()` → the button behind the click handler running right now, nil
    // outside one. A helper the handler calls reads it too, which is the point: `arg1` is not in
    // scope there.
    g.set(
        "GetMouseButtonClicked",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model.click_stack.last().copied())
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// The button is ambient only while one of the six click handlers runs, a nested `Click()`
    /// shadows the outer one until it ends, and a name no device has reads `"UNKNOWN"`.
    #[test]
    fn get_mouse_button_clicked_follows_the_running_click_handler() {
        let s = UiScript::new().unwrap();
        assert_eq!(s.arity("GetMouseButtonClicked()").unwrap(), 1);
        assert!(s
            .eval::<bool>("return GetMouseButtonClicked() == nil")
            .unwrap());
        s.run(
            r#"
            seen = {}
            local function helper() return GetMouseButtonClicked() end
            inner = CreateFrame("Button", "ClickProbeInner", UIParent)
            inner:SetScript("OnClick", function() table.insert(seen, "inner:" .. helper()) end)
            outer = CreateFrame("Button", "ClickProbeOuter", UIParent)
            outer:SetScript("PreClick", function() table.insert(seen, "pre:" .. helper()) end)
            outer:SetScript("OnClick", function()
                table.insert(seen, "on:" .. helper())
                inner:Click("Wheel")
                table.insert(seen, "back:" .. helper())
            end)
            outer:SetScript("PostClick", function() table.insert(seen, "post:" .. helper()) end)
            outer:Click("RightButton")
            inner:Click()
            "#,
        )
        .unwrap();
        assert_eq!(
            s.eval::<String>(r#"return table.concat(seen, " ")"#)
                .unwrap(),
            "pre:RightButton on:RightButton inner:UNKNOWN back:RightButton post:RightButton \
             inner:LeftButton"
        );
        assert!(
            s.eval::<bool>("return GetMouseButtonClicked() == nil")
                .unwrap(),
            "nothing is left behind once the handlers end"
        );
    }

    /// The device's buttons, not the UI's presses: a right-drag begun on the world is what
    /// `Cinematic/Camera.lua:612` asks about, and `Model::mouse_down_on` — the map the pointer
    /// layer fills only for a press that landed on a frame — cannot see it. Nothing here touches
    /// a frame at all.
    #[test]
    fn is_mouse_button_down_reads_the_device_and_takes_both_spellings() {
        let mut s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>(r#"return IsMouseButtonDown("RightButton") == nil"#)
            .unwrap());
        assert!(
            s.eval::<bool>("return IsMouseButtonDown() == nil").unwrap(),
            "no argument is any button, and none is down"
        );

        // Right and Button5 held, nothing else.
        s.set_mouse_buttons([false, true, false, false, true]);
        assert_eq!(
            s.eval::<u32>(r#"return IsMouseButtonDown("RightButton")"#)
                .unwrap(),
            1
        );
        assert_eq!(
            s.eval::<u32>(r#"return IsMouseButtonDown("Button2")"#)
                .unwrap(),
            1,
            "the numbered spelling reads the same button"
        );
        assert_eq!(
            s.eval::<u32>(r#"return IsMouseButtonDown("Button5")"#)
                .unwrap(),
            1
        );
        assert!(s
            .eval::<bool>(r#"return IsMouseButtonDown("LeftButton") == nil"#)
            .unwrap());
        assert_eq!(
            s.eval::<u32>("return IsMouseButtonDown()").unwrap(),
            1,
            "no argument is any button"
        );
        // A button no device has is not down, rather than a raise.
        assert!(s
            .eval::<bool>(r#"return IsMouseButtonDown("Button9") == nil"#)
            .unwrap());
    }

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

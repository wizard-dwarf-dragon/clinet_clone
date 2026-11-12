//! ClassicAPI's chat additions that are not sends: the chat event in progress
//! (`GetCurrentChatEvent`, `GetCurrentChatGUID`), a local system line (`SendSystemMessage`) and
//! the focused edit box (`GetCurrentKeyBoardFocus`).

use mlua::{Lua, MultiValue, Value};

use crate::script::{Model, ScriptValue};

/// The innermost chat event being dispatched: its name and the arguments it was fired with.
fn current(lua: &Lua) -> Option<(String, Vec<ScriptValue>)> {
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    model.chat_events.last().cloned()
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    // GetCurrentChatEvent() -> event, arg1 .. arg12 while a `CHAT_MSG_*` handler runs, nothing
    // outside one. The values are the ones the event was fired with, so a hook that overwrote the
    // `arg` globals does not change them. Always thirteen values: an argument the event does not
    // carry is nil in its place.
    g.set(
        "GetCurrentChatEvent",
        lua.create_function(|lua, ()| {
            let Some((event, args)) = current(lua) else {
                return Ok(MultiValue::new());
            };
            let mut out = Vec::with_capacity(13);
            out.push(Value::String(lua.create_string(&event)?));
            for arg in args.into_iter().take(12) {
                out.push(arg.into_lua(lua)?);
            }
            out.resize(13, Value::Nil);
            Ok(MultiValue::from_vec(out))
        })?,
    )?;

    // GetCurrentChatGUID(): the event's `arg12`, nil where that is absent or empty.
    g.set(
        "GetCurrentChatGUID",
        lua.create_function(|lua, ()| {
            Ok(
                match current(lua).and_then(|(_, args)| args.into_iter().nth(11)) {
                    Some(ScriptValue::Str(guid)) if !guid.is_empty() => Some(guid),
                    _ => None,
                },
            )
        })?,
    )?;

    // SendSystemMessage(message): `CHAT_MSG_SYSTEM` with the text as `arg1`, queued for the next
    // dispatch like every event a binding raises. Nothing reaches the server. The other nine
    // arguments are the empty ones a system line from the game carries. The line shows no inline
    // art: a `|T` or `|A` escape in it reads as text.
    g.set(
        "SendSystemMessage",
        lua.create_function(|lua, message: Value| {
            let text = match &message {
                Value::String(_) | Value::Integer(_) | Value::Number(_) => lua
                    .coerce_string(message)?
                    .map(|s| s.to_string_lossy())
                    .unwrap_or_default(),
                _ => {
                    return Err(mlua::Error::RuntimeError(
                        "Usage: SendSystemMessage(\"message\")".into(),
                    ))
                }
            };
            let empty = || ScriptValue::Str(String::new());
            lua.app_data_mut::<Model>()
                .expect("model app_data")
                .pending_events
                .push((
                    "CHAT_MSG_SYSTEM".into(),
                    vec![
                        ScriptValue::Str(crate::markup::defuse_icons(&text).into_owned()),
                        empty(),
                        empty(),
                        empty(),
                        empty(),
                        empty(),
                        ScriptValue::Int(0),
                        ScriptValue::Int(0),
                        empty(),
                        ScriptValue::Int(0),
                    ],
                ));
            Ok(())
        })?,
    )?;

    // GetCurrentKeyBoardFocus(): the edit box holding keyboard focus, as the object every other
    // verb hands out for it, or nil.
    g.set(
        "GetCurrentKeyBoardFocus",
        lua.create_function(|lua, ()| {
            let id = {
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                model
                    .focused_editbox
                    .filter(|&h| model.arena.frame(h).is_some())
                    .map(|h| model.frame_id(h))
            };
            match id {
                Some(id) => Ok(Value::Table(crate::script::object::frame_wrapper(lua, id)?)),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::{ScriptValue, UiScript};

    fn listener(s: &mut UiScript, events: &str, body: &str) {
        s.run(&format!(
            r#"local f = CreateFrame("Frame")
            for e in string.gfind("{events}", "[%w_]+") do f:RegisterEvent(e) end
            f:SetScript("OnEvent", function() {body} end)"#
        ))
        .unwrap();
    }

    #[test]
    fn the_current_chat_event_is_the_fired_values_and_nothing_outside_one() {
        let mut s = UiScript::new().unwrap();
        assert_eq!(s.arity("GetCurrentChatEvent()").unwrap(), 0);
        assert_eq!(
            s.eval::<Option<String>>("return GetCurrentChatGUID()")
                .unwrap(),
            None
        );
        // The handler tramples the globals first, as a hook ahead of it would.
        listener(
            &mut s,
            "CHAT_MSG_SAY",
            r##"arg1 = "trampled"
            local name, text, sender = GetCurrentChatEvent()
            SEEN = name .. "|" .. text .. "|" .. sender .. "|" .. select("#", GetCurrentChatEvent())
            GUID = GetCurrentChatGUID()"##,
        );
        let mut args = vec![
            ScriptValue::Str("hello".into()),
            ScriptValue::Str("Galas".into()),
        ];
        args.resize(11, ScriptValue::Int(0));
        args.push(ScriptValue::Str("0x000000000000ABCD".into()));
        s.fire_event("CHAT_MSG_SAY", args);
        assert_eq!(s.take_errors(), Vec::<String>::new());
        assert_eq!(
            s.eval::<String>("return SEEN").unwrap(),
            "CHAT_MSG_SAY|hello|Galas|13"
        );
        assert_eq!(
            s.eval::<String>("return GUID").unwrap(),
            "0x000000000000ABCD"
        );
        assert_eq!(s.arity("GetCurrentChatEvent()").unwrap(), 0);
    }

    #[test]
    fn a_non_chat_event_is_not_a_chat_event() {
        let mut s = UiScript::new().unwrap();
        listener(
            &mut s,
            "PLAYER_ENTERING_WORLD",
            r##"COUNT = select("#", GetCurrentChatEvent())"##,
        );
        s.fire_event("PLAYER_ENTERING_WORLD", Vec::new());
        assert_eq!(s.eval::<i64>("return COUNT").unwrap(), 0);
    }

    #[test]
    fn a_system_message_fires_the_system_chat_event_with_the_text() {
        let mut s = UiScript::new().unwrap();
        listener(&mut s, "CHAT_MSG_SYSTEM", "GOT = arg1");
        s.run(r#"SendSystemMessage("Raid check complete.")"#)
            .unwrap();
        s.tick(0.0);
        assert_eq!(s.take_errors(), Vec::<String>::new());
        assert_eq!(
            s.eval::<String>("return GOT").unwrap(),
            "Raid check complete."
        );
        s.run("SendSystemMessage(42)").unwrap();
        s.tick(0.0);
        assert_eq!(s.eval::<String>("return GOT").unwrap(), "42");
        assert!(s
            .eval::<String>("local ok, e = pcall(SendSystemMessage, {}) return tostring(e)")
            .unwrap()
            .contains(r#"Usage: SendSystemMessage("message")"#));
    }

    /// The spec's rule for the line: a `|T` or `|A` escape shows as text, so the chat frame
    /// receives it with its pipe escaped.
    #[test]
    fn a_system_message_shows_an_icon_escape_as_text() {
        let mut s = UiScript::new().unwrap();
        listener(&mut s, "CHAT_MSG_SYSTEM", "GOT = arg1");
        s.run(r#"SendSystemMessage("Cost: 5|TInterface\\Icons\\Coin:0|t and |A:Repair:0:0|a")"#)
            .unwrap();
        s.tick(0.0);
        assert_eq!(
            s.eval::<String>("return GOT").unwrap(),
            "Cost: 5||TInterface\\Icons\\Coin:0|t and ||A:Repair:0:0|a"
        );
    }

    #[test]
    fn keyboard_focus_is_the_focused_edit_box_or_nil() {
        let s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>("return GetCurrentKeyBoardFocus() == nil")
            .unwrap());
        s.run(
            r#"BOX = CreateFrame("EditBox", "FocusProbeBox", UIParent)
            BOX:SetWidth(100) BOX:SetHeight(20) BOX:SetPoint("CENTER", 0, 0)
            BOX:Show() BOX:SetFocus()"#,
        )
        .unwrap();
        assert!(s
            .eval::<bool>("return GetCurrentKeyBoardFocus() == BOX")
            .unwrap());
        s.run("BOX:ClearFocus()").unwrap();
        assert!(s
            .eval::<bool>("return GetCurrentKeyBoardFocus() == nil")
            .unwrap());
    }
}

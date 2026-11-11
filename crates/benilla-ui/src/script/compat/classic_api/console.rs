//! ClassicAPI's `Console` group: the functions that write to, describe and enumerate the developer
//! console. (`ConsoleExec` is stock 1.12 and lives in `chat_misc.rs`.)
//!
//! **There is no console screen here.** The reference draws a drop-down overlay; this client runs
//! console lines from `/console` and prints their answers as system chat lines. So the functions
//! that describe the overlay give the answers of a client started without `-console`:
//! `ConsoleIsActive` is false and `SetConsoleKey` has no key to move. The functions that *write*
//! (`ConsoleAddMessage`, `ConsoleEcho`, `ConsolePrintAllMatchingCommands`) append to a bounded
//! line buffer the host drains into the session log. They do not print to chat: an addon writes
//! to the console precisely because the player does not see it during play.
//!
//! `ConsoleGetAllCommands` lists the VM's CVar mirror and the host's command registry, which the
//! host feeds through [`UiScript::set_console_commands`]. Neither side carries a category, so
//! every row reports `Enum.ConsoleCategory.Default`; CVar rows carry no help text.

use mlua::{Lua, MultiValue, Value};

use super::enums::{
    CONSOLE_CATEGORY_DEFAULT, CONSOLE_COMMAND_TYPE_COMMAND, CONSOLE_COMMAND_TYPE_CVAR,
};
use crate::script::model::Model;
use crate::script::UiScript;

/// How many undrained lines the buffer keeps. A script that writes faster than the host drains
/// loses its oldest lines, never memory.
const OUTPUT_CAP: usize = 512;

/// The longest "shorter string" `CalculateStringEditDistance` measures; at or past it the answer
/// is nil.
const EDIT_DISTANCE_CAP: usize = 256;

/// The console's text height as a fraction of the screen height: the reference's default, which
/// nothing in this client can change.
const FONT_HEIGHT: f64 = 0.02;

/// The nine line colours as `[r, g, b, a]`, indexed by colour type: white for 0, 1, 5 and 6, grey
/// 2, red 3, yellow 4, half-transparent white 7, and the translucent black 8.
const COLORS: [[f64; 4]; 9] = [
    [1.0, 1.0, 1.0, 1.0],
    [1.0, 1.0, 1.0, 1.0],
    [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0],
    [1.0, 0.0, 0.0, 1.0],
    [1.0, 1.0, 0.0, 1.0],
    [1.0, 1.0, 1.0, 1.0],
    [1.0, 1.0, 1.0, 1.0],
    [1.0, 1.0, 1.0, 128.0 / 255.0],
    [0.0, 0.0, 0.0, 192.0 / 255.0],
];

impl UiScript {
    /// The host console's registered commands as `(name, help)`, for `ConsoleGetAllCommands` and
    /// `ConsolePrintAllMatchingCommands`.
    pub fn set_console_commands(&mut self, commands: Vec<(String, String)>) {
        self.model_mut().console_commands = commands;
    }

    /// The lines scripts wrote to the console since the last call, oldest first.
    pub fn take_console_output(&mut self) -> Vec<String> {
        self.model_mut().console_output.drain(..).collect()
    }
}

/// Append one line to the console buffer, dropping the oldest at the cap.
fn write_line(model: &mut Model, line: String) {
    if model.console_output.len() >= OUTPUT_CAP {
        model.console_output.pop_front();
    }
    model.console_output.push_back(line);
}

/// A string or number argument as bytes, in Lua's own spelling of a number; `None` for any other
/// type.
fn text_bytes(lua: &Lua, value: Value) -> mlua::Result<Option<Vec<u8>>> {
    Ok(match value {
        Value::String(_) | Value::Integer(_) | Value::Number(_) => {
            lua.coerce_string(value)?.map(|s| s.as_bytes().to_vec())
        }
        _ => None,
    })
}

/// Levenshtein distance over bytes, in one rolling row sized by the shorter string.
fn edit_distance(a: &[u8], b: &[u8]) -> usize {
    let (long, short) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    let mut row: Vec<usize> = (0..=short.len()).collect();
    for (i, lc) in long.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, sc) in short.iter().enumerate() {
            let substitute = diagonal + usize::from(lc != sc);
            diagonal = row[j + 1];
            row[j + 1] = substitute.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[short.len()]
}

/// Every command and CVar as `(name, help, command type)`, commands first, each half in
/// case-insensitive name order.
fn listing(model: &Model) -> Vec<(String, String, i64)> {
    let mut commands: Vec<_> = model
        .console_commands
        .iter()
        .map(|(name, help)| (name.clone(), help.clone(), CONSOLE_COMMAND_TYPE_COMMAND))
        .collect();
    commands.sort_by_key(|(name, _, _)| name.to_ascii_lowercase());
    let mut cvars: Vec<_> = model
        .cvars
        .values()
        .map(|slot| (slot.name.clone(), String::new(), CONSOLE_COMMAND_TYPE_CVAR))
        .collect();
    cvars.sort_by_key(|(name, _, _)| name.to_ascii_lowercase());
    commands.extend(cvars);
    commands
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    g.set(
        "ConsoleAddMessage",
        lua.create_function(|lua, message: Value| {
            let Value::String(message) = message else {
                return Err(mlua::Error::runtime(
                    "Usage: ConsoleAddMessage(\"message\")",
                ));
            };
            let text = message.to_string_lossy();
            if !text.is_empty() {
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                write_line(&mut model, text);
            }
            Ok(())
        })?,
    )?;
    // The colour type picks the overlay's line colour, and there is no overlay to colour: the
    // line is kept as text.
    g.set(
        "ConsoleEcho",
        lua.create_function(|lua, (message, _color): (Value, Value)| {
            let Some(bytes) = text_bytes(lua, message)? else {
                return Ok(());
            };
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            write_line(&mut model, String::from_utf8_lossy(&bytes).into_owned());
            Ok(())
        })?,
    )?;
    g.set(
        "ConsolePrintAllMatchingCommands",
        lua.create_function(|lua, prefix: Value| {
            let Some(prefix) = text_bytes(lua, prefix)?.filter(|p| !p.is_empty()) else {
                return Ok(());
            };
            let prefix = String::from_utf8_lossy(&prefix).to_ascii_lowercase();
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            for (name, _, _) in listing(&model) {
                if name.to_ascii_lowercase().starts_with(&prefix) {
                    write_line(&mut model, name);
                }
            }
            Ok(())
        })?,
    )?;
    g.set("ConsoleIsActive", lua.create_function(|_, ()| Ok(false))?)?;
    g.set(
        "ConsoleGetColorFromType",
        lua.create_function(|_, color: Value| {
            let index = match color {
                Value::Integer(i) => Some(i as f64),
                Value::Number(n) => Some(n.floor()),
                _ => None,
            };
            let row = index
                .filter(|i| (0.0..COLORS.len() as f64).contains(i))
                .map(|i| COLORS[i as usize]);
            Ok(match row {
                Some(rgba) => MultiValue::from_iter(rgba.map(Value::Number)),
                None => MultiValue::from_iter([Value::Nil]),
            })
        })?,
    )?;
    g.set(
        "ConsoleGetFontHeight",
        lua.create_function(|_, ()| Ok(FONT_HEIGHT))?,
    )?;
    g.set(
        "SetConsoleKey",
        lua.create_function(|_, _key: Value| Ok(()))?,
    )?;
    g.set(
        "CalculateStringEditDistance",
        lua.create_function(|lua, (a, b): (Value, Value)| {
            let (Some(a), Some(b)) = (text_bytes(lua, a)?, text_bytes(lua, b)?) else {
                return Ok(None);
            };
            if a.len().min(b.len()) >= EDIT_DISTANCE_CAP {
                return Ok(None);
            }
            Ok(Some(edit_distance(&a, &b)))
        })?,
    )?;
    // Built on each call, so a CVar an addon registered a moment ago is in the next answer.
    g.set(
        "ConsoleGetAllCommands",
        lua.create_function(|lua, ()| {
            let rows = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                listing(&model)
            };
            let out = lua.create_table_with_capacity(rows.len(), 0)?;
            for (i, (name, help, kind)) in rows.into_iter().enumerate() {
                let row = lua.create_table_with_capacity(0, 6)?;
                row.set("command", name)?;
                row.set("help", help)?;
                row.set("category", CONSOLE_CATEGORY_DEFAULT)?;
                row.set("commandType", kind)?;
                row.set("scriptContents", "")?;
                row.set("scriptParameters", "")?;
                out.raw_set(i + 1, row)?;
            }
            Ok(out)
        })?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::raised;
    use super::*;

    #[test]
    fn the_writers_append_lines_for_the_host_and_never_grow_past_the_cap() {
        let mut s = UiScript::new().unwrap();
        s.run(
            r#"ConsoleAddMessage("first") ConsoleAddMessage("")
               ConsoleEcho("second") ConsoleEcho("third", 3) ConsoleEcho(4) ConsoleEcho(nil)"#,
        )
        .unwrap();
        assert_eq!(s.take_console_output(), ["first", "second", "third", "4"]);
        assert!(s.take_console_output().is_empty());
        assert_eq!(
            raised(&s, "ConsoleAddMessage(5)"),
            "Usage: ConsoleAddMessage(\"message\")"
        );

        s.run(&format!(
            "for i = 1, {} do ConsoleAddMessage('line ' .. i) end",
            OUTPUT_CAP + 3
        ))
        .unwrap();
        let kept = s.take_console_output();
        assert_eq!(kept.len(), OUTPUT_CAP);
        assert_eq!(kept[0], "line 4", "the oldest lines are the ones dropped");
    }

    #[test]
    fn the_overlay_questions_answer_for_a_client_without_one() {
        let s = UiScript::new().unwrap();
        assert!(!s.eval::<bool>("return ConsoleIsActive()").unwrap());
        assert_eq!(
            s.eval::<i64>("return select('#', SetConsoleKey(96))")
                .unwrap(),
            0
        );
        assert_eq!(
            s.eval::<f64>("return ConsoleGetFontHeight()").unwrap(),
            0.02
        );
        assert_eq!(
            s.eval::<Vec<f64>>("return { ConsoleGetColorFromType(3) }")
                .unwrap(),
            [1.0, 0.0, 0.0, 1.0]
        );
        assert_eq!(
            s.eval::<Vec<f64>>("return { ConsoleGetColorFromType(8) }")
                .unwrap(),
            [0.0, 0.0, 0.0, 192.0 / 255.0]
        );
        assert!(s
            .eval::<bool>(
                "return ConsoleGetColorFromType(9) == nil and ConsoleGetColorFromType(-1) == nil
                    and ConsoleGetColorFromType('x') == nil
                    and select('#', ConsoleGetColorFromType(9)) == 1"
            )
            .unwrap());
    }

    #[test]
    fn edit_distance_counts_byte_edits_and_gives_up_on_two_long_strings() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<Vec<i64>>(
                r#"local d = CalculateStringEditDistance
                   return { d("kitten", "sitting"), d("help", "hepl"), d("", "abc"), d("abc", ""),
                            d("abc", "abc"), d("flaw", "lawn"), d(12, "13"),
                            d("sunday", "saturday"), d("", string.rep("a", 400)),
                            d(string.rep("a", 255), string.rep("a", 300)) }"#
            )
            .unwrap(),
            [3, 2, 3, 3, 0, 2, 1, 3, 400, 45]
        );
        assert!(s
            .eval::<bool>(
                r#"local d = CalculateStringEditDistance
                   return d(nil, "a") == nil and d("a", {}) == nil
                      and d(string.rep("a", 256), string.rep("b", 300)) == nil"#
            )
            .unwrap());
    }

    #[test]
    fn the_listing_is_live_and_holds_commands_and_cvars() {
        let mut s = UiScript::new().unwrap();
        s.register_cvars([("farclip", "777")]);
        s.set_console_commands(vec![
            ("set".into(), "Set the value of a CVar.".into()),
            ("help".into(), "List the console commands.".into()),
        ]);
        s.run(
            r#"function Find(name)
                 for _, row in ipairs(ConsoleGetAllCommands()) do
                   if row.command == name then return row end
                 end
               end"#,
        )
        .unwrap();
        assert!(s
            .eval::<bool>(
                r#"local c, v = Find("help"), Find("farclip")
                   return c.commandType == Enum.ConsoleCommandType.Command
                      and c.help == "List the console commands."
                      and c.category == Enum.ConsoleCategory.Default
                      and c.scriptContents == "" and c.scriptParameters == ""
                      and v.commandType == Enum.ConsoleCommandType.Cvar and v.help == ""
                      and Find("lateRow") == nil"#
            )
            .unwrap());
        s.run(r#"RegisterCVar("lateRow", "1")"#).unwrap();
        assert!(s.eval::<bool>(r#"return Find("lateRow") ~= nil"#).unwrap());

        s.run(r#"ConsolePrintAllMatchingCommands("") ConsolePrintAllMatchingCommands("zzz")"#)
            .unwrap();
        assert!(s.take_console_output().is_empty());
        s.run(r#"ConsolePrintAllMatchingCommands("SE") ConsolePrintAllMatchingCommands("FARC")"#)
            .unwrap();
        assert_eq!(s.take_console_output(), ["set", "farclip"]);
    }
}

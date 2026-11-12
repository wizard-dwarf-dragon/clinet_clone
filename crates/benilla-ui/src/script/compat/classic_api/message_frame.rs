//! ClassicAPI's additions to `ScrollingMessageFrame`: reading a message back
//! (`GetMessageInfo`), adding one behind the rest (`BackFillMessage`), removing by a test
//! (`RemoveMessagesByPredicate`), and the scroll position as a number (`SetScrollOffset`,
//! `GetScrollOffset`, `GetMaxScrollRange`, `ScrollByAmount`, `GetNumLinesDisplayed`).
//!
//! The lines are the stock ring (`widget/kinds/messageframe.rs`); nothing here keeps a second
//! copy. What the ring cannot hold is the values `AddMessage` was handed after its colour: those
//! are Lua's, so they sit in a registry table keyed by frame and by a number the line carries
//! ([`MessageLine::extras`](crate::widget::MessageLine)). A message whose only extra is the
//! numeric id — every line stock `ChatFrame.lua` prints — stores nothing there and answers its id
//! off the ring, so the chat path pays one argument count per `AddMessage` and no more.
//!
//! **Not built:** `SetInsertMode`/`GetInsertMode` and `AddOnDisplayRefreshedCallback`. The draw's
//! band walk has one direction, newest at the bottom, so a stored mode would read back a layout
//! that is not on screen; and nothing here knows when the display was refreshed apart from the
//! draw itself. `GetNumLinesDisplayed` is 1.12's own name and is answered here because the count
//! is the one the scroll entries already page by.

use mlua::{Function, Lua, MultiValue, ObjectLike, Table, Value};

use crate::script::messageframe::{
    is_number, message_text, num_f32, scroll, with_smf, REG_SCROLLINGMESSAGEFRAME_METHODS,
};
use crate::script::model::Model;
use crate::script::object::frame_handle_of;
use crate::script::UiScript;

/// Registry key of the extras store: a weak-keyed table from a frame's wrapper to that frame's
/// `{ [key] = { n = count, ... } }`, with the last key handed out at index 0.
const REG_EXTRAS: &str = "__benilla_smf_extras";

fn receiver(v: Option<Value>) -> mlua::Result<Table> {
    match v {
        Some(Value::Table(t)) => Ok(t),
        _ => Err(mlua::Error::runtime(
            "Attempt to find 'this' in non-table object (used '.' instead of ':' ?)",
        )),
    }
}

fn usage(this: &Table, signature: &str) -> mlua::Error {
    let name = this
        .call_method::<Option<String>>("GetName", ())
        .ok()
        .flatten()
        .unwrap_or_else(|| "<unnamed>".to_string());
    mlua::Error::runtime(format!("Usage: {name}:{signature}"))
}

fn number(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Integer(i)) => Some(*i as f64),
        Some(Value::Number(n)) => Some(*n),
        _ => None,
    }
}

/// The colour and id of an `AddMessage`-shaped argument list (`text, r, g, b, id, ...` after the
/// receiver), under the stock rules: white without three numbers, and the id read from where
/// `r` would be when they are missing.
fn color_and_id(rest: &[Value]) -> ([f32; 3], u32) {
    let at = |i: usize| rest.get(i).cloned().unwrap_or(Value::Nil);
    let (r, g, b) = (at(1), at(2), at(3));
    let has_rgb = is_number(&r) && is_number(&g) && is_number(&b);
    let id = match if has_rgb { at(4) } else { r.clone() } {
        Value::Integer(i) => u32::try_from(i).unwrap_or(0),
        Value::Number(n) if n.is_finite() && n >= 0.0 => n as u32,
        _ => 0,
    };
    let rgb = if has_rgb {
        [num_f32(&r), num_f32(&g), num_f32(&b)]
    } else {
        [1.0, 1.0, 1.0]
    };
    (rgb, id)
}

/// Whether the values after the colour are more than the ring's own id field holds.
fn has_extras(rest: &[Value]) -> bool {
    rest.len() > 5
        || rest
            .get(4)
            .is_some_and(|v| !matches!(v, Value::Nil | Value::Integer(_) | Value::Number(_)))
}

/// Keep `rest`'s values after the colour for `this`, and answer the key they are kept under.
/// The frame's table is swept of keys no line carries once it holds twice the ring's capacity.
fn keep_extras(lua: &Lua, this: &Table, rest: &[Value]) -> mlua::Result<u32> {
    let store: Table = lua.named_registry_value(REG_EXTRAS)?;
    let mine: Table = match store.raw_get::<Option<Table>>(this.clone())? {
        Some(t) => t,
        None => {
            let t = lua.create_table()?;
            store.raw_set(this.clone(), t.clone())?;
            t
        }
    };
    let key = mine
        .raw_get::<Option<u32>>(0)?
        .unwrap_or(0)
        .wrapping_add(1)
        .max(1);
    mine.raw_set(0, key)?;
    let packed = lua.create_table()?;
    let extras = rest.get(4..).unwrap_or(&[]);
    packed.raw_set("n", extras.len())?;
    for (i, v) in extras.iter().enumerate() {
        packed.raw_set(i + 1, v.clone())?;
    }
    mine.raw_set(key, packed)?;

    let (live, capacity) = with_smf(lua, this, |smf| {
        let live: Vec<u32> = smf
            .lines
            .iter()
            .map(|l| l.extras)
            .filter(|k| *k != 0)
            .collect();
        (live, smf.max_lines)
    })?;
    let mut held = 0usize;
    for pair in mine.pairs::<Value, Value>() {
        pair?;
        held += 1;
    }
    if held > capacity * 2 + 16 {
        let mut dead = Vec::new();
        for pair in mine.pairs::<u32, Value>() {
            let (k, _) = pair?;
            if k != 0 && k != key && !live.contains(&k) {
                dead.push(k);
            }
        }
        for k in dead {
            mine.raw_set(k, Value::Nil)?;
        }
    }
    Ok(key)
}

/// One line as `GetMessageInfo` answers it: the text, the colour in the ring's 1/255 steps, then
/// the kept extras, or the id alone when the line has one and nothing else was kept.
fn message_info(
    lua: &Lua,
    this: &Table,
    text: String,
    color: [u8; 3],
    id: u32,
    extras: u32,
) -> mlua::Result<Vec<Value>> {
    let mut out = vec![Value::String(lua.create_string(&text)?)];
    out.extend(color.iter().map(|c| Value::Number(f64::from(*c) / 255.0)));
    let kept: Option<Table> = if extras == 0 {
        None
    } else {
        let store: Table = lua.named_registry_value(REG_EXTRAS)?;
        match store.raw_get::<Option<Table>>(this.clone())? {
            Some(mine) => mine.raw_get(extras)?,
            None => None,
        }
    };
    match kept {
        Some(packed) => {
            let n: usize = packed.raw_get("n")?;
            for i in 1..=n {
                out.push(packed.raw_get(i)?);
            }
        }
        None if id != 0 => out.push(Value::Integer(i64::from(id))),
        None => {}
    }
    Ok(out)
}

type LineFacts = (String, [u8; 3], u32, u32);

fn line_facts(lua: &Lua, this: &Table) -> mlua::Result<Vec<LineFacts>> {
    with_smf(lua, this, |smf| {
        smf.lines
            .iter()
            .map(|l| (l.text.clone(), l.color, l.id, l.extras))
            .collect()
    })
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let store = lua.create_table()?;
    let meta = lua.create_table()?;
    meta.set("__mode", "k")?;
    store.set_metatable(Some(meta))?;
    lua.set_named_registry_value(REG_EXTRAS, store)?;

    let m: Table = lua.named_registry_value(REG_SCROLLINGMESSAGEFRAME_METHODS)?;

    // AddMessage, as the stock method, plus the extras: the stock method adds the line, and a
    // call that carried more than an id then tags the line it added.
    let stock: Function = m.get("AddMessage")?;
    m.set(
        "AddMessage",
        lua.create_function(move |lua, args: MultiValue| {
            let all: Vec<Value> = args.iter().cloned().collect();
            let rest = all.get(1..).unwrap_or(&[]);
            if !has_extras(rest) {
                return stock.call::<()>(args);
            }
            let this = receiver(all.first().cloned())?;
            let before = with_smf(lua, &this, |smf| smf.lines_gen)?;
            stock.call::<()>(args)?;
            if with_smf(lua, &this, |smf| smf.lines_gen)? == before {
                return Ok(());
            }
            let key = keep_extras(lua, &this, rest)?;
            with_smf(lua, &this, |smf| {
                if let Some(line) = smf.lines.back_mut() {
                    line.extras = key;
                }
            })
        })?,
    )?;

    // BackFillMessage(text [, r, g, b, ...]): the message goes in as the oldest. A frame at its
    // line limit drops it. The text gate is AddMessage's.
    m.set(
        "BackFillMessage",
        lua.create_function(|lua, args: MultiValue| {
            let all: Vec<Value> = args.into_iter().collect();
            let this = receiver(all.first().cloned())?;
            let rest = all.get(1..).unwrap_or(&[]);
            let Some(text) = rest.first().and_then(|v| message_text(lua, v)) else {
                return Ok(());
            };
            let (rgb, id) = color_and_id(rest);
            let added = with_smf(lua, &this, |smf| {
                smf.back_fill(text, rgb[0], rgb[1], rgb[2], id)
            })?;
            if added && has_extras(rest) {
                let key = keep_extras(lua, &this, rest)?;
                with_smf(lua, &this, |smf| {
                    if let Some(line) = smf.lines.front_mut() {
                        line.extras = key;
                    }
                })?;
            }
            Ok(())
        })?,
    )?;

    // GetMessageInfo(index): index 1 is the oldest. Nothing for an index no message has.
    m.set(
        "GetMessageInfo",
        lua.create_function(|lua, args: MultiValue| {
            let all: Vec<Value> = args.into_iter().collect();
            let this = receiver(all.first().cloned())?;
            let Some(index) = number(all.get(1)) else {
                return Err(usage(&this, "GetMessageInfo(index)"));
            };
            if index.is_nan() || index < 1.0 {
                return Ok(MultiValue::new());
            }
            let at = index as usize - 1;
            let found = with_smf(lua, &this, |smf| {
                smf.lines
                    .get(at)
                    .map(|l| (l.text.clone(), l.color, l.id, l.extras))
            })?;
            match found {
                Some((text, color, id, extras)) => Ok(MultiValue::from_iter(message_info(
                    lua, &this, text, color, id, extras,
                )?)),
                None => Ok(MultiValue::new()),
            }
        })?,
    )?;

    // RemoveMessagesByPredicate(predicate): every message is put to the predicate, oldest first,
    // before any goes. A predicate that raises keeps its message, and the raise is recorded as a
    // failing handler's is. A predicate that changes the frame's messages removes nothing: the
    // answers were about lines that are no longer the ring's.
    m.set(
        "RemoveMessagesByPredicate",
        lua.create_function(|lua, args: MultiValue| {
            let all: Vec<Value> = args.into_iter().collect();
            let this = receiver(all.first().cloned())?;
            let Some(Value::Function(test)) = all.get(1) else {
                return Err(usage(&this, "RemoveMessagesByPredicate(predicate)"));
            };
            let before = with_smf(lua, &this, |smf| smf.lines_gen)?;
            let mut marks = Vec::new();
            for (text, color, id, extras) in line_facts(lua, &this)? {
                let info = message_info(lua, &this, text, color, id, extras)?;
                match test.call::<Value>(MultiValue::from_iter(info)) {
                    Ok(v) => marks.push(!matches!(v, Value::Nil | Value::Boolean(false))),
                    Err(e) => {
                        marks.push(false);
                        if let Some(mut model) = lua.app_data_mut::<Model>() {
                            model.record_script_error(e.to_string());
                        }
                    }
                }
            }
            if !marks.contains(&true) {
                return Ok(());
            }
            with_smf(lua, &this, |smf| {
                if smf.lines_gen == before {
                    smf.remove_marked(&marks);
                }
            })
        })?,
    )?;

    // SetScrollOffset(offset): lines back from the newest, held to 0..GetMaxScrollRange().
    m.set(
        "SetScrollOffset",
        lua.create_function(|lua, args: MultiValue| {
            let all: Vec<Value> = args.into_iter().collect();
            let this = receiver(all.first().cloned())?;
            let Some(offset) = number(all.get(1)) else {
                return Err(usage(&this, "SetScrollOffset(offset)"));
            };
            let offset = if offset > 0.0 { offset as usize } else { 0 };
            scroll(lua, &this, |smf, rows| smf.scroll_to(offset, rows))
        })?,
    )?;
    // ScrollByAmount(amount): positive is toward older messages. The lines on display get their
    // fade back whether or not the offset moved.
    m.set(
        "ScrollByAmount",
        lua.create_function(|lua, args: MultiValue| {
            let all: Vec<Value> = args.into_iter().collect();
            let this = receiver(all.first().cloned())?;
            let Some(amount) = number(all.get(1)) else {
                return Err(usage(&this, "ScrollByAmount(amount)"));
            };
            scroll(lua, &this, |smf, rows| {
                let target = (smf.scroll_offset as f64 + amount.trunc()).max(0.0);
                smf.scroll_to(target as usize, rows);
            })
        })?,
    )?;
    m.set(
        "GetScrollOffset",
        lua.create_function(|lua, this: Table| {
            with_smf(lua, &this, |smf| smf.scroll_offset as i64)
        })?,
    )?;
    m.set(
        "GetMaxScrollRange",
        lua.create_function(|lua, this: Table| {
            with_smf(lua, &this, |smf| smf.max_scroll() as i64)
        })?,
    )?;
    // GetNumLinesDisplayed(): the messages the view holds at its scroll position.
    m.set(
        "GetNumLinesDisplayed",
        lua.create_function(|lua, this: Table| {
            let h = frame_handle_of(lua, &this)?;
            let rows = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                UiScript::message_viewport_rows(&model, h)
            };
            with_smf(lua, &this, |smf| smf.displayed_count(rows) as i64)
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::raised;
    use crate::script::UiScript;

    fn frame() -> UiScript {
        let s = UiScript::new().unwrap();
        s.run(
            r#"F = CreateFrame("ScrollingMessageFrame", "SmfProbe", UIParent)
               F:SetWidth(200) F:SetHeight(100) F:SetMaxLines(4)"#,
        )
        .unwrap();
        s
    }

    #[test]
    fn a_message_reads_back_with_its_colour_steps_and_every_extra() {
        let s = frame();
        s.run(r#"F:AddMessage("hello", 1, 0.5, 0, 7, "extra", nil, false)"#)
            .unwrap();
        assert!(s
            .eval::<bool>(
                r#"local t, r, g, b, id, x, n, f = F:GetMessageInfo(1)
                   return t == "hello" and r == 1 and math.abs(g - 128 / 255) < 1e-9 and b == 0
                      and id == 7 and x == "extra" and n == nil and f == false
                      and select('#', F:GetMessageInfo(1)) == 8"#
            )
            .unwrap());
        // The id alone is the ring's, and a message with none answers four values.
        s.run(r#"F:AddMessage("id", 1, 1, 1, 3) F:AddMessage("bare")"#)
            .unwrap();
        assert_eq!(
            s.eval::<(i64, i64, i64)>(
                r#"local _, _, _, _, id = F:GetMessageInfo(2)
                   return id, select('#', F:GetMessageInfo(2)), select('#', F:GetMessageInfo(3))"#
            )
            .unwrap(),
            (3, 5, 4)
        );
        assert_eq!(
            s.eval::<i64>(r#"return select('#', F:GetMessageInfo(9))"#)
                .unwrap(),
            0
        );
        assert_eq!(
            raised(&s, r#"F:GetMessageInfo("x")"#),
            "Usage: SmfProbe:GetMessageInfo(index)"
        );
        // UpdateColorByID is seen through it.
        s.run("F:UpdateColorByID(3, 0, 1, 0)").unwrap();
        assert!(s
            .eval::<bool>(
                "local _, r, g, b = F:GetMessageInfo(2) return r == 0 and g == 1 and b == 0"
            )
            .unwrap());
    }

    #[test]
    fn a_back_filled_message_is_the_oldest_and_a_full_frame_drops_it() {
        let s = frame();
        s.run(r#"F:AddMessage("new") F:BackFillMessage("older", 1, 0, 0, 2, "why")"#)
            .unwrap();
        assert!(s
            .eval::<bool>(
                r#"local t, r, _, _, id, x = F:GetMessageInfo(1)
                   return t == "older" and r == 1 and id == 2 and x == "why"
                      and F:GetMessageInfo(2) == "new" and F:GetNumMessages() == 2"#
            )
            .unwrap());
        s.run(r#"F:AddMessage("c") F:AddMessage("d") F:BackFillMessage("dropped")"#)
            .unwrap();
        assert!(s
            .eval::<bool>(r#"return F:GetNumMessages() == 4 and F:GetMessageInfo(1) == "older""#)
            .unwrap());
    }

    #[test]
    fn a_predicate_removes_what_it_selects_and_keeps_what_it_raises_on() {
        let mut s = frame();
        s.run(
            r#"F:AddMessage("a", 1, 1, 1, 7) F:AddMessage("b", 1, 1, 1, 8)
               F:AddMessage("boom", 1, 1, 1, 7) F:AddMessage("d", 1, 1, 1, 7)
               F:SetScrollOffset(3)
               seen = 0
               F:RemoveMessagesByPredicate(function(text, r, g, b, id)
                   seen = seen + 1
                   if text == "boom" then error("no") end
                   return id == 7
               end)"#,
        )
        .unwrap();
        assert!(s
            .eval::<bool>(
                r#"return seen == 4 and F:GetNumMessages() == 2 and F:GetMessageInfo(1) == "b"
                      and F:GetMessageInfo(2) == "boom" and F:GetScrollOffset() == 1"#
            )
            .unwrap());
        assert_eq!(s.take_errors().len(), 1);
        assert_eq!(
            raised(&s, "F:RemoveMessagesByPredicate(1)"),
            "Usage: SmfProbe:RemoveMessagesByPredicate(predicate)"
        );
    }

    #[test]
    fn the_scroll_offset_is_held_to_the_range_and_fires_the_scroll_script() {
        let s = frame();
        s.run(
            r#"for i = 1, 4 do F:AddMessage("m" .. i) end
               moves = 0
               F:SetScript("OnMessageScrollChanged", function() moves = moves + 1 end)"#,
        )
        .unwrap();
        assert_eq!(
            s.eval::<(i64, i64)>("return F:GetScrollOffset(), F:GetMaxScrollRange()")
                .unwrap(),
            (0, 3)
        );
        s.run("F:SetScrollOffset(99)").unwrap();
        assert!(s
            .eval::<bool>("return F:GetScrollOffset() == 3 and F:AtTop() and moves == 1")
            .unwrap());
        s.run("F:ScrollByAmount(-2)").unwrap();
        assert_eq!(s.eval::<i64>("return F:GetScrollOffset()").unwrap(), 1);
        s.run("F:ScrollByAmount(-9) F:SetScrollOffset(-4)").unwrap();
        assert!(s
            .eval::<bool>("return F:GetScrollOffset() == 0 and F:AtBottom() and moves == 3")
            .unwrap());
        assert_eq!(
            raised(&s, "F:SetScrollOffset()"),
            "Usage: SmfProbe:SetScrollOffset(offset)"
        );
        assert_eq!(
            raised(&s, r#"F:ScrollByAmount("x")"#),
            "Usage: SmfProbe:ScrollByAmount(amount)"
        );
        // An empty frame has no range.
        s.run("F:Clear()").unwrap();
        assert_eq!(s.eval::<i64>("return F:GetMaxScrollRange()").unwrap(), 0);
    }

    #[test]
    fn the_extras_of_dropped_lines_do_not_pile_up() {
        let s = frame();
        s.run(r#"for i = 1, 200 do F:AddMessage("m", 1, 1, 1, i, "x" .. i) end"#)
            .unwrap();
        assert!(s
            .eval::<bool>(
                r#"local _, _, _, _, id, x = F:GetMessageInfo(4)
                   return id == 200 and x == "x200""#
            )
            .unwrap());
    }
}

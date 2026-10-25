//! ClassicAPI's `C_ChatBubbles`: the speech bubbles an addon wants to restyle.
//!
//! **Answers the live bubbles.** The function's contract is "hand me the bubble *frames*", so an
//! addon can walk their regions and repaint them — pfUI's does exactly that, blanking each
//! bubble's textures and re-fonting the `FontString` it finds inside
//! (`modules/bubbles.lua:30-48`). This file used to answer an empty list, truthfully, because the
//! bubbles were drawn straight into the overlay quad lane and were not Lua frames at all; they
//! are now a widget pool (`script/chat_bubble.rs`), which is also what the reference has.
//!
//! Pool order, live bubbles only, a fresh table per call. The order is stable for a bubble's whole
//! life, which is what an addon keying a cache on the frame needs; it is **not** the stacking
//! order, which changes every frame with the camera (`chat_bubble::BubbleState`).

use mlua::{Lua, Table};

use crate::script::object::frame_wrapper;
use crate::script::Model;

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // A fresh table per call: upstream hands back a new list each time, and a shared one would
    // let a caller's own writes into it survive into the next caller's loop.
    t.set(
        "GetAllChatBubbles",
        lua.create_function(|lua, ()| {
            let live = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                model.chat_bubbles.live()
            };
            let out = lua.create_table()?;
            for (i, frame) in (1..).zip(live) {
                let id = lua
                    .app_data_mut::<Model>()
                    .expect("model app_data")
                    .frame_id(frame);
                out.set(i, frame_wrapper(lua, id)?)?;
            }
            Ok(out)
        })?,
    )?;

    Ok(t)
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// Nobody talking is an **empty list, not nothing**: `ipairs(nil)` raises, and the call sits
    /// in pfUI's `ScanBubbles`, which it runs the frame after *every*
    /// `CHAT_MSG_SAY`/`YELL`/`MONSTER_SAY`/`MONSTER_YELL` — so an absent namespace raised on any
    /// NPC or player speaking within earshot, repeatedly, for a cosmetic feature. The live case,
    /// and pfUI's own loop over it, are in `script/chat_bubble.rs`'s tests.
    #[test]
    fn a_silent_world_answers_an_empty_list_rather_than_nothing() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>("return table.getn(C_ChatBubbles.GetAllChatBubbles())")
                .unwrap(),
            0
        );
        // pfUI's own loop, transcribed (`modules/bubbles.lua:31`).
        assert_eq!(
            s.eval::<i64>(
                "local n = 0 \
                 for _, f in ipairs(C_ChatBubbles.GetAllChatBubbles()) do n = n + 1 end \
                 return n"
            )
            .unwrap(),
            0,
            "the loop the absent namespace used to raise inside"
        );
    }

    /// Each call gets its own table, so a caller that writes into the list cannot poison the next.
    #[test]
    fn each_call_hands_back_its_own_table() {
        let s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>(
                "local a = C_ChatBubbles.GetAllChatBubbles() \
                 a[1] = \"mine\" \
                 return C_ChatBubbles.GetAllChatBubbles()[1] == nil"
            )
            .unwrap());
    }
}

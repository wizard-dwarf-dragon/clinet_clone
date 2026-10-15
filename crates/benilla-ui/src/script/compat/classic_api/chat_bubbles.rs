//! ClassicAPI's `C_ChatBubbles`: the speech bubbles an addon wants to restyle.
//!
//! **Answers an empty list, and that is the truthful answer here, not a stub.** The function's
//! contract is "hand me the bubble *frames*", so an addon can walk their regions and repaint
//! them — pfUI's does exactly that, replacing each bubble's textures with its own backdrop and
//! re-fonting the `FontString` it finds inside (`modules/bubbles.lua:30-48`). This client has no
//! such frames to hand over: bubbles are drawn natively by `benilla-app`'s `chat_bubble.rs` as a
//! 2-D world overlay, the same way the reference's own `CGChatBubbleFrame` is drawn — they are
//! not Lua frames and have no regions a script can reach.
//!
//! So the honest report is zero, and the consequence is that bubbles render in this client's own
//! style rather than pfUI's. The alternative was leaving the namespace absent, which is strictly
//! worse: `ipairs(nil)` raises, and the call sits in `ScanBubbles`, which pfUI runs the frame
//! after **every** `CHAT_MSG_SAY`/`YELL`/`MONSTER_SAY`/`MONSTER_YELL` — so the absence raised on
//! any NPC or player speaking within earshot, repeatedly, for a cosmetic feature.
//!
//! Making the native bubbles addressable from Lua is the real fix and is not built: it would mean
//! giving each live bubble a frame with a texture and a `FontString`, kept in step with the
//! native overlay's own spawn, stacking and expiry rules. `docs/ADDON_COMPAT.md` carries the row.

use mlua::{Lua, Table};

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // A fresh table per call: upstream hands back a new list each time, and a shared one would
    // let a caller's own writes into it survive into the next caller's loop.
    t.set(
        "GetAllChatBubbles",
        lua.create_function(|lua, ()| lua.create_table())?,
    )?;

    Ok(t)
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// The shape the call site needs: `ipairs` over it must run zero times and not raise.
    #[test]
    fn it_answers_an_empty_list_rather_than_nothing() {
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

//! ClassicAPI's `ChatInfo` namespace (`C_ChatInfo`): the modern home of the chat and addon-message
//! sends, which 1.12 has as bare globals.
//!
//! **Why this namespace earns its place even though every member is a delegation.** AceComm-3.0's
//! `ChatThrottleLib` — the comm layer under AI_VoiceOver — reads
//! `local sendFunction = _G.C_ChatInfo.SendAddonMessage` with **no guard at all**
//! (`ChatThrottleLib.lua:638`, and `:653` for the logged twin). An absent namespace is not a
//! missing feature there, it is `attempt to index global 'C_ChatInfo' (a nil value)` on every
//! addon-message send that goes through the throttler. Two of its other readers do guard
//! (`:235`, `:261`), which is what made the raise easy to miss: the library tests for the
//! namespace in one place and then assumes it in another.
//!
//! Every entry calls the **stock global** rather than reaching into the model a second time, the
//! same rule `super::addons` follows: the distribution whitelist, the usage errors and the
//! language word stay owned by one implementation, so a caller cannot get a different answer from
//! `C_ChatInfo.SendAddonMessage` than from `SendAddonMessage`.

use mlua::{Function, Lua, MultiValue, Table, Value};

/// Call a stock global with the caller's own arguments.
fn stock(lua: &Lua, name: &str, args: MultiValue) -> mlua::Result<MultiValue> {
    let f: Function = lua.globals().get(name)?;
    f.call(args)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // `SendChatMessage(text, chatType, languageID, target)`: the same four arguments in the same
    // order as 1.12's own global, so this is a pass-through with nothing to reconcile.
    t.set(
        "SendChatMessage",
        lua.create_function(|lua, args: MultiValue| stock(lua, "SendChatMessage", args))?,
    )?;

    // `SendAddonMessage(prefix, text, chatType, target)`. 1.12's binding reads **three**
    // arguments (`0x49f920`): it has no whispered addon message, and `script/addon_message.rs`
    // says so at length. The fourth is dropped rather than reinterpreted.
    //
    // **A lane 1.12 does not have is dropped, not raised** — the one behaviour this namespace
    // adds, and the reason it needs one at all. The stock binding answers an unknown chat type
    // with the reference's own `Unknown addon chat type` error (`0x49fa53`), which is right for
    // the stock global and wrong *here*: AceComm's whisper lane calls this with `"WHISPER"`
    // (`ChatThrottleLib.lua:638` reaches it for every `WHISPER`-typed send), and a raise inside
    // the throttler takes down the queue that was carrying the message. The three honest options
    // for a whispered addon message on a wire that has none are raise, misdeliver to the party,
    // or drop; dropping is the only one that neither stops the caller nor sends addon data to an
    // audience that did not ask for it.
    //
    // Which lanes exist is asked of the **binding's own table** (`AddonDistribution::from_token`)
    // rather than copied here, so the whitelist keeps one owner. The vanilla convention for
    // addon-to-one-player data is a plain `SendChatMessage` whisper with a magic prefix in the
    // text; that is deliberately not synthesised, because a prefix invented here shows up as chat
    // text in the receiver's window whenever their addon does not strip exactly it.
    //
    // `SendAddonMessageLogged` is the same send. The modern split is about Blizzard's own
    // server-side logging of addon traffic, a distinction that does not exist on this wire at all
    // — so mapping it to the unlogged send is the whole of its meaning here, and refusing it
    // would silence `ChatThrottleLib:SendAddonMessageLogged` for no gain.
    for name in ["SendAddonMessage", "SendAddonMessageLogged"] {
        t.set(
            name,
            lua.create_function(|lua, args: MultiValue| {
                let three: Vec<Value> = args.into_iter().take(3).collect();
                // A string third argument naming no lane the binding has: drop the send.
                if let Some(Value::String(ty)) = three.get(2) {
                    let known = ty
                        .to_str()
                        .is_ok_and(|t| crate::script::AddonDistribution::from_token(&t).is_some());
                    if !known {
                        return Ok(MultiValue::new());
                    }
                }
                stock(lua, "SendAddonMessage", three.into_iter().collect())
            })?,
        )?;
    }

    // `RegisterAddonMessagePrefix(prefix)` → the modern opt-in filter: on a retail client an
    // addon message whose prefix nobody registered is **not delivered**. This wire has no such
    // filter — the receiver splits the first TAB and fires `CHAT_MSG_ADDON` for every prefix
    // (`script/addon_message.rs`) — so every prefix is already registered and there is nothing to
    // store. Answers `true`, the upstream's "registered" result, because a caller that treats
    // false as fatal would then disable a comm channel that in fact works.
    //
    // Deliberately **not** a stored set: storing one and filtering on it would *create* the
    // retail restriction on a client that does not have it, and an addon that forgot to register
    // would lose messages it receives today.
    t.set(
        "RegisterAddonMessagePrefix",
        lua.create_function(|_, _prefix: Value| Ok(true))?,
    )?;

    Ok(t)
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// The unguarded read that made this namespace necessary, transcribed:
    /// `ChatThrottleLib.lua:638` takes the function out of the table before calling it.
    #[test]
    fn the_unguarded_acecomm_read_finds_a_function() {
        let s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>(
                r#"local sendFunction = _G.C_ChatInfo.SendAddonMessage
                   local logged = _G.C_ChatInfo.SendAddonMessageLogged
                   return type(sendFunction) == "function" and type(logged) == "function""#
            )
            .unwrap());
        // The library's other two reads are guarded, and still have to pass.
        assert!(s
            .eval::<bool>(r#"return (_G.C_ChatInfo and _G.C_ChatInfo.SendChatMessage) ~= nil"#)
            .unwrap());
    }

    /// The sends reach the same queues the stock globals fill, which is the point of delegating:
    /// one implementation, one answer.
    #[test]
    fn the_addon_send_reaches_the_stock_queue_and_drops_the_fourth_argument() {
        let mut s = UiScript::new().unwrap();
        s.run(r#"C_ChatInfo.SendAddonMessage("BWVQ3", "ping", "RAID")"#)
            .unwrap();
        let sent = s.take_addon_sends();
        assert_eq!(sent.len(), 1, "one message, through the stock binding");
        assert_eq!(
            sent[0].text, "BWVQ3\tping",
            "prefix, TAB, message — the one string 1.12 puts on the wire"
        );
        assert_eq!(
            sent[0].distribution,
            crate::script::AddonDistribution::Party,
            "RAID outside a raid is PARTY — the binding's own documented downgrade, inherited \
             rather than re-implemented, which is the whole reason this delegates"
        );

        // AceComm's whisper lane, which is what makes this more than a pass-through: 1.12 has no
        // whispered addon message, the stock binding answers an unknown type with the
        // reference's own raise, and a raise here would take down the throttler's queue. Dropped
        // instead — no send, no error, and nothing delivered to the party by mistake.
        s.run(r#"C_ChatInfo.SendAddonMessage("BWVQ3", "whisper-me", "WHISPER", "Bob")"#)
            .unwrap();
        assert!(
            s.take_addon_sends().is_empty(),
            "a lane 1.12 does not have sends nothing"
        );
        assert!(
            s.errors().is_empty(),
            "and raises nothing: {:?}",
            s.errors()
        );
        // A lane it does have still goes, so the drop is about the lane and not about the arity.
        s.run(r#"C_ChatInfo.SendAddonMessage("BWVQ3", "guildies", "GUILD", "ignored")"#)
            .unwrap();
        let sent = s.take_addon_sends();
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0].distribution,
            crate::script::AddonDistribution::Guild,
            "the fourth argument is dropped, the third still decides the lane"
        );
        assert!(s.errors().is_empty(), "handler errors: {:?}", s.errors());
    }

    /// `RegisterAddonMessagePrefix` answers success and stores nothing: the filter it registers
    /// with does not exist on this wire, and inventing one would lose messages that arrive today.
    #[test]
    fn registering_a_prefix_answers_success_and_filters_nothing() {
        let s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>(r#"return C_ChatInfo.RegisterAddonMessagePrefix("BWVQ3") == true"#)
            .unwrap());
        assert!(
            s.eval::<bool>(r#"return C_ChatInfo.RegisterAddonMessagePrefix() == true"#)
                .unwrap(),
            "even with no prefix: there is no registry for it to be absent from"
        );
    }
}

//! ClassicAPI's `EventUtil`: run a callback once a one-shot lifecycle event has happened, whether
//! or not it already has. Small, but load-bearing — pfUI's `API_Check.lua` calls
//! `ContinueOnPlayerLogin` at file scope, so a missing `EventUtil` stops that file and everything
//! downstream of it (the in-game log showed one `EventUtil` nil-index followed by ~135 cascading
//! `RegisterSkin` failures from skin files whose parent chunk never finished).
//!
//! The contract both methods share, and the reason this is not just `frame:RegisterEvent`: if the
//! event has **already** fired, the callback runs immediately rather than waiting forever. An
//! addon loading late (or, here, any addon at all once the session is up) must not hang.
//!
//! Implemented as a Lua chunk rather than Rust closures: both methods hold a callback across an
//! event, and this crate keeps no persistent `Function` handles (the `LUAI_MAXCSTACK` discipline in
//! `script/mod.rs`'s header — every owned `Function` takes a slot on mlua's reference thread). A
//! Lua closure captured by a Lua table costs no such slot.

use mlua::Lua;

/// `ContinueOnPlayerLogin` fires on `PLAYER_LOGIN`; `ContinueOnAddOnLoaded` on the `ADDON_LOADED`
/// naming its addon, matched case-insensitively as `IsAddOnLoaded` matches.
///
/// Lua 5.0 here (`script/lua50.rs`), so: no `...` in a chunk body, no `select`, and `arg1` is how
/// an event handler reads its first argument.
const EVENT_UTIL: &str = r#"
EventUtil = {}

local pending_login = {}
local pending_addon = {}
local logged_in = false

-- Eager, and it has to be: the whole contract is "run now if the event ALREADY happened", which
-- means observing `PLAYER_LOGIN` even when no caller has registered yet. A lazily-created watcher
-- cannot know about a login that preceded the first `ContinueOnPlayerLogin`, which is exactly the
-- case an addon loading late depends on. The cost is one frame per VM, which `tests/toplevel.rs`
-- accounts for.
local watcher = CreateFrame("Frame")
watcher:RegisterEvent("PLAYER_LOGIN")
watcher:RegisterEvent("ADDON_LOADED")
watcher:SetScript("OnEvent", function()
    if event == "PLAYER_LOGIN" then
        logged_in = true
        local queued = pending_login
        pending_login = {}
        for i = 1, table.getn(queued) do
            queued[i]()
        end
    elseif event == "ADDON_LOADED" and arg1 then
        local key = string.lower(arg1)
        local queued = pending_addon[key]
        if queued then
            pending_addon[key] = nil
            for i = 1, table.getn(queued) do
                queued[i]()
            end
        end
    end
end)

function EventUtil.ContinueOnPlayerLogin(callback)
    if type(callback) ~= "function" then return end
    -- Already logged in: run now rather than wait for an event that will not fire again.
    -- `IsLoggedIn` is guarded: benilla's VM does not define it, and an unguarded call here would
    -- raise inside the very helper addons use to avoid raising.
    if logged_in or (IsLoggedIn and IsLoggedIn()) then
        callback()
    else
        table.insert(pending_login, callback)
    end
end

function EventUtil.ContinueOnAddOnLoaded(name, callback)
    if type(callback) ~= "function" or not name then return end
    if IsAddOnLoaded(name) then
        callback()
        return
    end
    local key = string.lower(name)
    if not pending_addon[key] then pending_addon[key] = {} end
    table.insert(pending_addon[key], callback)
end
"#;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.load(EVENT_UTIL).set_name("benilla:EventUtil").exec()
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    #[test]
    fn continue_on_player_login_defers_then_fires_once() {
        let mut s = UiScript::new().unwrap();
        s.run("ran = 0 EventUtil.ContinueOnPlayerLogin(function() ran = ran + 1 end)")
            .unwrap();
        assert_eq!(
            s.eval::<i64>("return ran").unwrap(),
            0,
            "not logged in yet, so it waits"
        );

        s.fire_event("PLAYER_LOGIN", vec![]);
        assert_eq!(s.eval::<i64>("return ran").unwrap(), 1);
        // A second login edge must not re-run a one-shot continuation.
        s.fire_event("PLAYER_LOGIN", vec![]);
        assert_eq!(s.eval::<i64>("return ran").unwrap(), 1);
    }

    #[test]
    fn continue_on_player_login_runs_immediately_once_already_logged_in() {
        let mut s = UiScript::new().unwrap();
        s.fire_event("PLAYER_LOGIN", vec![]);
        s.run("ran = 0 EventUtil.ContinueOnPlayerLogin(function() ran = ran + 1 end)")
            .unwrap();
        assert_eq!(
            s.eval::<i64>("return ran").unwrap(),
            1,
            "the event already happened — waiting for it again would hang the caller forever"
        );
    }

    #[test]
    fn continue_on_addon_loaded_matches_case_insensitively_and_fires_only_its_own() {
        use crate::script::ScriptValue;

        let mut s = UiScript::new().unwrap();
        s.run(
            "mine = 0 other = 0 \
             EventUtil.ContinueOnAddOnLoaded(\"pfUI\", function() mine = mine + 1 end) \
             EventUtil.ContinueOnAddOnLoaded(\"SuperAPI\", function() other = other + 1 end)",
        )
        .unwrap();

        s.fire_event("ADDON_LOADED", vec![ScriptValue::Str("PFUI".into())]);
        assert_eq!(
            (
                s.eval::<i64>("return mine").unwrap(),
                s.eval::<i64>("return other").unwrap()
            ),
            (1, 0),
            "case-insensitive, and only the addon named"
        );
    }
}

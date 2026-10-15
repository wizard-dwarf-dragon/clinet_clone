//! `CallbackRegistryMixin`: modern WoW's named-callback registry, mixed into a plain table with
//! `Mixin({}, CallbackRegistryMixin)` and then driven by `:OnLoad()`. Not a 1.12 concept at all —
//! vanilla has only frame events — but pfUI builds its whole internal event bus on it
//! (`pfUI.events`), so without it `pfUI.lua` dies at file scope and every module below it never
//! loads.
//!
//! Scope: the methods pfUI actually uses (`OnLoad`, `SetUndefinedEventsAllowed`,
//! `RegisterCallback`, `TriggerEvent`, and the `RegisterFrameEvent`/`RegisterFrameEventAndCallback`
//! pair), plus `UnregisterCallback` for symmetry since registering without a way to undo it is a
//! leak an addon can't work around. Upstream's full mixin also carries `GenerateCallbackEvents`,
//! the `:IsEventValid` strictness machinery and owner-keyed bulk unregistration — not built, and
//! `docs/ADDON_COMPAT.md` says so.
//!
//! `EventRegistry` is here too: upstream it is simply this mixin instantiated once, loaded, and set
//! to allow undefined events, so it lives beside the mixin rather than in a file of its own. It is
//! the bridge from the *real* event system into the callback bus — pfUI's new-item tracker is
//! `EventRegistry:RegisterFrameEventAndCallback("BAG_NEW_ITEMS_UPDATED", ...)`
//! (`modules/newitem.lua:60`).
//!
//! A Lua chunk rather than Rust closures, for the same reason as `event_util.rs`: callbacks are
//! held across calls, and this crate keeps no persistent `Function` handles (`script/mod.rs`'s
//! `LUAI_MAXCSTACK` discipline).

use mlua::Lua;

/// Lua 5.0 here (`script/lua50.rs`): `...` is a *parameter-list token only* — a vararg function
/// declares `(a, ...)` and then reads its extra arguments through the implicit `arg` table
/// (`arg.n`, `arg[1]`), never `...` as an expression. Declaring without it leaves `arg` nil, which
/// silently drops every forwarded argument.
const CALLBACK_REGISTRY: &str = r#"
CallbackRegistryMixin = {}

function CallbackRegistryMixin:OnLoad()
    self.callbacks = {}
    self.undefinedEventsAllowed = false
end

function CallbackRegistryMixin:SetUndefinedEventsAllowed(allowed)
    self.undefinedEventsAllowed = allowed and true or false
end

-- `RegisterCallback(event, handler [, owner])`. The owner is optional and opaque: upstream keys
-- bulk unregistration on it, which is not built, but it is accepted and stored so a caller passing
-- one (pfUI's addoncompat does) is not refused.
function CallbackRegistryMixin:RegisterCallback(event, handler, owner)
    if not self.callbacks then self:OnLoad() end
    if type(handler) ~= "function" or not event then return end
    if not self.callbacks[event] then self.callbacks[event] = {} end
    table.insert(self.callbacks[event], { handler = handler, owner = owner })
end

function CallbackRegistryMixin:UnregisterCallback(event, owner)
    if not self.callbacks or not self.callbacks[event] then return end
    if owner == nil then
        self.callbacks[event] = nil
        return
    end
    local kept = {}
    local list = self.callbacks[event]
    for i = 1, table.getn(list) do
        if list[i].owner ~= owner then table.insert(kept, list[i]) end
    end
    self.callbacks[event] = kept
end

-- `TriggerEvent(event, ...)`. Upstream passes the owner as the handler's first argument, which is
-- why pfUI's own handlers start with a discarded `_` (`newitem.lua:64`: `function(_, object)`).
-- Matching that shape matters: shifting the arguments by one would silently hand every consumer
-- the wrong values.
function CallbackRegistryMixin:TriggerEvent(event, ...)
    if not self.callbacks then return end
    local list = self.callbacks[event]
    if not list then return end
    local extra = arg
    -- Snapshot: a handler may register or unregister while this walk runs.
    local snapshot = {}
    for i = 1, table.getn(list) do snapshot[i] = list[i] end
    for i = 1, table.getn(snapshot) do
        local entry = snapshot[i]
        local n = extra and extra.n or 0
        if n == 0 then
            entry.handler(entry.owner)
        elseif n == 1 then
            entry.handler(entry.owner, extra[1])
        elseif n == 2 then
            entry.handler(entry.owner, extra[1], extra[2])
        elseif n == 3 then
            entry.handler(entry.owner, extra[1], extra[2], extra[3])
        else
            entry.handler(entry.owner, extra[1], extra[2], extra[3], extra[4])
        end
    end
end

-- The bridge from real frame events into the callback bus. One hidden frame per registry, made on
-- first use: upstream creates it the same way and for the same reason — a registry that nobody
-- bridges should not cost a frame.
--
-- 1.12's `OnEvent` takes **no parameters**: the handler reads the globals `event` and `arg1..arg9`,
-- with `this` as the frame (`script/event.rs`). So the forward cannot be upstream's
-- `function(_, event, ...)`; it reads those globals instead. All nine are passed, since nothing
-- here knows a given event's arity — a callback reads them positionally, exactly as a 1.12 handler
-- would, so the trailing nils are inert.
-- Defined at chunk scope on purpose. Written as a closure inside `RegisterFrameEvent` it would
-- capture that function's `event` parameter as an upvalue, shadowing the per-fire global of the
-- same name — so the frame would forward *every* event under the name of whichever was registered
-- first. Here nothing named `event` is in scope, so `event` is the global 1.12 sets per fire, and
-- the registry comes off the frame rather than out of a capture.
local function forwardFrameEvent()
    this.registry:TriggerEvent(event, arg1, arg2, arg3, arg4, arg5, arg6, arg7, arg8, arg9)
end

function CallbackRegistryMixin:RegisterFrameEvent(eventName)
    if not self.frameEventFrame then
        local f = CreateFrame("Frame")
        f.registry = self
        f:SetScript("OnEvent", forwardFrameEvent)
        self.frameEventFrame = f
    end
    self.frameEventFrame:RegisterEvent(eventName)
end

function CallbackRegistryMixin:RegisterFrameEventAndCallback(eventName, func, owner)
    self:RegisterFrameEvent(eventName)
    return self:RegisterCallback(eventName, func, owner)
end

-- Upstream's one shared instance, allowing undefined events because callers register for whatever
-- event they like without declaring it first.
EventRegistry = Mixin({}, CallbackRegistryMixin)
EventRegistry:OnLoad()
EventRegistry:SetUndefinedEventsAllowed(true)
"#;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.load(CALLBACK_REGISTRY)
        .set_name("benilla:CallbackRegistryMixin")
        .exec()
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// pfUI's exact construction (`pfUI.lua:58-60`): mix into a bare table, `OnLoad`, then allow
    /// undefined events.
    #[test]
    fn the_pfui_construction_sequence_works() {
        let s = UiScript::new().unwrap();
        s.run(
            "events = Mixin({}, CallbackRegistryMixin) \
             events:OnLoad() \
             events:SetUndefinedEventsAllowed(true)",
        )
        .unwrap();
        assert_eq!(
            s.eval::<String>("return type(events.callbacks)").unwrap(),
            "table"
        );
    }

    #[test]
    fn trigger_passes_the_owner_first_then_the_arguments() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"
            events = Mixin({}, CallbackRegistryMixin)
            events:OnLoad()
            seen = ""
            events:RegisterCallback("bag:closed", function(owner, object)
                seen = tostring(owner) .. "/" .. tostring(object)
            end, "theOwner")
            events:TriggerEvent("bag:closed", "theObject")
            "#,
        )
        .unwrap();
        assert_eq!(
            s.eval::<String>("return seen").unwrap(),
            "theOwner/theObject",
            "owner first, then the triggered arguments — pfUI's handlers are written `function(_, x)`"
        );
    }

    #[test]
    fn multiple_callbacks_all_fire_and_an_unknown_event_is_silent() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"
            events = Mixin({}, CallbackRegistryMixin)
            events:OnLoad()
            n = 0
            events:RegisterCallback("e", function() n = n + 1 end)
            events:RegisterCallback("e", function() n = n + 10 end)
            events:TriggerEvent("e")
            events:TriggerEvent("never:registered")
            "#,
        )
        .unwrap();
        assert_eq!(s.eval::<i64>("return n").unwrap(), 11);
    }

    #[test]
    fn unregister_by_owner_keeps_the_others() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"
            events = Mixin({}, CallbackRegistryMixin)
            events:OnLoad()
            mine = 0 theirs = 0
            events:RegisterCallback("e", function() mine = mine + 1 end, "me")
            events:RegisterCallback("e", function() theirs = theirs + 1 end, "them")
            events:UnregisterCallback("e", "me")
            events:TriggerEvent("e")
            "#,
        )
        .unwrap();
        assert_eq!(
            (
                s.eval::<i64>("return mine").unwrap(),
                s.eval::<i64>("return theirs").unwrap()
            ),
            (0, 1)
        );
    }

    /// pfUI's own call (`modules/newitem.lua:60`): bridge a real frame event into the callback bus.
    #[test]
    fn event_registry_forwards_a_real_frame_event_to_its_callback() {
        let mut s = UiScript::new().unwrap();
        s.run(
            r#"fired, got = 0, nil
               EventRegistry:RegisterFrameEventAndCallback("BAG_NEW_ITEMS_UPDATED", function(_, a)
                 fired = fired + 1
                 got = a
               end)"#,
        )
        .unwrap();
        s.fire_event(
            "BAG_NEW_ITEMS_UPDATED",
            vec![crate::script::ScriptValue::Str("bag".into())],
        );
        assert_eq!(s.eval::<i64>("return fired").unwrap(), 1);
        assert_eq!(
            s.eval::<String>("return tostring(got)").unwrap(),
            "bag",
            "arg1 must reach the callback"
        );
    }

    /// The bug this shape exists to avoid: written as a closure over `RegisterFrameEvent`'s own
    /// `event` parameter, the forwarder would shadow 1.12's per-fire `event` global and report
    /// **every** event under the name of whichever was registered first. Two events on one registry
    /// is the only arrangement that catches it.
    #[test]
    fn two_frame_events_on_one_registry_each_arrive_under_their_own_name() {
        let mut s = UiScript::new().unwrap();
        s.run(
            r#"reg = Mixin({}, CallbackRegistryMixin)
               reg:OnLoad()
               reg:SetUndefinedEventsAllowed(true)
               firstSeen, secondSeen = 0, 0
               reg:RegisterFrameEventAndCallback("PLAYER_LEVEL_UP", function() firstSeen = firstSeen + 1 end)
               reg:RegisterFrameEventAndCallback("PLAYER_MONEY", function() secondSeen = secondSeen + 1 end)"#,
        )
        .unwrap();

        s.fire_event("PLAYER_MONEY", vec![]);
        assert_eq!(
            (
                s.eval::<i64>("return firstSeen").unwrap(),
                s.eval::<i64>("return secondSeen").unwrap()
            ),
            (0, 1),
            "PLAYER_MONEY must reach only its own callback, not the first-registered one"
        );

        s.fire_event("PLAYER_LEVEL_UP", vec![]);
        assert_eq!(
            (
                s.eval::<i64>("return firstSeen").unwrap(),
                s.eval::<i64>("return secondSeen").unwrap()
            ),
            (1, 1)
        );
    }
}

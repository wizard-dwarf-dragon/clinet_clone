//! Named callbacks: `CallbackRegistryMixin`, the shared `EventRegistry` that turns frame events
//! into callbacks, `EventUtil` and `CallbackHandleContainerMixin`. The Lua is `lua/callbacks.lua`.
//!
//! None of it is 1.12: vanilla has only frame events. pfUI builds its internal event bus on the
//! registry (`pfUI.events`), so without it `pfUI.lua` dies at file scope; pfUI's `API_Check.lua`
//! calls `EventUtil.ContinueOnPlayerLogin` at file scope, and its new-item tracker is
//! `EventRegistry:RegisterFrameEventAndCallback("BAG_NEW_ITEMS_UPDATED", ...)`
//! (`modules/newitem.lua:60`).
//!
//! Written in Lua because callbacks are held across calls and this crate keeps no persistent
//! `Function` handles (`script/mod.rs`'s `LUAI_MAXCSTACK` discipline). Installed before the
//! widget chunks: the `EventFrame` family copies the mixin's members at load
//! (`lua/widgets_intrinsic.lua`).
//!
//! Two frames are made at install: the registry's frame-event listener and the one that notes
//! `VARIABLES_LOADED`.

use mlua::Lua;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.load(include_str!("lua/callbacks.lua"))
        .set_name("benilla:classic_api/callbacks.lua")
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
            s.eval::<String>(
                "local got events:RegisterCallback('x', function(_, v) got = v end) \
                 events:TriggerEvent('x', 'ok') return got"
            )
            .unwrap(),
            "ok"
        );
    }

    #[test]
    fn trigger_passes_the_owner_first_then_the_arguments() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"
            events = Mixin({}, CallbackRegistryMixin)
            events:OnLoad()
            events:SetUndefinedEventsAllowed(true)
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
            events:SetUndefinedEventsAllowed(true)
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
            events:SetUndefinedEventsAllowed(true)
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

    /// Two frame events on one registry each arrive under their own name: a forwarder that kept
    /// the name it was registered with would report every event as the first. The registry here is
    /// an addon's own, made from `EventRegistry` the way pfUI makes one.
    #[test]
    fn two_frame_events_on_one_registry_each_arrive_under_their_own_name() {
        let mut s = UiScript::new().unwrap();
        s.run(
            r#"reg = CreateFromMixins(EventRegistry)
               reg:OnLoad()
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

    /// A registry that does not allow undefined events raises on one it has not declared, and
    /// triggers the ones `GenerateCallbackEvents` declared.
    #[test]
    fn declared_events_and_the_undefined_event_check() {
        let s = UiScript::new().unwrap();
        s.run(
            "r = CreateFromMixins(CallbackRegistryMixin) r:OnLoad() \
             r:GenerateCallbackEvents({ 'Ready' }) got = 0 \
             r:RegisterCallback(r.Event.Ready, function() got = got + 1 end)",
        )
        .unwrap();
        s.run("r:TriggerEvent('Ready')").unwrap();
        assert_eq!(s.eval::<i64>("return got").unwrap(), 1);
        assert!(s.run("r:TriggerEvent('Nope')").is_err());
        assert!(s.run("r:GenerateCallbackEvents({ 'Ready' })").is_err());
        assert_eq!(
            s.eval::<String>("return CallbackRegistryMixin.DoesFrameHaveEvent(r, 'Ready')")
                .unwrap(),
            "Ready"
        );
    }

    /// One callback per owner per event; a minted owner is a number and is handed back; bound
    /// arguments come between the owner and the payload; a raising callback does not stop the
    /// others.
    #[test]
    fn owners_bound_arguments_and_isolation() {
        let mut s = UiScript::new().unwrap();
        s.run(
            "r = CreateFromMixins(EventRegistry) r:OnLoad() out = '' \
             r:RegisterCallback('e', function() out = out .. 'first;' end, 'me') \
             r:RegisterCallback('e', function(o, b, p) out = out .. o .. b .. p .. ';' end, 'me', 'B') \
             id = r:RegisterCallback('e', function() error('boom') end) \
             r:TriggerEvent('e', 'P')",
        )
        .unwrap();
        assert_eq!(s.eval::<String>("return out").unwrap(), "meBP;");
        assert_eq!(s.eval::<String>("return type(id)").unwrap(), "number");
        assert!(
            !s.take_errors().is_empty(),
            "the raise reaches the error handler"
        );
        assert!(s.run("r:RegisterCallback('e', function() end, 7)").is_err());
        assert!(s.run("r:UnregisterCallback('e')").is_err());
    }

    /// A callback registered while its event is being triggered waits for the trigger to finish.
    #[test]
    fn registration_during_a_trigger_is_deferred() {
        let s = UiScript::new().unwrap();
        s.run(
            "r = CreateFromMixins(EventRegistry) r:OnLoad() late = 0 \
             r:RegisterCallback('e', function() \
                 r:RegisterCallback('e', function() late = late + 1 end, 'late') \
                 r:UnregisterCallback('e', 'early') end, 'early') \
             r:TriggerEvent('e')",
        )
        .unwrap();
        assert_eq!(s.eval::<i64>("return late").unwrap(), 0);
        s.run("r:TriggerEvent('e')").unwrap();
        assert_eq!(s.eval::<i64>("return late").unwrap(), 1);
        assert!(s
            .eval::<bool>("return r:HasRegistrantsForEvent('e')")
            .unwrap());
    }

    /// Handles: one from the registry, one through the container, and the frame-event count that
    /// keeps the listener registered while any handle wants the event.
    #[test]
    fn handles_and_frame_event_counts() {
        let mut s = UiScript::new().unwrap();
        s.run(
            "n = 0 h1 = EventRegistry:RegisterFrameEventAndCallbackWithHandle('PLAYER_MONEY', \
                 function() n = n + 1 end) \
             c = EventUtil.CreateCallbackHandleContainer() \
             c:RegisterCallback(EventRegistry, 'PLAYER_MONEY', function() n = n + 10 end, 'c') \
             EventRegistry:RegisterFrameEvent('PLAYER_MONEY')",
        )
        .unwrap();
        s.fire_event("PLAYER_MONEY", vec![]);
        assert_eq!(s.eval::<i64>("return n").unwrap(), 11);
        assert_eq!(
            s.eval::<String>("return EventRegistry:GetEventCounts('PLAYER_MONEY', 'NEVER')")
                .unwrap(),
            "PLAYER_MONEY : 2\nNEVER : ?"
        );
        s.run("h1:Unregister() c:Unregister()").unwrap();
        assert!(s.eval::<bool>("return c:IsEmpty()").unwrap());
        s.fire_event("PLAYER_MONEY", vec![]);
        assert_eq!(s.eval::<i64>("return n").unwrap(), 11);
    }

    /// `RegisterOnceFrameEventAndCallback` waits for a payload that starts with the given values
    /// and then stops listening; `ContinueOnVariablesLoaded` runs after `VARIABLES_LOADED`.
    #[test]
    fn once_callbacks_and_variables_loaded() {
        use crate::script::ScriptValue;
        let mut s = UiScript::new().unwrap();
        s.run(
            "got = '' EventUtil.RegisterOnceFrameEventAndCallback('ADDON_LOADED', \
                 function(name) got = got .. name .. ';' end, 'Mine') \
             vars = 0 EventUtil.ContinueOnVariablesLoaded(function() vars = vars + 1 end)",
        )
        .unwrap();
        s.fire_event("ADDON_LOADED", vec![ScriptValue::Str("Other".into())]);
        s.fire_event("ADDON_LOADED", vec![ScriptValue::Str("Mine".into())]);
        s.fire_event("ADDON_LOADED", vec![ScriptValue::Str("Mine".into())]);
        assert_eq!(s.eval::<String>("return got").unwrap(), "Mine;");
        assert!(!s
            .eval::<bool>("return EventUtil.AreVariablesLoaded()")
            .unwrap());
        s.fire_event("VARIABLES_LOADED", vec![]);
        assert_eq!(s.eval::<i64>("return vars").unwrap(), 1);
        assert!(s
            .eval::<bool>("return EventUtil.AreVariablesLoaded()")
            .unwrap());
        s.run("EventUtil.ContinueOnVariablesLoaded(function() vars = vars + 1 end)")
            .unwrap();
        assert_eq!(s.eval::<i64>("return vars").unwrap(), 2);
    }

    /// `ContinueAfterAllEvents` waits for every listed event, in any order, and refuses a name
    /// the client does not send.
    #[test]
    fn continue_after_all_events() {
        let mut s = UiScript::new().unwrap();
        s.run(
            "all = 0 EventUtil.ContinueAfterAllEvents(function() all = all + 1 end, \
                 'PLAYER_MONEY', 'PLAYER_XP_UPDATE')",
        )
        .unwrap();
        s.fire_event("PLAYER_XP_UPDATE", vec![]);
        assert_eq!(s.eval::<i64>("return all").unwrap(), 0);
        s.fire_event("PLAYER_XP_UPDATE", vec![]);
        s.fire_event("PLAYER_MONEY", vec![]);
        s.fire_event("PLAYER_MONEY", vec![]);
        assert_eq!(s.eval::<i64>("return all").unwrap(), 1);
        assert!(s
            .run("EventUtil.ContinueAfterAllEvents(function() end, 'NOT_AN_EVENT')")
            .is_err());
        assert!(s
            .eval::<bool>("return C_EventUtils.IsEventValid('PLAYER_LOGIN')")
            .unwrap());
        assert!(s
            .eval::<bool>("return C_EventUtils.IsEventValid('UNIT_CASTEVENT')")
            .unwrap());
        assert!(!s
            .eval::<bool>("return C_EventUtils.IsEventValid('COMBAT_LOG_EVENT')")
            .unwrap());
        assert!(!s
            .eval::<bool>("return C_EventUtils.IsEventValid(5)")
            .unwrap());
        assert!(!s.eval::<bool>("return IsLoggedIn()").unwrap());
        s.fire_event("PLAYER_LOGIN", vec![]);
        assert!(s.eval::<bool>("return IsLoggedIn()").unwrap());
    }
}

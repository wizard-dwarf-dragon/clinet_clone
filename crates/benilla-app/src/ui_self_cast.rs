//! The player's own cast machinery, pushed to the VM once per tick, and nampower's
//! `SPELL_CAST_EVENT` fired off the same commit.
//!
//! **What this is for.** `GetCurrentCastingInfo` and `GetCastInfo` are the two most-called
//! nampower functions in grom's addon corpus (25 and 20 call sites outside the API wrapper), and
//! between them they want five spell ids, four flags, a cast type, a target and the global
//! cooldown's end. None of that is descriptor data: it is the reference's own cast globals — the
//! inflight slot `0xceca88`, the cast with the bar `0xceac48`, the auto-repeat key `0xceac30`,
//! the queued strike, the melee attack lock — which live in `spell/inflight.rs`'s resources, plus
//! the GCD `spell/cooldowns.rs` already runs and never published.
//!
//! **Why the two verbs are built together with the event.** `SuperCleveRoidMacros` registers
//! `SPELL_CAST_EVENT` gated on `GetCurrentCastingInfo` existing (`Core.lua:4899`), so defining the
//! function alone would move that addon from "never registered" to "registered and silent" — a
//! worse state, because its channel tracking then waits for an event that never comes.
//!
//! **Why a snapshot and not a probe.** Same rule as every other verb here: a cast window is a
//! per-frame fact, and the VM must answer out of a feed pushed in the frame it answers in
//! (`docs/ADDON_COMPAT.md`, and the `vm-feed-must-be-same-frame` lesson that cost a day on the
//! minimap). [`feed_self_cast`] therefore declares itself after the cast-window drain, so
//! `GetCastInfo`'s timing columns and its identity columns can never describe different casts.
//!
//! **Why the `ui_` name**: `tests/ui_script_wall.rs` classifies anything under `ui_*` as feed code
//! rather than gameplay, which is the family allowed to hold the VM. This file is a queue in and
//! an event out, which is exactly what that remedy is for (`ui_cast_events.rs` carries the same
//! note).

use std::time::Instant;

use bevy::prelude::*;

use benilla_ui::script::{ScriptValue, SelfCast, UiScript};

use crate::net::{GuidIndex, SelfGuid, SelfPlayer};
use crate::spell::{ActiveChannel, AutoRepeatActive, Cooldowns, PendingCast, QueuedMeleeSpell};
use crate::ui_script::UiClock;
use crate::ui_unit::UnitFeed;

/// nampower's `castType`, decided at the commit and reported unchanged for the cast's life — the
/// legend its own `GetCurrentCastingInfo` fallback spells out (`NampowerAPI.lua:1877`, "3 =
/// CHANNEL, 0 = NORMAL") and upstream's `SPELL_CAST_EVENT` documents in full.
///
/// Numbers, not an enum, because they cross to Lua as numbers and an addon compares them against
/// these literals; the names are here so the call sites read.
pub(crate) mod cast_type {
    pub(crate) const NORMAL: u8 = 0;
    pub(crate) const NON_GCD: u8 = 1;
    pub(crate) const ON_SWING: u8 = 2;
    pub(crate) const CHANNEL: u8 = 3;
    pub(crate) const TARGETING: u8 = 4;
    pub(crate) const TARGETING_NON_GCD: u8 = 5;
}

/// One committed cast of the player's own, as `SPELL_CAST_EVENT`'s five arguments describe it.
///
/// `success` is not a column: every row here is a commit that reached the wire. Upstream fires the
/// event with `success = 0` for a cast its hook of the client's `TryCast` saw refused, and this
/// client's refusals all funnel through `CastErrors` (`ui_action/errors.rs`) — which carries a
/// spell id and a reason byte, and neither a cast type nor a target. A row from there would have
/// to invent two of these four fields, and nothing in the corpus reads the failing branch at all:
/// `SuperCleveRoidMacros`' handler is one `if success == 1 then` with no else (`Core.lua:5177`).
/// So the event fires for commits, and the absent half is written down here rather than faked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SelfCastSend {
    pub(crate) spell_id: u32,
    pub(crate) cast_type: u8,
    /// The cast's effective target, `0` for none.
    ///
    /// The bound wire target when the spell has one, else the current selection: upstream's
    /// `SpellCastEventDefaultTarget` change (its own version table dates it to 2.41, and we report
    /// 4.1.3) made `targetGuid` default to the current target where it used to send the null GUID,
    /// and a consumer that correlates a cast against a unit wants the unit the player was looking
    /// at. A self-implicit buff therefore reports the selection too, which is what that change
    /// says to do.
    pub(crate) target: u64,
    /// The item whose use started this cast, `0` for a spell.
    pub(crate) item_id: u32,
}

/// The `SPELL_CAST_EVENT` queue, plus the last commit's own columns.
///
/// The queue is drained every frame; `last` is not, because `GetCastInfo` reports the *live*
/// cast's type and target and a cast outlives the frame it was sent in. One resource holds both so
/// the event and the getter cannot disagree about which cast they mean — the same reason
/// `ui_cast_events.rs` folds its windows and its events off one queue.
#[derive(Resource, Default)]
pub(crate) struct SelfCastSends {
    queue: Vec<SelfCastSend>,
    last: Option<SelfCastSend>,
}

impl SelfCastSends {
    /// Record a commit: one event row, and the columns the getter reports until the next one.
    pub(crate) fn push(&mut self, row: SelfCastSend) {
        self.last = Some(row);
        self.queue.push(row);
    }

    /// The live cast's `castType`, for a cast this feed can see but no commit of ours armed — a
    /// cast started by something other than the send path has no row, and `NORMAL` is then the
    /// honest answer rather than a stale type from an older cast.
    fn cast_type_for(&self, spell_id: u32) -> u8 {
        self.last
            .filter(|r| r.spell_id == spell_id)
            .map_or(cast_type::NORMAL, |r| r.cast_type)
    }

    fn target_for(&self, spell_id: u32) -> u64 {
        self.last
            .filter(|r| r.spell_id == spell_id)
            .map_or(0, |r| r.target)
    }
}

/// Push this tick's [`SelfCast`] and fire the queued `SPELL_CAST_EVENT` rows.
///
/// Order inside the frame: the snapshot goes in **before** the events, so a handler woken by
/// `SPELL_CAST_EVENT` that turns round and calls `GetCurrentCastingInfo` — which
/// `SuperCleveRoidMacros` does on the first line of its handler (`Core.lua:5173`,
/// `UpdateCastingState()`) — reads the state the event is about, not the state before it.
pub(crate) fn feed_self_cast(
    script: Option<NonSendMut<UiScript>>,
    clock: Res<UiClock>,
    mut sends: ResMut<SelfCastSends>,
    pending: Res<PendingCast>,
    queued_melee: Res<QueuedMeleeSpell>,
    channel: Res<ActiveChannel>,
    auto_repeat: Res<AutoRepeatActive>,
    cooldowns: Res<Cooldowns>,
    self_guid: Res<SelfGuid>,
    index: Res<GuidIndex>,
    casting: Query<&crate::creature_anim::Casting>,
    engaged: Query<(), (With<SelfPlayer>, With<crate::creature_anim::Engaged>)>,
) {
    let Some(mut script) = script else {
        // No VM (a capture or headless run): drop the rows so the queue stays bounded, as every
        // other drain here does. `last` survives, because it is cast state and not a message.
        sends.queue.clear();
        return;
    };
    let now = Instant::now();
    // The cast that owns the bar: the self `Casting` spell id, which is what `0xceac48` holds and
    // what `ui_cast.rs`'s own bar feed reads for the same purpose.
    let visual = self_guid
        .0
        .as_ref()
        .and_then(|g| index.0.get(g))
        .and_then(|&e| casting.get(e).ok())
        .map(|c| c.spell_id);
    let inflight = pending.committed(now);
    let channeling = channel.current(now);
    // A spell id to report the type and target of: the channel first, since a channel is the one
    // state that survives its `PendingCast` record (the slot is 0 mid-channel, `0x6e6e80`).
    let live = channeling.or(inflight).or(visual);
    let gcd = cooldowns.gcd(now);
    script.set_self_cast(SelfCast {
        inflight_spell: inflight.unwrap_or(0),
        visual_spell: visual.unwrap_or(0),
        auto_repeat_spell: auto_repeat.0.unwrap_or(0),
        // Upstream's `casting` and `channeling` are independent columns, and the consumer tests
        // `casting == 1 or channeling == 1` (`Core.lua:304-311`), so a channel must not light
        // this one as well — `PendingCast` is already empty mid-channel, and the auto-repeat key
        // is included because `0xceca88` records a ranged shot too.
        casting: inflight.is_some() || auto_repeat.0.is_some(),
        channeling: channeling.is_some(),
        on_swing: queued_melee.current().is_some(),
        auto_attack: !engaged.is_empty(),
        cast_id: pending.cast_seq(),
        cast_type: match (channeling, live) {
            // A channel is type 3 whatever its commit said: the commit cannot know, since
            // `MSG_CHANNEL_START` is what makes a cast a channel as far as this client is
            // concerned, and it arrives a round trip later.
            (Some(_), _) => cast_type::CHANNEL,
            (None, Some(id)) => sends.cast_type_for(id),
            (None, None) => cast_type::NORMAL,
        },
        target_guid: live.map_or(0, |id| sends.target_for(id)),
        gcd_start: gcd.map_or(0.0, |(start, _)| ui_stamp(start, &clock)),
        gcd_end: gcd.map_or(0.0, |(start, duration)| ui_stamp(start + duration, &clock)),
    });
    for row in sends.queue.drain(..) {
        if *crate::net::CAST_TRACE {
            info!(
                "cast-trace: SPELL_CAST_EVENT — spell {} type {} target {:#x} item {}",
                row.spell_id, row.cast_type, row.target, row.item_id
            );
        }
        script.fire_event(
            "SPELL_CAST_EVENT",
            vec![
                // `success`: always 1 here, see `SelfCastSend`'s own note.
                ScriptValue::Int(1),
                ScriptValue::Int(i64::from(row.spell_id)),
                ScriptValue::Int(i64::from(row.cast_type)),
                ScriptValue::Str(benilla_ui::script::guid_token(row.target)),
                ScriptValue::Int(i64::from(row.item_id)),
            ],
        );
    }
}

/// An `Instant` on the VM's `GetTime()` clock, through the one conversion every cooldown feed
/// uses.
fn ui_stamp(at: Instant, clock: &UiClock) -> f64 {
    crate::spell::cooldowns::ui_stamp(at, clock.anchor, clock.ui_now)
}

/// The self-cast feed, in `UnitFeed` beside the cast-window drain and the stock bar's.
pub(crate) struct UiSelfCastPlugin;

impl Plugin for UiSelfCastPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SelfCastSends>().add_systems(
            Update,
            feed_self_cast
                .in_set(UnitFeed)
                // After the local cancel, whose abort clears the slot this reads, and after the
                // window drain: `GetCastInfo` folds this snapshot together with the player's own
                // cast window, and a snapshot taken before the window moved would let the two
                // describe different casts for a frame.
                .after(crate::spell::LocalCancel)
                .after(crate::ui_cast_events::drain_cast_edges),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    /// An app with the resources [`feed_self_cast`] reads and a VM to push into. No self player
    /// entity: `auto_attack` is then false and `visual_spell` 0, which is the quiet state.
    fn app() -> App {
        let mut app = App::new();
        app.init_resource::<SelfCastSends>()
            .init_resource::<PendingCast>()
            .init_resource::<QueuedMeleeSpell>()
            .init_resource::<ActiveChannel>()
            .init_resource::<AutoRepeatActive>()
            .init_resource::<Cooldowns>()
            .init_resource::<SelfGuid>()
            .init_resource::<GuidIndex>()
            .init_resource::<UiClock>();
        app.insert_non_send_resource(UiScript::new().unwrap());
        app
    }

    fn seven(app: &App) -> (i64, i64, i64, i64, i64, i64, i64) {
        app.world()
            .non_send_resource::<UiScript>()
            .eval("return GetCurrentCastingInfo()")
            .unwrap()
    }

    /// The snapshot is this frame's, read through the verb that answers from it: an armed cast
    /// lights `casting` and fills the inflight id, a queued strike lights `onswing` alone, and
    /// the whole thing goes back to zeros when both clear.
    #[test]
    fn the_feed_publishes_this_frames_cast_slots() {
        let mut app = app();
        app.world_mut().run_system_once(feed_self_cast).unwrap();
        assert_eq!(seven(&app), (0, 0, 0, 0, 0, 0, 0), "nothing in flight");

        let now = Instant::now();
        app.world_mut()
            .resource_mut::<PendingCast>()
            .arm(133, now, 3_000, true, 55);
        app.world_mut().resource_mut::<QueuedMeleeSpell>().arm(78);
        app.world_mut().resource_mut::<AutoRepeatActive>().0 = Some(75);
        app.world_mut().run_system_once(feed_self_cast).unwrap();
        assert_eq!(
            seven(&app),
            (133, 0, 75, 1, 0, 1, 0),
            "the inflight id, the auto-repeat key, and the queued strike's own column"
        );
        assert_eq!(
            app.world()
                .non_send_resource::<UiScript>()
                .eval::<i64>("local i = GetCastInfo() return i and 1 or 0")
                .unwrap(),
            0,
            "no cast window has been pushed, so GetCastInfo is still nil — the timing half of \
             that table comes from the window and it refuses to invent one"
        );

        // A channel lights its own column and leaves `casting` alone: the reference's inflight
        // slot is empty mid-channel, and the consumer tests the two separately.
        app.world_mut().resource_mut::<PendingCast>().clear_if(133);
        app.world_mut().resource_mut::<AutoRepeatActive>().0 = None;
        app.world_mut()
            .resource_mut::<ActiveChannel>()
            .start(5143, 3_000, now);
        app.world_mut().run_system_once(feed_self_cast).unwrap();
        assert_eq!(seven(&app), (0, 0, 0, 0, 1, 1, 0));
    }

    /// The GCD's two columns, on the frame's own clock, read through the verb that publishes
    /// them. The anchor/`ui_now` pair is the one `CooldownInfo::ui_triple` uses, so a cooldown
    /// swirl and this table derive the same start from the same sample.
    #[test]
    fn the_gcd_is_published_on_the_vm_clock() {
        let mut app = app();
        let now = Instant::now();
        app.insert_resource(UiClock {
            anchor: now,
            ui_now: 100.0,
        });
        // A cast window and a `"player"` token for it to be found by, so `GetCastInfo` answers at
        // all — its GCD columns are only reachable through the table.
        {
            let mut script = app.world_mut().non_send_resource_mut::<UiScript>();
            script.set_now(100.0);
            script.set_unit(
                "player",
                Some(benilla_ui::script::UnitState {
                    exists: true,
                    has_object: true,
                    guid: 0x2a,
                    name: Some("Tester".into()),
                    ..Default::default()
                }),
            );
            script.set_unit_casts(vec![benilla_ui::script::UnitCastState {
                guid: 0x2a,
                spell_id: 133,
                start: 100.0,
                end: 103.0,
                channel: false,
                delay_ms: 0,
            }]);
        }
        // Fireball-shaped: the ordinary 133/1500 GCD pair, armed at the send.
        let spell = benilla_formats::SpellDisplay {
            start_recovery_category: 133,
            start_recovery_ms: 1_500,
            ..Default::default()
        };
        app.world_mut()
            .resource_mut::<Cooldowns>()
            .start_gcd(133, &spell, now);
        app.world_mut().run_system_once(feed_self_cast).unwrap();

        let (end, left) = app
            .world()
            .non_send_resource::<UiScript>()
            .eval::<(f64, f64)>("local i = GetCastInfo() return i.gcdEndS, i.gcdRemainingMs")
            .unwrap();
        assert!(
            (end - 101.5).abs() < 0.05 && (left - 1_500.0).abs() < 50.0,
            "the GCD armed at the anchor ends 1.5 s later on the VM clock, got {end} / {left}ms"
        );

        // The expiry is `Cooldowns::gcd`'s own, pinned in `spell/cooldowns.rs` where `now` is a
        // parameter: this feed reads the real clock, so a test here cannot advance past 1.5 s
        // without sleeping for it.
    }

    /// `SPELL_CAST_EVENT`'s five arguments, through the real dispatch path, and the one ordering
    /// rule that matters: the snapshot is in place before the handler runs, because
    /// `SuperCleveRoidMacros`' handler calls `UpdateCastingState()` on its first line.
    #[test]
    fn the_commit_fires_spell_cast_event_after_the_snapshot_is_in_place() {
        let mut app = app();
        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .run(
                r#"
                seen = {}
                f = CreateFrame("Frame")
                f:RegisterEvent("SPELL_CAST_EVENT")
                f:SetScript("OnEvent", function()
                    local castId = GetCurrentCastingInfo()
                    table.insert(seen, arg1 .. "/" .. arg2 .. "/" .. arg3 .. "/" .. arg4
                        .. "/" .. arg5 .. "/inflight=" .. castId)
                end)
                "#,
            )
            .unwrap();
        app.world_mut()
            .resource_mut::<PendingCast>()
            .arm(133, Instant::now(), 3_000, true, 55);
        app.world_mut()
            .resource_mut::<SelfCastSends>()
            .push(SelfCastSend {
                spell_id: 133,
                cast_type: cast_type::NORMAL,
                target: 0x63,
                item_id: 0,
            });
        app.world_mut().run_system_once(feed_self_cast).unwrap();

        let seen: Vec<String> = app
            .world()
            .non_send_resource::<UiScript>()
            .eval("return seen")
            .unwrap();
        assert_eq!(
            seen,
            vec!["1/133/0/0x0000000000000063/0/inflight=133".to_string()],
            "success, spellId, castType, the target as a GUID token, itemId — and the handler's \
             own GetCurrentCastingInfo already sees this cast"
        );
        // The queue empties; `last` does not, because GetCastInfo reports the live cast's type
        // and target for as long as the cast runs.
        app.world_mut().run_system_once(feed_self_cast).unwrap();
        let seen: Vec<String> = app
            .world()
            .non_send_resource::<UiScript>()
            .eval("return seen")
            .unwrap();
        assert_eq!(seen.len(), 1, "one commit, one event");
        assert_eq!(
            app.world().resource::<SelfCastSends>().cast_type_for(133),
            cast_type::NORMAL
        );
    }

    /// No VM: the rows go, so the queue cannot grow without bound in a capture or a headless run.
    /// `last` stays, because it is cast state and not a message.
    #[test]
    fn no_vm_drops_the_rows_and_keeps_the_cast_state() {
        let mut app = app();
        app.world_mut().remove_non_send_resource::<UiScript>();
        app.world_mut()
            .resource_mut::<SelfCastSends>()
            .push(SelfCastSend {
                spell_id: 133,
                cast_type: cast_type::ON_SWING,
                target: 0,
                item_id: 0,
            });
        app.world_mut().run_system_once(feed_self_cast).unwrap();
        let sends = app.world().resource::<SelfCastSends>();
        assert!(sends.queue.is_empty());
        assert_eq!(sends.cast_type_for(133), cast_type::ON_SWING);
    }
}

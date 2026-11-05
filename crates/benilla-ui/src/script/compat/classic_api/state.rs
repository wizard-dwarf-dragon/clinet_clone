//! ClassicAPI's `State` namespace: bare globals, no `C_*` table. 1.12's own Lua has no path to
//! any of the posture facts here — no mounted/swim/indoor/falling getter exists on the reference
//! client at all — so these are fed from the engine through [`SelfMovement`]
//! (`script/self_movement.rs`, filled once per tick by `benilla-app`'s
//! `ui_unit::feed_self_movement`), not read off a descriptor field some stock verb already
//! exposes.
//!
//! Not built, each for a stated reason rather than a guess (`docs/ADDON_COMPAT.md` carries the
//! same list):
//! - `IsStealthed`, `GetSheathState`, `IsAssistingRitual`: no engine state tracks any of the three
//!   today; each needs its own new feed, not a binding.
//! - `GetMirrorTimerInfo`, `GetMirrorTimerProgress`: benilla's mirror timers (breath, fatigue) are
//!   event-driven only — `benilla-app`'s `ui_mirror.rs` fires `MIRROR_TIMER_START`/`_PAUSE`/`_STOP`
//!   and keeps no queryable snapshot, which these two getters would need.
//!
//! `Dismount` and `CancelShapeshiftForm` are the two **actions** here, and they were on the list
//! above until 2026-11-05 for a reason that turned out to be answerable: both needed the spell id
//! behind a state the engine reports as a flag or an index, and the player's aura list carries
//! spell ids and nothing about what each aura *is*. The missing half was one derivation —
//! `EffectApplyAuraName` 78 (`SPELL_AURA_MOUNTED`) and 36 (`SPELL_AURA_MOD_SHAPESHIFT`), now on
//! [`crate::script::AuraState`] beside `channeled`, which is derived the same way. With that, each
//! verb is the aura it names cancelled by id, which is exactly what the reference's own right-click
//! on the buff does.
//!
//! They were not optional: our own pfUI port calls both. `pfUI/modules/autoshift.lua:45` answers
//! `ERR_CANT_INTERACT_SHAPESHIFTED` with `if IsMounted() then Dismount() else
//! CancelShapeshiftForm() end`, and grom's 2026-11-05 log carries
//! `attempt to call global 'Dismount' (a nil value)` from exactly there — a port written against
//! verbs this client did not have.

use mlua::Lua;

use crate::script::binding_abi::flag;
use crate::script::Model;

/// Read one posture bool out of the per-tick snapshot, as the number 1 or nil — the shape every
/// 1.12 predicate uses, which an addon tests with `== 1` or `== nil`, never `== true`.
fn posture(lua: &Lua, f: impl FnOnce(&crate::script::SelfMovement) -> bool) -> mlua::Value {
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    flag(f(&model.self_movement))
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    g.set(
        "IsSwimming",
        lua.create_function(|lua, ()| Ok(posture(lua, |m| m.swimming)))?,
    )?;
    g.set(
        "IsMounted",
        lua.create_function(|lua, ()| Ok(posture(lua, |m| m.mounted)))?,
    )?;
    g.set(
        "IsIndoors",
        lua.create_function(|lua, ()| Ok(posture(lua, |m| m.indoors)))?,
    )?;
    // The exact complement of `IsIndoors`: the area pass's bit is one or the other, never neither.
    g.set(
        "IsOutdoors",
        lua.create_function(|lua, ()| Ok(posture(lua, |m| !m.indoors)))?,
    )?;
    g.set(
        "IsFalling",
        lua.create_function(|lua, ()| Ok(posture(lua, |m| m.falling)))?,
    )?;

    // `GetShapeshiftFormID()`: the form index, nil when not shapeshifted — the modern spelling of
    // a fact 1.12 only exposes per-form through `GetShapeshiftForm*`.
    g.set(
        "GetShapeshiftFormID",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let form = model.self_movement.shapeshift_form;
            Ok((form != 0).then_some(i64::from(form)))
        })?,
    )?;

    // `IsInGroup`/`IsInRaid` read the party/raid roster directly, the one authority the stock
    // `GetNumPartyMembers`/`GetNumRaidMembers` (`script/party.rs`) already answer from — not the
    // posture snapshot, so there is only ever one source of truth for group membership.
    g.set(
        "IsInGroup",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(flag(
                !model.party.members.is_empty() || !model.party.raid.is_empty(),
            ))
        })?,
    )?;
    g.set(
        "IsInRaid",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(flag(!model.party.raid.is_empty()))
        })?,
    )?;

    // Dismount() — the mount aura cancelled by spell id. `CMSG_CANCEL_AURA` carries an id, which
    // is why the aura has to be identified rather than merely known to exist.
    //
    // Not gated on [`crate::script::aura::cancel_authorized`], unlike `CancelPlayerBuff`: that
    // gate is the reference's own check inside *that* verb, and this is not that verb. The server
    // makes its own decision about a cancel it is sent, and a mount whose aura is not flagged
    // `AFLAG_CANCELABLE` would otherwise be undismountable with no way to tell why.
    g.set(
        "Dismount",
        lua.create_function(|lua, ()| {
            queue_cancel(lua, |a| a.mount);
            Ok(())
        })?,
    )?;

    // CancelShapeshiftForm() — the same, for the form aura. Vanilla's own way out of a form is to
    // re-cast its spell, which needs the *bar slot*; cancelling the aura needs only the id, and
    // reaches a form the bar does not list.
    g.set(
        "CancelShapeshiftForm",
        lua.create_function(|lua, ()| {
            queue_cancel(lua, |a| a.shapeshift);
            Ok(())
        })?,
    )?;

    Ok(())
}

/// Queue `CMSG_CANCEL_AURA` for the first of the player's auras that `want` accepts; a no-op when
/// none does, as both verbs are when the player is neither mounted nor shifted.
fn queue_cancel(lua: &Lua, want: impl Fn(&crate::script::AuraState) -> bool) {
    let hit = {
        let model = lua.app_data_ref::<Model>().expect("model app_data");
        model
            .auras
            .get("player")
            .and_then(|list| list.iter().find(|a| want(a)).map(|a| a.spell_id))
    };
    if let Some(id) = hit {
        lua.app_data_mut::<Model>()
            .expect("model app_data")
            .cancel_aura_requests
            .push(id);
    }
}

#[cfg(test)]
mod tests {
    use crate::script::{SelfMovement, UiScript};

    #[test]
    fn posture_getters_read_the_fed_snapshot_as_one_or_nil() {
        let mut s = UiScript::new().unwrap();

        // The pre-feed default: everything false, so every getter is nil, never 0.
        assert_eq!(
            s.eval::<Option<i64>>("return IsSwimming()").unwrap(),
            None,
            "nil, not 0 — the 1.12 predicate shape an addon tests with `== nil`"
        );
        assert_eq!(s.eval::<i64>("return IsOutdoors()").unwrap(), 1);

        s.set_self_movement(SelfMovement {
            mouselooking: false,
            swimming: true,
            mounted: true,
            indoors: true,
            falling: false,
            rooted: false,
            moving: false,
            shapeshift_form: 3,
            speed: 0.0,
        });

        assert_eq!(s.eval::<i64>("return IsSwimming()").unwrap(), 1);
        assert_eq!(s.eval::<i64>("return IsMounted()").unwrap(), 1);
        assert_eq!(s.eval::<i64>("return IsIndoors()").unwrap(), 1);
        assert_eq!(
            s.eval::<Option<i64>>("return IsOutdoors()").unwrap(),
            None,
            "the exact complement of IsIndoors"
        );
        assert_eq!(s.eval::<Option<i64>>("return IsFalling()").unwrap(), None);
        assert_eq!(s.eval::<i64>("return GetShapeshiftFormID()").unwrap(), 3);

        // The addon idiom holds: under a Lua boolean neither of these would be true.
        assert!(s.eval::<bool>("return IsSwimming() == 1").unwrap());
        assert!(!s.eval::<bool>("return IsSwimming() == true").unwrap());
    }

    #[test]
    fn shapeshift_form_zero_reads_nil_not_zero() {
        let mut s = UiScript::new().unwrap();
        s.set_self_movement(SelfMovement {
            shapeshift_form: 0,
            ..Default::default()
        });
        assert_eq!(
            s.eval::<Option<i64>>("return GetShapeshiftFormID()")
                .unwrap(),
            None,
            "not shapeshifted is nil, which is what a caller branches on"
        );
    }

    /// `Dismount` and `CancelShapeshiftForm` each cancel the one aura that *is* the state, by
    /// spell id, and neither can be confused for the other or for an ordinary buff. Our pfUI port
    /// calls both from one `if`, which is why they have to be two different ids and not "the first
    /// cancellable buff".
    #[test]
    fn dismount_and_cancel_form_each_cancel_their_own_aura_by_id() {
        use crate::script::AuraState;

        let aura = |spell_id: u32, mount: bool, shapeshift: bool| AuraState {
            spell_id,
            helpful: true,
            cancelable: true,
            count: 1,
            mount,
            shapeshift,
            ..Default::default()
        };
        let mut s = UiScript::new().unwrap();

        // Neither mounted nor shifted: both are silent no-ops, not errors.
        s.set_auras("player", Some(vec![aura(1126, false, false)]));
        s.run("Dismount() CancelShapeshiftForm()").unwrap();
        assert!(
            s.take_cancel_aura_requests().is_empty(),
            "an ordinary buff is neither a mount nor a form"
        );

        // Mounted, in a form, and with a plain buff ahead of both in the list.
        s.set_auras(
            "player",
            Some(vec![
                aura(1126, false, false),
                aura(768, false, true),
                aura(458, true, false),
            ]),
        );
        s.run("Dismount()").unwrap();
        assert_eq!(
            s.take_cancel_aura_requests(),
            vec![458],
            "the mount's spell id, past the buff and the form"
        );
        s.run("CancelShapeshiftForm()").unwrap();
        assert_eq!(
            s.take_cancel_aura_requests(),
            vec![768],
            "the form's own spell id"
        );
    }

    #[test]
    fn group_predicates_read_the_roster_not_the_posture_snapshot() {
        use crate::script::{PartyMemberInfo, PartyState};

        let mut s = UiScript::new().unwrap();
        assert_eq!(s.eval::<Option<i64>>("return IsInGroup()").unwrap(), None);
        assert_eq!(s.eval::<Option<i64>>("return IsInRaid()").unwrap(), None);

        s.set_party(PartyState {
            members: vec![PartyMemberInfo::default()],
            ..Default::default()
        });
        assert_eq!(
            s.eval::<i64>("return IsInGroup()").unwrap(),
            1,
            "a party counts as a group"
        );
        assert_eq!(
            s.eval::<Option<i64>>("return IsInRaid()").unwrap(),
            None,
            "but not as a raid"
        );
    }
}

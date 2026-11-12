//! ClassicAPI's `State` namespace: bare globals, no `C_*` table. 1.12's own Lua has no path to
//! any of the posture facts here — no mounted/swim/indoor/falling getter exists on the reference
//! client at all — so these are fed from the engine through [`SelfMovement`]
//! (`script/self_movement.rs`, filled once per tick by `benilla-app`'s
//! `ui_unit::feed_self_movement`), not read off a descriptor field some stock verb already
//! exposes.
//!
//! **Two return shapes live side by side, as upstream's do.** `IsMounted`, `IsSwimming`,
//! `IsFalling`, `IsStealthed`, `IsInGroup` and `IsInRaid` answer a Lua boolean; `IsIndoors` and
//! `IsOutdoors` answer `1`/nil, the contract SuperWoW set for that pair and ClassicAPI kept.
//!
//! `IsStealthed` and `GetSheathState` are not posture: they read the player's own descriptor
//! (`UNIT_FIELD_BYTES_1`/`_2` out of [`crate::script::UnitState::fields`]), which every unit
//! snapshot already carries.
//!
//! Elsewhere: `GetShapeshiftForm`, `GetMirrorTimerInfo`/`GetMirrorTimerProgress`,
//! `IsAtStableMaster` and `IsPetAttackAction` are Lua over stock verbs and events
//! (`lua/state.lua`). Not built: `IsAssistingRitual`, whose second signal is a `CGPlayer`-local
//! pointer no feed carries, and `IsLoggingOut`/`IsPlayerInWorld` (`docs/ADDON_COMPAT.md`).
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

/// Read one posture bool out of the per-tick snapshot.
fn posture(lua: &Lua, f: impl FnOnce(&crate::script::SelfMovement) -> bool) -> bool {
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    f(&model.self_movement)
}

/// One integer column of the player's own descriptor, 0 when the player has no snapshot or the
/// column is absent.
fn player_field(lua: &Lua, name: &str) -> i64 {
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    model
        .unit("player")
        .and_then(|u| super::unit_fields::int_field(u, name))
        .unwrap_or(0)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    // A boolean: whether `PLAYER_LOGIN` has gone out in this interface. `EventUtil` decides with
    // it between running a login callback now and waiting for the event.
    g.set(
        "IsLoggedIn",
        lua.create_function(|lua, ()| {
            Ok(lua.app_data_ref::<Model>().is_some_and(|m| m.logged_in))
        })?,
    )?;

    g.set(
        "IsSwimming",
        lua.create_function(|lua, ()| Ok(posture(lua, |m| m.swimming)))?,
    )?;
    g.set(
        "IsMounted",
        lua.create_function(|lua, ()| Ok(posture(lua, |m| m.mounted)))?,
    )?;
    // `1`/nil, not a boolean: the pair keeps SuperWoW's contract, where an addon may test
    // `IsIndoors() == 1`.
    g.set(
        "IsIndoors",
        lua.create_function(|lua, ()| Ok(flag(posture(lua, |m| m.indoors))))?,
    )?;
    // The exact complement of `IsIndoors`: the area pass's bit is one or the other, never neither.
    g.set(
        "IsOutdoors",
        lua.create_function(|lua, ()| Ok(flag(posture(lua, |m| !m.indoors))))?,
    )?;
    g.set(
        "IsFalling",
        lua.create_function(|lua, ()| Ok(posture(lua, |m| m.falling)))?,
    )?;

    // IsStealthed(): `UNIT_FIELD_BYTES_1`'s visibility byte carries 0x02 for Stealth and Prowl.
    // A mount sets the same bit, so a mounted player is never stealthed.
    g.set(
        "IsStealthed",
        lua.create_function(|lua, ()| {
            let stealth_bit = player_field(lua, "bytes1") & 0x0200_0000 != 0;
            Ok(stealth_bit && !posture(lua, |m| m.mounted))
        })?,
    )?;

    // GetSheathState() → 1 weapons away, 2 melee drawn, 3 ranged drawn: `UNIT_FIELD_BYTES_2`'s
    // low byte plus one. 1 with no player, and for a byte outside the three states.
    g.set(
        "GetSheathState",
        lua.create_function(|lua, ()| {
            let sheath = player_field(lua, "bytes2") & 0xFF;
            Ok(if sheath > 2 { 1 } else { sheath + 1 })
        })?,
    )?;

    // `GetShapeshiftFormID()`: the `SpellShapeshiftForm.dbc` row of the active form, 0 when not
    // shapeshifted — a number either way, so `GetShapeshiftFormID() == 0` is the unshifted test.
    g.set(
        "GetShapeshiftFormID",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(i64::from(model.self_movement.shapeshift_form))
        })?,
    )?;

    // `IsInGroup`/`IsInRaid` read the party/raid roster directly, the one authority the stock
    // `GetNumPartyMembers`/`GetNumRaidMembers` (`script/party.rs`) already answer from — not the
    // posture snapshot, so there is only ever one source of truth for group membership.
    //
    // Both take an optional `groupType` (`Enum.PartyCategory`) and ignore it: 1.12 has one kind
    // of group.
    g.set(
        "IsInGroup",
        lua.create_function(|lua, _: mlua::MultiValue| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(!model.party.members.is_empty() || !model.party.raid.is_empty())
        })?,
    )?;
    g.set(
        "IsInRaid",
        lua.create_function(|lua, _: mlua::MultiValue| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(!model.party.raid.is_empty())
        })?,
    )?;

    // GetPVPDesired(): the preference the player set with `TogglePVP`, which outlives the flag's
    // five-minute run-off and is false while the flag is up only because of a fight.
    g.set(
        "GetPVPDesired",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model.pvp_desired)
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
    fn posture_getters_read_the_fed_snapshot_in_each_ones_own_shape() {
        let mut s = UiScript::new().unwrap();

        // The pre-feed default: everything false.
        assert!(s.eval::<bool>("return IsSwimming() == false").unwrap());
        assert!(s.eval::<bool>("return IsMounted() == false").unwrap());
        assert!(s.eval::<bool>("return IsFalling() == false").unwrap());
        assert_eq!(
            s.eval::<Option<i64>>("return IsIndoors()").unwrap(),
            None,
            "the indoor pair is 1/nil, SuperWoW's contract"
        );
        assert_eq!(s.eval::<i64>("return IsOutdoors()").unwrap(), 1);

        s.set_self_movement(SelfMovement {
            swimming: true,
            mounted: true,
            indoors: true,
            shapeshift_form: 3,
            ..Default::default()
        });

        assert!(s.eval::<bool>("return IsSwimming() == true").unwrap());
        assert!(s.eval::<bool>("return IsMounted() == true").unwrap());
        assert!(s.eval::<bool>("return IsFalling() == false").unwrap());
        assert_eq!(s.eval::<i64>("return IsIndoors()").unwrap(), 1);
        assert_eq!(
            s.eval::<Option<i64>>("return IsOutdoors()").unwrap(),
            None,
            "the exact complement of IsIndoors"
        );
        assert_eq!(s.eval::<i64>("return GetShapeshiftFormID()").unwrap(), 3);
    }

    #[test]
    fn shapeshift_form_zero_reads_the_number_zero() {
        let mut s = UiScript::new().unwrap();
        s.set_self_movement(SelfMovement {
            shapeshift_form: 0,
            ..Default::default()
        });
        assert!(
            s.eval::<bool>("return GetShapeshiftFormID() == 0").unwrap(),
            "the unshifted test an addon writes is `== 0`, which nil fails"
        );
    }

    /// The two descriptor getters: the stealth bit of `bytes1` (which a mount also sets) and the
    /// sheath byte of `bytes2`, one-based.
    #[test]
    fn stealth_and_sheath_read_the_players_own_descriptor() {
        use crate::script::{RecValue, UnitState};

        let player = |bytes1: i64, bytes2: i64| UnitState {
            exists: true,
            fields: vec![
                ("bytes1", RecValue::Int(bytes1)),
                ("bytes2", RecValue::Int(bytes2)),
            ],
            ..Default::default()
        };
        let mut s = UiScript::new().unwrap();
        // No player object at all: not stealthed, weapons away.
        assert!(s.eval::<bool>("return IsStealthed() == false").unwrap());
        assert_eq!(s.eval::<i64>("return GetSheathState()").unwrap(), 1);

        s.set_unit("player", Some(player(0x0200_0000, 1)));
        assert!(s.eval::<bool>("return IsStealthed() == true").unwrap());
        assert_eq!(s.eval::<i64>("return GetSheathState()").unwrap(), 2);

        s.set_unit("player", Some(player(0, 2)));
        assert!(s.eval::<bool>("return IsStealthed() == false").unwrap());
        assert_eq!(s.eval::<i64>("return GetSheathState()").unwrap(), 3);

        // A mount raises the same visibility bit; it is not stealth.
        s.set_unit("player", Some(player(0x0200_0000, 7)));
        s.set_self_movement(SelfMovement {
            mounted: true,
            ..Default::default()
        });
        assert!(s.eval::<bool>("return IsStealthed() == false").unwrap());
        assert_eq!(
            s.eval::<i64>("return GetSheathState()").unwrap(),
            1,
            "a byte outside the three states reads as put away"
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
        assert!(s.eval::<bool>("return IsInGroup() == false").unwrap());
        assert!(s.eval::<bool>("return IsInRaid() == false").unwrap());

        s.set_party(PartyState {
            members: vec![PartyMemberInfo::default()],
            ..Default::default()
        });
        assert!(
            s.eval::<bool>("return IsInGroup() == true").unwrap(),
            "a party counts as a group"
        );
        assert!(
            s.eval::<bool>("return IsInGroup(Enum.PartyCategory.Home) == true")
                .unwrap(),
            "the group type is accepted and ignored"
        );
        assert!(
            s.eval::<bool>("return IsInRaid() == false").unwrap(),
            "but not as a raid"
        );
    }

    #[test]
    fn pvp_desired_is_the_fed_preference_as_a_boolean() {
        let mut s = UiScript::new().unwrap();
        assert!(s.eval::<bool>("return GetPVPDesired() == false").unwrap());
        s.set_pvp_desired(true);
        assert!(s.eval::<bool>("return GetPVPDesired() == true").unwrap());
    }
}

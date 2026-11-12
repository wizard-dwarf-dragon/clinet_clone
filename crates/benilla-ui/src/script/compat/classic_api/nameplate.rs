//! ClassicAPI's `NamePlate` namespace (`C_NamePlate`): the modern way an addon finds a nameplate,
//! over the plate pool benilla already drives (`script/nameplate.rs`'s `NamePlates`, fed by
//! `benilla-app`'s `vplates.rs`). Signatures are from the upstream repo's own `docs/API.md`
//! (fetched 2026-10-05), not from memory.
//!
//! The GUID↔frame mapping these need already existed for SuperWoW's `frame:GetName(1)`
//! (`NamePlates::guid_for_frame`); this adds its two inverses, `live` and `frame_for_guid`.
//!
//! `GetNamePlateForUnit`'s argument is, in every real call site, the `nameplate<N>` token the
//! `NAME_PLATE_UNIT_ADDED`/`_REMOVED` events carry (pfUI's module passes `arg1` straight into it at
//! six sites). Those tokens, their slot assignment and the three events all live in
//! `script/nameplate.rs` — see [`crate::script::nameplate`]'s header and `NamePlates::token_slots`;
//! nothing in *this* file is token-aware, it only resolves whatever `Model::unit` answers.
//!
//! One deviation worth stating: modern WoW hands back a *container* frame whose `.UnitFrame`
//! child is the plate, because its nameplates are driven by FrameXML. benilla's plates are engine
//! frames with no such wrapper, so these return the plate frame itself — the thing an addon
//! actually wants to anchor to or read. An addon reaching for `plate.UnitFrame` finds nil rather
//! than a fake child, which is the honest shape for this client.
//!
//! GUIDs are the same 16-hex-digit opaque tokens the rest of `compat/` uses
//! (`script/unit/mod.rs`'s `guid_token`/`token_guid`), so a GUID from `UnitGUID`, `UnitExists`'s
//! SuperWoW second return, or `GetNamePlateGUIDs` is accepted by any of them.

use mlua::{Lua, Table, Value};

use crate::script::object::frame_wrapper;
use crate::script::unit::{guid_token, token_guid};
use crate::script::Model;

/// A plate's Lua frame value, by the arena id its handle maps to. Shared with SuperWoW's
/// `UnitNameplate` (`compat/superwow.rs`), which is the same lookup under the older name — one
/// wrapper, so the two cannot hand back different objects for one plate.
pub(in crate::script::compat) fn plate_frame(
    lua: &Lua,
    frame: crate::widget::FrameHandle,
) -> mlua::Result<Table> {
    let id = lua
        .app_data_mut::<Model>()
        .expect("model app_data")
        .frame_id(frame);
    frame_wrapper(lua, id)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // GetNamePlates([includeForbidden]) → an array of the live plate frames, pool order. 1.12 has
    // no "forbidden" frame concept (that is modern's protected-frame split), so the argument is
    // accepted and ignored rather than refused: a caller passing it gets every plate either way.
    t.set(
        "GetNamePlates",
        lua.create_function(|lua, _include_forbidden: Option<Value>| {
            let live = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                model.nameplates.live()
            };
            let out = lua.create_table()?;
            for (i, (frame, _)) in (1..).zip(live) {
                out.set(i, plate_frame(lua, frame)?)?;
            }
            Ok(out)
        })?,
    )?;

    // GetNamePlateGUIDs() → the same list as GUID strings, same order, so an addon can pair the
    // two by index.
    t.set(
        "GetNamePlateGUIDs",
        lua.create_function(|lua, ()| {
            let live = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                model.nameplates.live()
            };
            let out = lua.create_table()?;
            for (i, (_, guid)) in (1..).zip(live) {
                out.set(i, guid_token(guid))?;
            }
            Ok(out)
        })?,
    )?;

    // GetNamePlateForUnit(unitToken) → the plate for whatever that token names, nil when the unit
    // has no plate up (every unit while nameplates are off). Resolves through `Model::unit`, so
    // SuperWoW's extended grammar (a raw GUID, `markN`, `<token>owner`) works as a token here too.
    t.set(
        "GetNamePlateForUnit",
        lua.create_function(|lua, token: Option<String>| {
            let frame = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                token
                    .as_deref()
                    .and_then(|t| model.unit(t))
                    .map(|u| u.guid)
                    .filter(|g| *g != 0)
                    .and_then(|g| model.nameplates.frame_for_guid(g))
            };
            match frame {
                Some(frame) => Ok(Some(plate_frame(lua, frame)?)),
                None => Ok(None),
            }
        })?,
    )?;

    // GetNamePlateForGUID(guidString) → the same by GUID. A string that is not one of our GUID
    // tokens is nil, not a raise.
    t.set(
        "GetNamePlateForGUID",
        lua.create_function(|lua, guid: Option<String>| {
            let frame = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                guid.as_deref()
                    .and_then(token_guid)
                    .and_then(|g| model.nameplates.frame_for_guid(g))
            };
            match frame {
                Some(frame) => Ok(Some(plate_frame(lua, frame)?)),
                None => Ok(None),
            }
        })?,
    )?;

    Ok(t)
}

#[cfg(test)]
mod tests {
    use crate::script::{PlateFeed, PlateGeometry, PlateState, UiScript, UnitState};

    const TARGET_GUID: u64 = 0xdead_beef;
    const OTHER_GUID: u64 = 0x1234;

    /// A plate and the snapshot its `nameplate<N>` token answers from, both naming the same unit —
    /// the pairing [`PlateFeed`] exists to make unbreakable.
    fn plate(key: u64, name: &str) -> PlateFeed {
        PlateFeed {
            state: PlateState {
                key,
                top_centre: (0.0, 0.0),
                health: 50.0,
                max_health: 100.0,
                bar_colour: [1.0, 0.0, 0.0],
                name: name.to_string(),
                level: Some(60),
                skull: false,
                level_colour: [1.0, 1.0, 1.0],
                raid_icon: None,
                alpha: 1.0,
                lit: false,
                hovered: false,
            },
            unit: UnitState {
                exists: true,
                has_object: true,
                guid: key,
                name: Some(name.to_string()),
                health: 50,
                max_health: 100,
                level: 60,
                ..Default::default()
            },
            unit_target: None,
        }
    }

    /// Plate geometry is all layout numbers, none of which these four functions read — any
    /// self-consistent set lays the pool out.
    const GEOMETRY: PlateGeometry = PlateGeometry {
        width: 110.0,
        height: 36.0,
        bar_off_x: 4.0,
        bar_off_y: 4.0,
        bar_width: 102.0,
        bar_height: 10.0,
        level_off_x: 4.0,
        level_off_y: 4.0,
        skull_size: 14.0,
        raid_size: 20.0,
        name_height: 10.0,
        level_height: 9.0,
        shadow_offset: 1.0,
    };

    /// Two plates up, with the target's unit token pointing at one of them. The `WorldFrame` is
    /// what `sync_nameplates` hangs plates off — without one it returns early and the pool stays
    /// empty, the same fixture `script/tests/nameplate.rs` builds.
    fn script() -> UiScript {
        let mut s = UiScript::new().unwrap();
        s.set_screen_size(1024.0, 768.0);
        s.run(r#"WorldFrame = CreateFrame("WorldFrame", "WorldFrame") WorldFrame:SetAllPoints()"#)
            .unwrap();
        s.resolve();
        s.sync_nameplates(
            GEOMETRY,
            &[plate(TARGET_GUID, "Boar"), plate(OTHER_GUID, "Wolf")],
        );
        s.resolve();
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                guid: TARGET_GUID,
                ..Default::default()
            }),
        );
        s
    }

    #[test]
    fn get_name_plates_and_guids_agree_by_index() {
        let s = script();
        assert_eq!(
            s.eval::<i64>("return table.getn(C_NamePlate.GetNamePlates())")
                .unwrap(),
            2
        );
        let guids = s
            .eval::<Vec<String>>("return C_NamePlate.GetNamePlateGUIDs()")
            .unwrap();
        assert_eq!(guids.len(), 2);
        assert!(
            guids.iter().all(|g| g.len() == 18 && g.starts_with("0x")),
            "16-hex-digit tokens, the same shape UnitGUID hands out: {guids:?}"
        );

        // The two lists pair by index: each frame's own GUID is the one at its position.
        assert!(s
            .eval::<bool>(
                r#"local frames = C_NamePlate.GetNamePlates()
                   local guids = C_NamePlate.GetNamePlateGUIDs()
                   for i = 1, table.getn(frames) do
                       if C_NamePlate.GetNamePlateForGUID(guids[i]) ~= frames[i] then
                           return false
                       end
                   end
                   return true"#
            )
            .unwrap());

        // The forbidden-frames argument is accepted and changes nothing.
        assert_eq!(
            s.eval::<i64>("return table.getn(C_NamePlate.GetNamePlates(true))")
                .unwrap(),
            2
        );
    }

    #[test]
    fn for_unit_resolves_through_the_token_and_for_guid_through_the_token_string() {
        let s = script();
        let by_unit = s
            .eval::<bool>(r#"return C_NamePlate.GetNamePlateForUnit("target") ~= nil"#)
            .unwrap();
        assert!(by_unit, "the target's plate is up");

        // Both reads name the same frame.
        assert!(s
            .eval::<bool>(
                r#"local g = UnitGUID("target")
                   return C_NamePlate.GetNamePlateForUnit("target")
                       == C_NamePlate.GetNamePlateForGUID(g)"#
            )
            .unwrap());

        // A token naming nothing, and a GUID with no plate, are nil rather than a raise.
        assert!(s
            .eval::<bool>(r#"return C_NamePlate.GetNamePlateForUnit("pet") == nil"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return C_NamePlate.GetNamePlateForGUID("000000000000ffff") == nil"#)
            .unwrap());
        assert!(
            s.eval::<bool>(r#"return C_NamePlate.GetNamePlateForGUID("not a guid") == nil"#)
                .unwrap(),
            "a string that is not one of our tokens is nil, not a raise"
        );
    }

    /// SuperWoW's `UnitNameplate("unit")` is this same lookup under the older name, and hands
    /// back the **same object** — an addon that feature-detects one and falls back to the other
    /// must not get two different frames for one plate.
    #[test]
    fn unit_nameplate_is_the_same_frame_as_the_namespaced_getter() {
        let s = script();
        assert!(s
            .eval::<bool>(
                r#"return UnitNameplate("target") ~= nil
                   and UnitNameplate("target") == C_NamePlate.GetNamePlateForUnit("target")"#
            )
            .unwrap());
        assert!(
            s.eval::<bool>(r#"return UnitNameplate("pet") == nil"#)
                .unwrap(),
            "a unit with no plate up is nil, not a raise"
        );
        assert!(
            s.eval::<bool>("return UnitNameplate() == nil").is_err(),
            "the DLL's usage line, not a nil"
        );
    }

    #[test]
    fn retiring_the_plates_empties_the_lists() {
        let mut s = script();
        s.retire_nameplates();
        assert_eq!(
            s.eval::<i64>("return table.getn(C_NamePlate.GetNamePlates())")
                .unwrap(),
            0
        );
        assert_eq!(
            s.eval::<i64>("return table.getn(C_NamePlate.GetNamePlateGUIDs())")
                .unwrap(),
            0
        );
        assert!(
            s.eval::<bool>(r#"return C_NamePlate.GetNamePlateForUnit("target") == nil"#)
                .unwrap(),
            "a retired plate answers for no unit"
        );
    }
}

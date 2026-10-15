//! VanillaHelpers.dll compatibility — **this install's build**, which differs from upstream
//! `isfir/VanillaHelpers`'s published docs (those describe texture-resolution and allocator
//! patches, none of which apply to a from-scratch engine). The two functions here come from this
//! specific binary's own embedded usage strings:
//!
//! ```text
//! Usage: SetObjectTypeBlip(type [, texture [, scale]])
//! Usage: SetUnitBlip(unit [, texture [, scale]])
//! ```
//!
//! Inferred, not confirmed (`docs/ADDON_COMPAT.md`): the argument *names* are the binary's own,
//! but what "type" indexes and what a bare one-argument call does are not published. Read here as
//! "retarget this blip's art": one argument clears any override, two or three set it. 1.12 has no
//! generic per-unit minimap blip at all — only party members, tracked/quest dots and landmarks —
//! so `SetUnitBlip` lands on the party dots and `SetObjectTypeBlip` on the landmark icons, the
//! two emitters whose art is addressable per-row.

use mlua::{Lua, Value};

use crate::script::{BlipOverrideKey, BlipOverrideRequest, Model};

impl crate::script::UiScript {
    /// Drain the queued blip overrides, in call order; the app folds them into its own override
    /// map. Pairs with `take_*` everywhere else in `compat/`.
    pub fn take_blip_overrides(&mut self) -> Vec<BlipOverrideRequest> {
        std::mem::take(&mut self.model_mut().blip_overrides)
    }
}

/// `texture` absent means "clear the override"; an empty string counts as absent, since a blip
/// with no art is never what a caller wants.
fn override_of(
    key: BlipOverrideKey,
    texture: Option<String>,
    scale: Option<f32>,
) -> BlipOverrideRequest {
    BlipOverrideRequest {
        key,
        texture: texture.filter(|t| !t.is_empty()).unwrap_or_default(),
        scale,
    }
}

pub(in crate::script) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    // SetUnitBlip(unit [, texture [, scale]]): keyed by the unit's GUID, resolved from its token
    // at call time (the same `Model::unit` resolution every other GUID-keyed `compat/` function
    // uses, so SuperWoW's own raw-GUID and `mark1`-style tokens work here too). A token naming
    // nothing live is a silent no-op, as a blip for an absent unit has nothing to retarget.
    g.set(
        "SetUnitBlip",
        lua.create_function(
            |lua, (token, texture, scale): (Option<String>, Option<String>, Option<f32>)| {
                let guid = {
                    let model = lua.app_data_ref::<Model>().expect("model app_data");
                    token
                        .as_deref()
                        .and_then(|t| model.unit(t))
                        .map(|u| u.guid)
                        .filter(|g| *g != 0)
                };
                if let Some(guid) = guid {
                    let req = override_of(BlipOverrideKey::Unit(guid), texture, scale);
                    lua.app_data_mut::<Model>()
                        .expect("model app_data")
                        .blip_overrides
                        .push(req);
                }
                Ok(())
            },
        )?,
    )?;

    // SetObjectTypeBlip(type [, texture [, scale]]): "type" read as the landmark's `AreaPOI` icon
    // id, the only per-landmark key this client already carries. A non-numeric first argument is a
    // silent no-op rather than a raise: the real binary's behaviour on one is unknown, and
    // refusing loudly would be a guess in the other direction.
    g.set(
        "SetObjectTypeBlip",
        lua.create_function(
            |lua, (kind, texture, scale): (Value, Option<String>, Option<f32>)| {
                if let Some(kind) = lua.coerce_number(kind)?.filter(|n| *n >= 0.0) {
                    let req = override_of(BlipOverrideKey::ObjectType(kind as u32), texture, scale);
                    lua.app_data_mut::<Model>()
                        .expect("model app_data")
                        .blip_overrides
                        .push(req);
                }
                Ok(())
            },
        )?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::{BlipOverrideKey, UiScript, UnitState};

    #[test]
    fn set_unit_blip_queues_by_resolved_guid_and_skips_an_absent_unit() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                guid: 77,
                ..Default::default()
            }),
        );

        s.run(r#"SetUnitBlip("target", "Interface\\Minimap\\Blip", 1.5)"#)
            .unwrap();
        s.run(r#"SetUnitBlip("pet", "Interface\\Minimap\\Other")"#)
            .unwrap();

        let queued = s.take_blip_overrides();
        assert_eq!(queued.len(), 1, "the absent pet queued nothing");
        assert!(matches!(queued[0].key, BlipOverrideKey::Unit(77)));
        assert_eq!(queued[0].texture, "Interface\\Minimap\\Blip");
        assert_eq!(queued[0].scale, Some(1.5));
        assert!(
            s.take_blip_overrides().is_empty(),
            "the drain empties the queue"
        );
    }

    #[test]
    fn set_object_type_blip_takes_a_numeric_type_and_ignores_anything_else() {
        let mut s = UiScript::new().unwrap();
        s.run(r#"SetObjectTypeBlip(7, "Interface\\Minimap\\Poi")"#)
            .unwrap();
        s.run(r#"SetObjectTypeBlip("not a type", "x")"#).unwrap();

        let queued = s.take_blip_overrides();
        assert_eq!(queued.len(), 1);
        assert!(matches!(queued[0].key, BlipOverrideKey::ObjectType(7)));
        assert_eq!(queued[0].scale, None, "no scale leaves the baked-in size");
    }

    #[test]
    fn a_bare_call_queues_an_empty_texture_which_the_app_reads_as_a_clear() {
        let mut s = UiScript::new().unwrap();
        s.run("SetObjectTypeBlip(3)").unwrap();
        let queued = s.take_blip_overrides();
        assert_eq!(queued.len(), 1);
        assert!(queued[0].texture.is_empty());
    }
}

//! The spyglass zoom, `SPELL_AURA_FAR_SIGHT` (aura 76): a client-local camera override, unlike the
//! server's `SPELL_AURA_BIND_SIGHT` far sight ([`super::view_subject`]), so no packet carries it.
//! For the local player only (`0x5fa6d0`), the aura watcher `0x604d00` routes to `0x5ff350` (add)
//! and `0x612320` (remove), which match each effect's `EffectApplyAuraName` (`SpellRec+0x16c`)
//! against 76 and call `0x50d320(camera, EffectMiscValue[i])`: first person, locked (camera flag
//! `0x8` makes `SetCameraView` return early), with `[camera+0x40] = n × π/180`; removal restores
//! `π/2` and unlocks. The Ornate Spyglass (item 5507, spell 12883) passes 15, a 6× zoom.
//!
//! The ratio is applied, not the degrees: `[camera+0x40]` defaults to 90°, while our [`CAM_FOVY`]
//! is the effective vertical field of view, 45° against the reference's measured 44.1°.
//!
//! **SuperWoW's `FoV` CVar rides the same ratio** ([`CameraFov`]), because it is the same field:
//! the mod's documented default is `1.57`, which is π/2 — the reference's own `[camera+0x40]`
//! default of 90° in radians. That identity is what this file's `REFERENCE_DEFAULT_DEGREES`
//! denominator already encodes, and it settles the question `docs/ADDON_COMPAT.md` held the row
//! back over: `FoV` is not a vertical field of view to be reconciled with 45°, it is the
//! reference's camera field, and shipping upstream's own default changes this client's lens by
//! exactly nothing. The two compose by multiplication, which is what the spyglass already means —
//! "a 6× zoom off whatever our normal FOV is", not a literal 15°.

use bevy::camera::{PerspectiveProjection, Projection};
use bevy::prelude::*;

use crate::net::{ObjectStore, SelfPlayer};
use crate::ui_action::Spells;
use benilla_world::view::{WorldCamera, CAM_FOVY};

/// `0x4c`, the aura name the reference's effect walk matches.
const SPELL_AURA_FAR_SIGHT: u32 = 76;

/// The reference's unzoomed `[camera+0x40]` in degrees (`π/2`, its constructor's value at
/// `0x50a706`), used only as a denominator.
const REFERENCE_DEFAULT_DEGREES: f32 = 90.0;

/// SuperWoW's `FoV`, as a fraction of the reference's own `[camera+0x40]` default: the CVar's
/// radians over π/2, so upstream's documented `1.57` is 1.0 and the lens does not move.
///
/// Clamped to SuperAPI's own slider bounds (0.1 to 3.14, `SuperAPIOptions.lua:103-105`), which is
/// also the widest range the mod's UI can produce. Upstream's panel says "Requires UI Reload";
/// this one is live, which is a strict improvement and the only deviation in the row.
#[derive(Resource)]
pub(crate) struct CameraFov(pub(crate) f32);

impl Default for CameraFov {
    fn default() -> Self {
        Self(1.0)
    }
}

/// `FoV`'s own observer: the CVar's radians over the reference's π/2.
pub(crate) fn on_cvar(ev: On<crate::cvars::CvarChanged>, mut fov: ResMut<CameraFov>) {
    if ev.key() == "fov" {
        fov.0 = ev.num().clamp(FOV_MIN, FOV_MAX) / std::f32::consts::FRAC_PI_2;
    }
}

/// SuperAPI's slider bounds for `FoV`, in radians. Its own top is the literal `3.14`, which is
/// π to two places — written as the constant because clippy refuses the literal, and the
/// difference (0.0016 rad, a thousandth of the range) is below the slider's own 0.05 step.
const FOV_MIN: f32 = 0.1;
const FOV_MAX: f32 = std::f32::consts::PI;

/// The held scope as a fraction of the normal field of view. `None` is no override;
/// `Some(1.0)` would still lock first person.
#[derive(Resource, Default)]
pub(crate) struct ScopedView {
    pub(crate) zoom: Option<f32>,
}

impl ScopedView {
    /// While a scope is held the camera is locked in first person.
    pub(crate) fn active(&self) -> bool {
        self.zoom.is_some()
    }
}

/// Drives the projection from aura 76 in our own aura slots only, as the reference gates it: the
/// aura field is public, so another player's spyglass must not zoom ours.
pub(super) fn apply_scoped_view(
    self_q: Query<&ObjectStore, With<SelfPlayer>>,
    spells: Option<Res<Spells>>,
    mut scoped: ResMut<ScopedView>,
    fov: Res<CameraFov>,
    mut projections: Query<&mut Projection, With<WorldCamera>>,
) {
    let catalog = spells.as_ref().map(|s| &s.catalog);
    scoped.zoom = self_q
        .single()
        .ok()
        .zip(catalog)
        .and_then(|(store, catalog)| {
            store.0.unit_auras().find_map(|slot| {
                let rec = catalog.get(slot.spell_id)?;
                (0..3).find_map(|i| {
                    // The reference reads the misc value from the aura name's own effect index.
                    (rec.effect_apply_aura[i] == SPELL_AURA_FAR_SIGHT)
                        .then(|| rec.effect_misc_value[i] as f32)
                })
            })
        })
        // A zero misc value is the reference's own "restore" argument, not a zero-width view.
        .filter(|&deg| deg > 0.0)
        .map(|deg| deg / REFERENCE_DEFAULT_DEGREES);

    let Ok(mut projection) = projections.single_mut() else {
        return;
    };
    // The base lens times the scope, in that order: `FoV` moves what "normal" means and the
    // spyglass is a ratio off normal, so they multiply.
    let want = CAM_FOVY * fov.0 * scoped.zoom.unwrap_or(1.0);
    if let Projection::Perspective(PerspectiveProjection { fov, .. }) = &mut *projection {
        if (*fov - want).abs() > f32::EPSILON {
            *fov = want;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SuperWoW's `FoV` is the reference's own `[camera+0x40]` as a ratio, so **upstream's own
    /// documented default leaves the lens exactly where it is** — the fact that un-blocked the
    /// row — and the spyglass still zooms by its 6× off whatever the base became.
    #[test]
    fn the_fov_cvar_is_a_ratio_whose_upstream_default_is_a_no_op() {
        use std::f32::consts::FRAC_PI_2;

        // The mod's documented default, through the observer's own arithmetic.
        let ratio = |radians: f32| radians.clamp(FOV_MIN, FOV_MAX) / FRAC_PI_2;
        assert!(
            (ratio(1.57) - 1.0).abs() < 0.005,
            "1.57 is the reference's 90 degrees in radians: a ratio of one"
        );
        assert_eq!(CameraFov::default().0, 1.0, "and the resource agrees");
        assert!(
            (CAM_FOVY * ratio(1.57) - CAM_FOVY).abs() < 1e-3,
            "so an untouched client renders through exactly the lens it did before"
        );

        // A player who widens it gets a wider lens, clamped to SuperAPI's own slider bounds.
        assert!(
            ratio(FOV_MAX) > 1.99 && ratio(FOV_MAX) < 2.01,
            "the slider's top is very nearly a doubling, since its own max is very nearly pi"
        );
        assert_eq!(ratio(99.0), ratio(FOV_MAX), "clamped, not unbounded");
        assert_eq!(
            ratio(0.0),
            ratio(FOV_MIN),
            "and a zero is not a zero-width view"
        );

        // The two compose: the spyglass is a ratio off whatever `FoV` made normal.
        let scoped = 15.0 / REFERENCE_DEFAULT_DEGREES;
        let wide = CAM_FOVY * ratio(FOV_MAX) * scoped;
        assert!(
            (wide - CAM_FOVY * ratio(FOV_MAX) / 6.0).abs() < 1e-6,
            "a 6x zoom off the WIDENED base, not off 45 degrees"
        );
    }

    #[test]
    fn the_spyglass_narrows_our_own_field_of_view_six_fold() {
        let scoped = ScopedView {
            zoom: Some(15.0 / REFERENCE_DEFAULT_DEGREES),
        };
        let fov = CAM_FOVY * scoped.zoom.unwrap();
        assert!(
            (fov - CAM_FOVY / 6.0).abs() < 1e-6,
            "the spyglass is a 6x zoom off whatever our normal FOV is, not a literal 15 degrees"
        );
        assert!(
            (fov.to_degrees() - 7.5).abs() < 1e-4,
            "…which lands at 7.5 degrees vertical for our 45 degree default, not 15"
        );
        assert!(scoped.active());

        let none = ScopedView { zoom: None };
        assert_eq!(
            CAM_FOVY * none.zoom.unwrap_or(1.0),
            CAM_FOVY,
            "unscoped restores OUR default, never the reference's stored 90"
        );
        assert!(!none.active());
    }
}

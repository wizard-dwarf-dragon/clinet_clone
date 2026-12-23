//! The per-instance `MeshTag` channel: the one home of its bit layout and its writer protocol.
//!
//! Every `WowModelMaterial` submesh carries a Bevy `MeshTag`, a `u32` the shader reads per
//! instance (`wow_model.wgsl`). One layout, whatever the material:
//!
//! - Bit 31 ([`HIGHLIGHT_BIT`]): the hover/target highlight.
//! - Bit 30 ([`INTERIOR_FOG_BIT`]): fog with the interior triple instead of the scene fog.
//! - Rig field (bits 19..=29): the instance slot into the shared buffer's slot-keyed regions, `0`
//!   for none. The vertex stage reads the skin palette with it ([`crate::rig_palette`]) only under
//!   `WOW_RIG_SKIN`, which comes from the mesh's own joints; the fragment stage reads the body tint
//!   ([`crate::instance_tint`]) for every part. Every part carries its unit's slot, so a tinted
//!   unit tints whole (an attached model inherits its parent CM2's colours, `0x714000`); worn gear
//!   owns a rider slot and takes the tint and the straddle waterline through its `ParentModel`
//!   chain. Written once at spawn ([`rig_bits`]) and carried by every writer but [`with_rig`].
//!   11 bits ⇔ [`MAX_RIG_SLOTS`] concurrent instances.
//! - Bits 6..=18: free.
//! - Alpha (bits 0..=5): the fade alpha as a 6-bit fraction (`63` = opaque), multiplying the
//!   cutout alpha. A whole payload of `0` is the untagged, opaque sentinel, so the alpha field is
//!   never legitimately `0`: a true zero alpha writes `1` (≈0, invisible) instead ([`alpha_bits`]).
//!
//! A new payload writer claims free bits through a typed accessor here, never a whole-payload
//! convention of its own. Bit 31's one writer, `target::highlight::apply_highlight`, runs in
//! `PostUpdate` after the `Update` payload writers, which drop the flag, and re-asserts it.

/// Bit 31: the hover/target model-brighten flag, the reference's per-model highlight emissive
/// (`SetHighlight` `0x614550` writes the config RGB into the CM2), added to the lighting sum.
pub const HIGHLIGHT_BIT: u32 = 0x8000_0000;

/// Bit 30: fog with the interior triple (shared-light rows 18-19, the camera-crossfaded MFOG)
/// instead of the scene fog. Its owners set it when the model stands in a WMO interior (the
/// reference's per-unit classification `0x71c110`, collector `+0x184`, lane by `[node+0xc]&2`) and
/// its room is on the camera's `[0xca7f00]` chain this frame (`[P+0x98] != 0`). With the camera
/// outside, the interior triple equals the scene's (the crossfade at `t = 0`).
pub(crate) const INTERIOR_FOG_BIT: u32 = 0x4000_0000;

/// Bits 0..=5: the fade alpha as a 6-bit fraction (`63` = opaque).
const ALPHA_MASK: u32 = 0x0000_003f;
const ALPHA_MAX: f32 = 63.0;
/// Bits 19..=29: the rig slot, `0` for none.
const RIG_MASK: u32 = 0x3ff8_0000;
const RIG_SHIFT: u32 = 19;
/// The 11-bit rig field's slot count, slot 0 (none) included; `crate::rig_palette` sizes to it.
pub const MAX_RIG_SLOTS: usize = 1 << 11;

/// The spawn tag of an authored indoor prop's batch (an interior MODD prop, which says it is
/// indoors through its material): opaque, with [`INTERIOR_FOG_BIT`] set.
/// `apply_model_visibility` rewrites that bit every frame for room-bound WMO content; a prop no
/// group's MODR references has no `WmoGroupVis` and keeps it set (the reference never
/// instantiates such a prop).
pub(crate) fn interior_prop_tag() -> u32 {
    INTERIOR_FOG_BIT | alpha_bits(1.0)
}

/// The alpha field a whole-payload rewrite carries, the untagged `0` (which [`alpha_bits`] never
/// writes) made opaque: it lets the classifier rewrite a part mid-fade.
fn carried_alpha(tag: u32) -> u32 {
    match tag & ALPHA_MASK {
        0 => ALPHA_MASK,
        a => a,
    }
}

/// Rewrites a tag for the classifier's verdict: the rig and alpha fields stay, and the part is fogged as
/// the room it stands in (`fog`) or as the scene.
pub(crate) fn with_verdict(tag: u32, fog: bool) -> u32 {
    with_interior_fog((tag & RIG_MASK) | carried_alpha(tag), fog)
}

/// **A spawned part's initial `MeshTag`** — its rig slot and its starting render alpha, the two
/// fields every spawner sets and the only two it may. The fog and highlight flags belong to writers that run later and read-modify-write.
///
/// `rig_slot` is `0` for an unskinned part — [`crate::rig_palette`] never allocates slot 0.
pub fn spawn_tag(rig_slot: u16, alpha: f32) -> u32 {
    rig_bits(rig_slot) | alpha_bits(alpha)
}

/// A spawn tag's rig field; slot `0`, no rig, is never allocated by [`crate::rig_palette`].
pub fn rig_bits(slot: u16) -> u32 {
    debug_assert!((slot as usize) < MAX_RIG_SLOTS);
    u32::from(slot) << RIG_SHIFT
}

/// Read back a tag's rig field (`0` = not skinned).
pub fn rig_of(tag: u32) -> u16 {
    ((tag & RIG_MASK) >> RIG_SHIFT) as u16
}

/// Rewrites the rig field alone: the lazy-rig writer, the one exception to written-once, whose
/// doodad slot arrives at its first draw-wake and leaves under table pressure.
pub(crate) fn with_rig(tag: u32, slot: u16) -> u32 {
    (tag & !RIG_MASK) | rig_bits(slot)
}

/// A fade alpha as tag bits; a zero or negative alpha writes `1` (1/63), since a `0` tag is the
/// shader's untagged, opaque sentinel (`wow_model.wgsl`).
pub fn alpha_bits(alpha: f32) -> u32 {
    if alpha <= 0.0 {
        1u32
    } else {
        ((alpha.min(1.0) * ALPHA_MAX).round() as u32).max(1)
    }
}

/// Sets or clears [`INTERIOR_FOG_BIT`] alone: the reference's `[0xca7f00]` decides only which fog
/// triple a batch gets.
pub(crate) fn with_interior_fog(tag: u32, on: bool) -> u32 {
    match on {
        true => tag | INTERIOR_FOG_BIT,
        false => tag & !INTERIOR_FOG_BIT,
    }
}

/// Writes the alpha field alone: the fade writers' read-modify-write.
pub fn with_alpha(tag: u32, alpha: f32) -> u32 {
    (tag & !ALPHA_MASK) | alpha_bits(alpha)
}

/// Reads the alpha field as a fraction; the untagged `0` reads `1.0`.
pub fn alpha_of(tag: u32) -> f32 {
    if tag == 0 {
        return 1.0;
    }
    (tag & ALPHA_MASK) as f32 / ALPHA_MAX
}

/// Whether the instance draws translucent, decoded as the shader does: the trigger of the
/// depth-prime twin ([`crate::zfill`]). The reference sends any batch with `A < 0.99999` to the
/// transparent lists with a twin and culls only `A ≤ 0`, so alpha fields 1..=62 are the band.
pub(crate) fn translucent(tag: u32) -> bool {
    let payload = tag & !(HIGHLIGHT_BIT | INTERIOR_FOG_BIT);
    payload != 0 && matches!(payload & ALPHA_MASK, 1..=62)
}

/// A readable decode for the probes (`WOW_PICK`'s shading dump), here so no probe re-derives the
/// masks.
pub fn describe(tag: u32) -> String {
    if tag == 0 {
        return "0 (untagged ⇒ opaque)".to_string();
    }
    let flags = match (tag & HIGHLIGHT_BIT != 0, tag & INTERIOR_FOG_BIT != 0) {
        (true, true) => " hi+fog",
        (true, false) => " hi",
        (false, true) => " fog",
        (false, false) => "",
    };
    format!(
        "{tag:#010x}{flags} α {:.3} rig {}",
        alpha_of(tag),
        rig_of(tag),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describe_names_every_field() {
        // The 0 sentinel prints by name, never as the alpha 0 it does not mean.
        assert!(describe(0).contains("untagged"));
        let t = interior_prop_tag();
        assert!(describe(t).contains("fog"), "{}", describe(t));
        let t = rig_bits(1234) | alpha_bits(1.0);
        assert!(describe(t).contains("rig 1234"), "{}", describe(t));
        assert!(describe(HIGHLIGHT_BIT | alpha_bits(0.5)).contains("hi"));
        assert!(describe(HIGHLIGHT_BIT | INTERIOR_FOG_BIT | 1).contains("hi+fog"));
    }

    #[test]
    fn highlight_bit_is_orthogonal_to_the_payload() {
        for a in [0.0, f32::MIN_POSITIVE, 0.25, 0.5, 1.0] {
            assert_eq!(alpha_bits(a) & HIGHLIGHT_BIT, 0);
        }
        assert_eq!(
            with_verdict(HIGHLIGHT_BIT | alpha_bits(1.0), true) & HIGHLIGHT_BIT,
            0
        );
        assert_eq!(rig_bits(2047) & HIGHLIGHT_BIT, 0);
        assert_eq!(
            with_alpha(HIGHLIGHT_BIT | 0x3fff_ffff, 0.5) & HIGHLIGHT_BIT,
            HIGHLIGHT_BIT
        );
    }

    #[test]
    fn alpha_bits_never_hits_the_opaque_sentinel() {
        assert_eq!(alpha_bits(0.0), 1);
        assert_eq!(alpha_bits(-0.5), 1);
        assert_ne!(alpha_bits(f32::MIN_POSITIVE), 0);
        assert_eq!(alpha_bits(1.0), ALPHA_MASK);
        assert_eq!(alpha_bits(1.0) & (RIG_MASK | INTERIOR_FOG_BIT), 0);
    }

    #[test]
    fn an_interior_prop_spawns_opaque_and_room_fogged() {
        let t = interior_prop_tag();
        assert_eq!(t & ALPHA_MASK, ALPHA_MASK, "opaque");
        assert_eq!(t & INTERIOR_FOG_BIT, INTERIOR_FOG_BIT);
        assert_eq!(t & RIG_MASK, 0);
        assert!(!translucent(t));
    }

    #[test]
    fn rig_field_survives_every_runtime_writer() {
        let spawn = rig_bits(1000) | alpha_bits(1.0);
        assert_eq!(rig_of(spawn), 1000);
        assert_eq!(rig_of(with_alpha(spawn, 0.3)), 1000);
        let indoor = with_verdict(spawn, true);
        assert_eq!(rig_of(indoor), 1000);
        assert_ne!(indoor & INTERIOR_FOG_BIT, 0);
        let outdoor = with_verdict(indoor, false);
        assert_eq!(rig_of(outdoor), 1000);
        assert_eq!(outdoor & INTERIOR_FOG_BIT, 0);
        assert_eq!(outdoor & ALPHA_MASK, ALPHA_MASK);
    }

    #[test]
    fn interior_fog_bit_survives_the_field_writers() {
        let t = INTERIOR_FOG_BIT | alpha_bits(1.0);
        assert_eq!(with_alpha(t, 0.25) & INTERIOR_FOG_BIT, INTERIOR_FOG_BIT);
        assert_eq!(with_rig(t, 5) & INTERIOR_FOG_BIT, INTERIOR_FOG_BIT);
        assert_eq!(t & ALPHA_MASK, ALPHA_MASK);
    }

    /// Decision 0755: the classifier's whole-payload rewrites carry the tag's ALPHA field, which
    /// is what lets a part change verdict while a fade owns its ramp.
    #[test]
    fn a_verdict_rewrite_carries_the_fade_alpha() {
        let mid_ramp = alpha_bits(0.25);
        let indoor = with_verdict(rig_bits(7) | mid_ramp, true);
        assert_eq!(
            indoor & ALPHA_MASK,
            mid_ramp,
            "the ramp survives the rewrite"
        );
        assert_eq!(rig_of(indoor), 7);
        let outdoor = with_verdict(indoor, false);
        assert_eq!(outdoor & ALPHA_MASK, mid_ramp, "and the reclaim too");
        // The untagged sentinel becomes opaque, never alpha 0.
        assert_eq!(with_verdict(0, true) & ALPHA_MASK, ALPHA_MASK);
        assert_eq!(with_verdict(0, false) & ALPHA_MASK, ALPHA_MASK);
    }
}

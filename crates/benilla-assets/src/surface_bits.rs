//! The Bevy adapter's surface bits: how it marks a surface's facts for its GPU (step M3,
//! `crates/view/visual/render-records/DESIGN.md`).
//!
//! The records describe a surface in general terms ([`MaterialData`]); this table is the
//! adapter's own translation of those terms into bits, defined ONCE. The shader side is generated
//! from it ([`wgsl`], registered at start-up as `benilla::surface_bits`), so the Rust and the
//! shaders cannot drift.
//!
//! The upper 16 bits are the facts both of the adapter's draw paths read: the static pass's
//! per-vertex word keeps its item index in the lower 16 bits and carries these unchanged; the
//! model material carries them in the same positions. The lower 16 bits are the model path's
//! own, including its private engine tricks (the fade and depth-prime twins, the far-side copy,
//! the opaque guard), which never appear in the records.

use bevy::prelude::*;
use bevy::shader::Shader;
use render_records::{
    Blend, EmissionBloom, EmissionMask, FogColor, MaterialData, UvSource, VertexColors, Wind,
};

// --- Model path only (bits 0..=15) -------------------------------------------------------------

/// The pipeline writes no depth ([`MaterialData::depth_write`] false).
pub const NO_DEPTH_WRITE: u32 = 1 << 0;
/// The pipeline tests no depth ([`MaterialData::depth_test`] false).
pub const NO_DEPTH_TEST: u32 = 1 << 1;
/// [`Blend::Additive`]: a (ONE, ONE) add of premultiplied colour.
pub const ADDITIVE: u32 = 1 << 2;
/// PRIVATE: the output alpha is pinned to 1 on a solid surface (a guard for Metal, where an
/// opaque draw has bound a blending pipeline with an extra camera).
pub const OPAQUE_GUARD: u32 = 1 << 3;
/// [`Blend::Modulate`].
pub const MODULATE: u32 = 1 << 4;
/// [`Blend::Modulate2x`].
pub const MODULATE_2X: u32 = 1 << 5;
/// PRIVATE: the depth-prime twin (colour writes masked).
pub const ZFILL: u32 = 1 << 6;
/// PRIVATE: a fade twin of a cutout source keeps the cutout on its unfaded alpha.
pub const TWIN_CUTOUT: u32 = 1 << 7;
/// PRIVATE: the copy behind the water plane.
pub const FAR_SIDE: u32 = 1 << 8;
/// [`UvSource::SphereReflection`].
pub const UV_SPHERE: u32 = 1 << 9;
/// [`MaterialData::draw_at_infinity`].
pub const AT_INFINITY: u32 = 1 << 10;
/// PRIVATE: the fade blend twin every fade rides.
pub const FADE_TWIN: u32 = 1 << 11;
/// Ground cover ([`Wind::Grass`]): sways by tuft height, fades by distance, coarser mips, no
/// normal-map shading.
pub const GROUND_COVER: u32 = 1 << 12;
/// A normal map is bound.
pub const NORMAL_MAP: u32 = 1 << 13;
/// The relief (parallax) marches ([`MaterialData::relief`] with a normal map).
pub const RELIEF: u32 = 1 << 14;

// --- Shared by both draw paths (bits 16..=31) --------------------------------------------------

/// The texture repeats along U (static pass; the model path's sampler says it).
pub const WRAP_U: u32 = 1 << 16;
/// The texture repeats along V.
pub const WRAP_V: u32 = 1 << 17;
/// [`MaterialData::unlit`].
pub const UNLIT: u32 = 1 << 18;
/// [`FogColor::Off`] (the static pass's only other fog choice is the scene's).
pub const FOG_OFF: u32 = 1 << 19;
/// A texture is bound.
pub const TEXTURED: u32 = 1 << 21;
/// [`VertexColors::BakedLight`]: the vertex colours are ignored; colour and alpha come from the
/// texture alone.
pub const BAKED_LIGHT: u32 = 1 << 22;
/// TEMPORARY, [`MaterialData::indoors`] (LEFTOVERS rows 9, 17, 22, 30).
pub const INDOORS: u32 = 1 << 23;
/// [`EmissionMask::None`].
pub const EMIT_NONE: u32 = 1 << 24;
/// [`EmissionMask::VertexAlpha`].
pub const EMIT_VERTEX_ALPHA: u32 = 1 << 25;
/// [`EmissionBloom::Window`].
pub const BLOOM_WINDOW: u32 = 1 << 26;
/// The mesh carries vertex colours.
pub const HAS_VERTEX_COLOR: u32 = 1 << 27;
/// [`Wind::Tree`].
pub const WIND_TREE: u32 = 1 << 29;

/// Every bit by its shader name: the one table [`wgsl`] is generated from.
pub const TABLE: &[(&str, u32)] = &[
    ("NO_DEPTH_WRITE", NO_DEPTH_WRITE),
    ("NO_DEPTH_TEST", NO_DEPTH_TEST),
    ("ADDITIVE", ADDITIVE),
    ("OPAQUE_GUARD", OPAQUE_GUARD),
    ("MODULATE", MODULATE),
    ("MODULATE_2X", MODULATE_2X),
    ("ZFILL", ZFILL),
    ("TWIN_CUTOUT", TWIN_CUTOUT),
    ("FAR_SIDE", FAR_SIDE),
    ("UV_SPHERE", UV_SPHERE),
    ("AT_INFINITY", AT_INFINITY),
    ("FADE_TWIN", FADE_TWIN),
    ("GROUND_COVER", GROUND_COVER),
    ("NORMAL_MAP", NORMAL_MAP),
    ("RELIEF", RELIEF),
    ("WRAP_U", WRAP_U),
    ("WRAP_V", WRAP_V),
    ("UNLIT", UNLIT),
    ("FOG_OFF", FOG_OFF),
    ("TEXTURED", TEXTURED),
    ("BAKED_LIGHT", BAKED_LIGHT),
    ("INDOORS", INDOORS),
    ("EMIT_NONE", EMIT_NONE),
    ("EMIT_VERTEX_ALPHA", EMIT_VERTEX_ALPHA),
    ("BLOOM_WINDOW", BLOOM_WINDOW),
    ("HAS_VERTEX_COLOR", HAS_VERTEX_COLOR),
    ("WIND_TREE", WIND_TREE),
];

/// The shader module's import path.
pub const MODULE: &str = "benilla::surface_bits";

/// The shader module, generated from [`TABLE`]: one `const` per bit and `has(word, bits)`.
pub fn wgsl() -> String {
    let mut s = format!(
        "#define_import_path {MODULE}\n\n\
         // GENERATED at start-up from benilla-assets/src/surface_bits.rs (the Bevy adapter's one\n\
         // bit table). Change the table there, never this text.\n\n"
    );
    for (name, bit) in TABLE {
        s.push_str(&format!("const {name}: u32 = {bit}u;\n"));
    }
    s.push_str(
        "\n// Whether any of `bits` is set in `word`.\n\
         fn has(word: u32, bits: u32) -> bool {\n    return (word & bits) != 0u;\n}\n",
    );
    s
}

/// Register the generated module so `#import benilla::surface_bits` resolves.
pub fn register(app: &mut App) {
    let handle = app.world_mut().resource_mut::<Assets<Shader>>().add(
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::shader_from_wgsl(
            wgsl(),
            "benilla_assets/generated/surface_bits.wgsl",
        ),
    );
    // A library the shaders import, alive for the whole run (as `load_shader_library!` does).
    std::mem::forget(handle);
}

/// The shared bits (16..=31) a surface's record sets: everything both draw paths read that
/// comes from the material itself. The bits that come from the mesh and texture (`WRAP_*`,
/// `TEXTURED`, `HAS_VERTEX_COLOR`) are the caller's.
pub fn shared_bits(m: &MaterialData) -> u32 {
    let mut b = 0;
    if m.unlit {
        b |= UNLIT;
    }
    if m.fog == FogColor::Off {
        b |= FOG_OFF;
    }
    if m.vertex_colors == VertexColors::BakedLight {
        b |= BAKED_LIGHT;
    }
    if m.indoors {
        b |= INDOORS;
    }
    b |= match m.emission_mask {
        EmissionMask::Full => 0,
        EmissionMask::None => EMIT_NONE,
        EmissionMask::VertexAlpha => EMIT_VERTEX_ALPHA,
    };
    if m.emission_bloom == EmissionBloom::Window {
        b |= BLOOM_WINDOW;
    }
    if m.wind == Wind::Tree {
        b |= WIND_TREE;
    }
    b
}

/// The model path's own bits (0..=15) a surface's record sets. The private twin, far-side and
/// guard bits, and `NORMAL_MAP`/`RELIEF` (which need the bound map), are the caller's.
pub fn model_bits(m: &MaterialData) -> u32 {
    let mut b = 0;
    if !m.depth_write {
        b |= NO_DEPTH_WRITE;
    }
    if !m.depth_test {
        b |= NO_DEPTH_TEST;
    }
    b |= match m.blend {
        Blend::Additive => ADDITIVE,
        Blend::Modulate => MODULATE,
        Blend::Modulate2x => MODULATE_2X,
        Blend::Opaque | Blend::Cutout | Blend::Blended => 0,
    };
    if m.uv_source == UvSource::SphereReflection {
        b |= UV_SPHERE;
    }
    if m.draw_at_infinity {
        b |= AT_INFINITY;
    }
    if m.wind == Wind::Grass {
        b |= GROUND_COVER;
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bit_is_distinct_and_named_once() {
        let mut seen = 0u32;
        let mut names = std::collections::HashSet::new();
        for (name, bit) in TABLE {
            assert_eq!(bit.count_ones(), 1, "{name} is one bit");
            assert_eq!(seen & bit, 0, "{name} reuses a bit");
            assert!(names.insert(*name), "{name} twice");
            seen |= bit;
        }
    }

    #[test]
    fn the_shared_bits_live_above_the_static_item_index() {
        for bit in [
            WRAP_U,
            WRAP_V,
            UNLIT,
            FOG_OFF,
            TEXTURED,
            BAKED_LIGHT,
            INDOORS,
            EMIT_NONE,
            EMIT_VERTEX_ALPHA,
            BLOOM_WINDOW,
            HAS_VERTEX_COLOR,
            WIND_TREE,
        ] {
            assert!(bit >= 1 << 16, "{bit:#x} would hit the item index");
        }
    }

    #[test]
    fn the_shader_module_names_every_bit() {
        let src = wgsl();
        assert!(src.starts_with("#define_import_path benilla::surface_bits"));
        for (name, bit) in TABLE {
            assert!(
                src.contains(&format!("const {name}: u32 = {bit}u;")),
                "{name}"
            );
        }
    }

    #[test]
    fn every_record_fact_reaches_a_bit() {
        let m = MaterialData {
            unlit: true,
            fog: FogColor::Off,
            vertex_colors: VertexColors::BakedLight,
            indoors: true,
            emission_mask: EmissionMask::VertexAlpha,
            emission_bloom: EmissionBloom::Window,
            wind: Wind::Tree,
            ..Default::default()
        };
        assert_eq!(
            shared_bits(&m),
            UNLIT | FOG_OFF | BAKED_LIGHT | INDOORS | EMIT_VERTEX_ALPHA | BLOOM_WINDOW | WIND_TREE
        );
        assert_eq!(
            shared_bits(&MaterialData {
                emission_mask: EmissionMask::None,
                ..Default::default()
            }),
            EMIT_NONE
        );
        let m = MaterialData {
            depth_write: false,
            depth_test: false,
            blend: Blend::Modulate2x,
            uv_source: UvSource::SphereReflection,
            draw_at_infinity: true,
            wind: Wind::Grass,
            ..Default::default()
        };
        assert_eq!(
            model_bits(&m),
            NO_DEPTH_WRITE | NO_DEPTH_TEST | MODULATE_2X | UV_SPHERE | AT_INFINITY | GROUND_COVER
        );
        assert_eq!(shared_bits(&MaterialData::default()), 0);
        assert_eq!(model_bits(&MaterialData::default()), 0);
    }
}

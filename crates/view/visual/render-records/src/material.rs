//! A surface's material, in general terms (step M3, `DESIGN.md`).
//!
//! Every field is something any model format can fill: a WoW M2 or WMO batch, or a mod's glTF
//! model. No field names a file format. Each format's loader translates its own words into these
//! terms (a WMO's vertex colours become [`VertexColors::BakedLight`], its MOMT night glow an
//! [`MaterialData::emission`] shown [`EmissionWhen::AtNight`]); each adapter translates them into
//! its own engine. Engine tricks (Bevy's fade and depth-prime twins) are never here.
//!
//! The test for a field: anything that decides how much light *reaches* a surface comes from
//! geometry (shadows, occlusion, GI), never from a field. A field only describes the surface
//! itself. [`MaterialData::indoors`] is the one exception, named and temporary.
//!
//! Not done (docs/architecture/ledger.md, row M3d): only a cutout names its texture here; the
//! caller passes the others beside the record.

use crate::TextureHandle;

/// What a mesh's vertex colours mean.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VertexColors {
    /// They tint the surface (a colour multiplied into the texture), when the mesh has them.
    #[default]
    Tint,
    /// They are baked lighting, not colour: ignored, because light comes only from the scene.
    /// The surface's colour and alpha come from its texture alone.
    BakedLight,
}

/// How a surface combines with what is already drawn.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Blend {
    /// Solid.
    #[default]
    Opaque,
    /// Solid, with see-through holes where the texture's alpha is low.
    Cutout,
    /// Mixed over the scene by its alpha.
    Blended,
    /// Added to the scene (glows, coronae).
    Additive,
    /// Multiplies the scene.
    Modulate,
    /// Multiplies the scene by twice its colour (mid-grey leaves it unchanged).
    Modulate2x,
}

/// The colour the fog pulls a surface toward.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FogColor {
    /// The scene's fog colour.
    #[default]
    Scene,
    /// Black: the identity of an additive surface (fogging it fades it out).
    Black,
    /// White: the identity of a modulating surface.
    White,
    /// Mid-grey: the identity of a 2x-modulating surface.
    Grey,
    /// No fog.
    Off,
}

/// Where a surface's texture coordinates come from.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum UvSource {
    /// The mesh's own.
    #[default]
    Mesh,
    /// A sphere-map reflection of the view around the surface normal.
    SphereReflection,
}

/// How a surface moves in the wind.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Wind {
    /// It does not.
    #[default]
    None,
    /// As grass and ground cover: each tuft by its height.
    Grass,
    /// As tree and bush leaves: around the plant's base.
    Tree,
}

/// When a surface's own glow shows.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EmissionWhen {
    /// Always.
    Always,
    /// Only at night, scaled by how far into the night it is (lit windows).
    #[default]
    AtNight,
}

/// Where on the surface its glow shows.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EmissionMask {
    /// Everywhere.
    #[default]
    Full,
    /// Nowhere.
    None,
    /// Weighted by the mesh's vertex alpha.
    VertexAlpha,
}

/// How strongly a surface's glow blooms, as a class the renderer tunes per glow quality.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EmissionBloom {
    /// As any emissive surface.
    #[default]
    Standard,
    /// As a lit window: brighter, so its glow carries at night.
    Window,
}

/// A second texture layer multiplied into the first.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SecondLayer {
    /// None.
    #[default]
    None,
    /// Multiplied in.
    Modulate,
    /// Multiplied in at twice its colour.
    Modulate2x,
}

/// One surface's material.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaterialData {
    /// Its colour, and the shape a cutout is cut to. Sent only where the renderer needs it today:
    /// a cutout's.
    pub base_color_texture: TextureHandle,
    /// How it combines with the scene.
    pub blend: Blend,
    /// Drawn from both sides.
    pub two_sided: bool,
    /// Writes depth.
    pub depth_write: bool,
    /// Tests depth (`false`: drawn over everything).
    pub depth_test: bool,
    /// Shows its texture at full brightness, untouched by light (lamp glass, glow cards, lava).
    pub unlit: bool,
    /// What its vertex colours mean.
    pub vertex_colors: VertexColors,
    /// The colour the fog pulls it toward.
    pub fog: FogColor,
    /// Where its texture coordinates come from.
    pub uv_source: UvSource,
    /// The texture coordinate offset (an animated scroll's value at its start).
    pub uv_offset: [f32; 2],
    /// A colour multiplied into it (an animated colour's value at its start), linear 0..1.
    pub color_tint: [f32; 3],
    /// Its own glow's colour (gamma 0..1 bytes over 255, as authored); black = none.
    pub emission: [f32; 3],
    /// When the glow shows.
    pub emission_when: EmissionWhen,
    /// Where the glow shows.
    pub emission_mask: EmissionMask,
    /// How strongly the glow blooms.
    pub emission_bloom: EmissionBloom,
    /// A second texture layer.
    pub second_layer: SecondLayer,
    /// It may show its relief (parallax) when it has a normal map: a lit, solid surface on a
    /// texture that repeats on both axes and is not an atlas of separate pictures.
    pub relief: bool,
    /// Fades out between `distance_fade[0]` and `distance_fade[1]` yards from the eye; `[0, 0]`
    /// = never.
    pub distance_fade: [f32; 2],
    /// How it moves in the wind.
    pub wind: Wind,
    /// Its place among the transparent surfaces of one model (0 = unordered).
    pub sort_order: u16,
    /// Its layer among coplanar surfaces: a later layer draws over an earlier one at equal depth
    /// (0 = none).
    pub coplanar_layer: u16,
    /// The share of red, green and blue light it sends back, over its whole surface: its average
    /// colour, in linear light, 0 to 1. Light that bounces off it takes this colour.
    pub average_color: [f32; 3],
    /// Drawn at infinite distance, behind the whole world (a skybox).
    pub draw_at_infinity: bool,
    /// TEMPORARY, the indoor gate (LEFTOVERS rows 9, 17, 22 and 30): an authored indoor surface.
    /// It fails the field test on purpose, until real sky occlusion (step C) deletes it.
    pub indoors: bool,
}

impl Default for MaterialData {
    /// A solid, lit, one-sided surface that writes and tests depth, in the scene's fog.
    fn default() -> Self {
        Self {
            base_color_texture: TextureHandle::NONE,
            blend: Blend::Opaque,
            two_sided: false,
            depth_write: true,
            depth_test: true,
            unlit: false,
            vertex_colors: VertexColors::Tint,
            fog: FogColor::Scene,
            uv_source: UvSource::Mesh,
            uv_offset: [0.0; 2],
            color_tint: [1.0; 3],
            emission: [0.0; 3],
            emission_when: EmissionWhen::AtNight,
            emission_mask: EmissionMask::Full,
            emission_bloom: EmissionBloom::Standard,
            second_layer: SecondLayer::None,
            relief: false,
            distance_fade: [0.0; 2],
            wind: Wind::None,
            sort_order: 0,
            coplanar_layer: 0,
            average_color: [1.0; 3],
            draw_at_infinity: false,
            indoors: false,
        }
    }
}

impl MaterialData {
    /// Whether it fades out with distance.
    pub fn fades_with_distance(&self) -> bool {
        self.distance_fade != [0.0, 0.0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_is_a_plain_solid_lit_surface() {
        let m = MaterialData::default();
        assert_eq!(m.blend, Blend::Opaque);
        assert!(m.depth_write && m.depth_test && !m.unlit && !m.two_sided);
        assert_eq!(m.color_tint, [1.0; 3]);
        assert_eq!(m.average_color, [1.0; 3]);
        assert_eq!(m.emission, [0.0; 3]);
        assert!(!m.fades_with_distance());
        assert!(!m.indoors);
    }

    #[test]
    fn every_choice_is_one_byte_for_a_c_reader() {
        assert_eq!(std::mem::size_of::<Blend>(), 1);
        assert_eq!(std::mem::size_of::<VertexColors>(), 1);
        assert_eq!(std::mem::size_of::<FogColor>(), 1);
        assert_eq!(std::mem::size_of::<UvSource>(), 1);
        assert_eq!(std::mem::size_of::<Wind>(), 1);
        assert_eq!(std::mem::size_of::<EmissionWhen>(), 1);
        assert_eq!(std::mem::size_of::<EmissionMask>(), 1);
        assert_eq!(std::mem::size_of::<EmissionBloom>(), 1);
        assert_eq!(std::mem::size_of::<SecondLayer>(), 1);
    }
}

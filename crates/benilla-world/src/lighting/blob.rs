//! Off-world light blobs: the portrait booths' studio light, the body panes' light, the glue
//! scenes' lights and the UI model widgets' light, each written into a buffer of its own against
//! the model shaders' std430 struct. Producers state values and never a row index, so a layout
//! change cannot strand them. Every off-world scene is lit by the world's own law: a sun, a sky
//! from the ambient, and point lights in the ordinary light table. Its buffer joins
//! [`SceneLawMirrors`] so it takes the world's surface and law rows (normal maps, relief, gains).

use bevy::prelude::*;
use bevy::render::extract_resource::ExtractResource;
use bevy::render::render_resource::{Buffer, BufferDescriptor, BufferUsages};
use bevy::render::renderer::{RenderDevice, RenderQueue};

use super::global_light::{
    commit_raw, light_blob_bytes, pack_model_core_rows, LIGHT_HEADER_ROWS, MAX_LIVE_POINT_LIGHTS,
};

/// Row 3 with the terrain shininess (20) in `.w`; models never read it.
const SPEC_ROW: [f32; 4] = [0.0, 0.0, 0.0, 20.0];

/// Fog rows with the fog off and an inert farclip wall.
const NO_FOG: ([f32; 4], [f32; 4]) = ([0.0; 4], [0.0, 10_000.0, 0.0, 10_000.0]);

/// An off-world light blob: the header rows and an optional point table. Start at
/// [`LightBlob::model`] and state only what differs from a plain lit scene.
pub struct LightBlob {
    rows: [[f32; 4]; LIGHT_HEADER_ROWS],
    points: Vec<[f32; 4]>,
}

impl LightBlob {
    /// A plain lit scene: `ambient` is the sky's level, `sun` the sun's colour (both sRGB-encoded,
    /// as the zone lights are), `sun_dir` the direction the sunlight travels. Fog off, no point
    /// lights, no shadows.
    pub fn model(ambient: [f32; 3], sun: [f32; 3], sun_dir: Vec3) -> Self {
        let mut rows = [[0.0f32; 4]; LIGHT_HEADER_ROWS];
        pack_model_core_rows(&mut rows, ambient, sun, sun_dir);
        rows[3] = SPEC_ROW;
        (rows[4], rows[5]) = NO_FOG;
        Self {
            rows,
            points: Vec::new(),
        }
    }

    /// Fog with near 0: the reference's off-world fog (`CharModelFogInfo`, `AccountLogin.xml`)
    /// states a colour and a far and nothing else.
    pub fn fog(self, rgb: [f32; 3], far: f32, on: bool) -> Self {
        self.fog_span(rgb, 0.0, far, on)
    }

    /// Fog with an explicit near, where the clamped ramp `(far − eye_z)/(far − near)` starts; only
    /// the `<Model>` widget's `SetFogNear` states one. The farclip wall stays inert: it discards,
    /// and an off-world scene has nothing to clip.
    pub fn fog_span(mut self, rgb: [f32; 3], near: f32, far: f32, on: bool) -> Self {
        self.rows[4] = [rgb[0], rgb[1], rgb[2], if on { 1.0 } else { 0.0 }];
        self.rows[5] = [near, far, 0.0, 10_000.0];
        self
    }

    /// Add a point light: position, reach (yd) and colour, packed as the world table packs its
    /// own ([`commit_raw`]): an sRGB hue times its intensity.
    ///
    /// Silently capped at the table's LIVE capacity ([`MAX_LIVE_POINT_LIGHTS`]); past it a light
    /// is dropped rather than written over what follows the table.
    pub fn point(mut self, pos: Vec3, range: f32, color: [f32; 3]) -> Self {
        if self.points.len() / 2 >= MAX_LIVE_POINT_LIGHTS {
            warn!("light blob: over {MAX_LIVE_POINT_LIGHTS} point lights — dropping the rest");
            return self;
        }
        let c = commit_raw(color);
        self.points.push([pos.x, pos.y, pos.z, range]);
        self.points.push([c[0], c[1], c[2], 0.0]);
        self.rows[20][0] = (self.points.len() / 2) as f32;
        self
    }

    /// The packed header rows, for tests and diagnostics; building a blob never needs an index.
    pub fn header_rows(&self) -> &[[f32; 4]] {
        &self.rows
    }

    /// How many point lights the table carries.
    pub fn point_count(&self) -> usize {
        self.points.len() / 2
    }

    /// A buffer of the full layout's size, never just what was written: wgpu validates the bound
    /// size against `wow_model.wgsl`'s whole struct at every draw, and zeroes the unwritten rest.
    pub fn create(&self, device: &RenderDevice, label: &'static str) -> Buffer {
        device.create_buffer(&BufferDescriptor {
            label: Some(label),
            size: light_blob_bytes(),
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// Writes the header rows and the point table in one write. The MonkeyFrame block after the
    /// table is [`SceneLawMirrors`]' to write.
    pub fn write(&self, queue: &RenderQueue, buffer: &Buffer) {
        let mut head = self.rows.to_vec();
        head.extend_from_slice(&self.points);
        queue.write_buffer(buffer, 0, bytemuck::cast_slice(&head));
    }
}

/// Off-world light buffers, by key, that take the world's MonkeyFrame rows 17..=20 every time
/// they change: how surfaces answer light (normal maps, relief) and the law's gains (`modern`,
/// whose `.z` marks a buffer lit by the linear law). An off-world scene keeps its own light but
/// the world's materials and law, so a setting changes it as it changes the world. The scene's
/// own state (wind, wetness, moon, benders) is not mirrored: those rows stay zero, "off".
#[derive(Resource, Clone, Default, ExtractResource)]
pub struct SceneLawMirrors(pub std::collections::HashMap<&'static str, Buffer>);
#[cfg(test)]
mod tests {
    use super::*;
    // MONKEY (ext light k8): only the cap test needs the SLOT count now — the builder caps on the
    // LIVE one.
    use super::super::global_light::MAX_POINT_LIGHTS;

    #[test]
    fn a_plain_model_blob_carries_the_off_world_defaults() {
        let b = LightBlob::model([0.5; 3], [0.8; 3], Vec3::NEG_Y);
        assert_eq!(b.rows[3], SPEC_ROW);
        assert_eq!((b.rows[4], b.rows[5]), NO_FOG);
        assert_eq!(b.rows[20][0], 0.0, "no point lights stated");
        assert_eq!(b.point_count(), 0);
        // The lit lanes come from the shared packer; a blob without them renders black portraits.
        assert_eq!(b.rows[0][..3], [0.5; 3], "ambient");
        assert_eq!(b.rows[1][..3], [0.8; 3], "sun");
    }

    /// A point light lands as two interleaved rows with its colour raw, over-gamut kept
    /// (`0x71ca80` → `0x593040`) and only negatives floored, and the header counts it.
    #[test]
    fn a_point_light_commits_raw_and_counts_itself() {
        let b = LightBlob::model([0.0; 3], [0.0; 3], Vec3::NEG_Y).point(
            Vec3::new(1.0, 2.0, 3.0),
            1.0e6,
            [1.75, 2.0, -0.5],
        );
        assert_eq!(b.point_count(), 1);
        assert_eq!(b.rows[20][0], 1.0);
        assert_eq!(b.points[0], [1.0, 2.0, 3.0, 1.0e6]);
        assert_eq!(
            b.points[1],
            [1.75, 2.0, 0.0, 0.0],
            "raw kept, negative floored"
        );
    }

    /// Past the table's LIVE capacity a light is dropped, never written over what follows the
    /// table in the buffer.
    ///
    /// MONKEY (ext light k8): that capacity is 255, ONE SHORT of the 256-slot buffer, because the
    /// shaders' packed per-draw-unit selection now uses 8 bits per rank and reserves index 255 as
    /// `EXT_SEL_EMPTY`. The last two assertions pin that relationship: if the cap is ever "tidied"
    /// back up to the slot count, a 256th light packs as the end-of-list sentinel and every draw
    /// unit that selected it silently drops the rest of its lights — a bug with no log line.
    #[test]
    fn the_point_table_stops_at_capacity() {
        let mut b = LightBlob::model([0.0; 3], [0.0; 3], Vec3::NEG_Y);
        for _ in 0..MAX_POINT_LIGHTS + 32 {
            b = b.point(Vec3::ZERO, 1.0, [1.0; 3]);
        }
        assert_eq!(b.point_count(), MAX_LIVE_POINT_LIGHTS);
        assert_eq!(b.points.len(), 2 * MAX_LIVE_POINT_LIGHTS);
        assert_eq!(MAX_LIVE_POINT_LIGHTS, MAX_POINT_LIGHTS - 1);
    }

    /// The glue scene's fog toggle flips only the enable and leaves the race's fog rows standing.
    #[test]
    fn fog_states_its_rows_whether_or_not_it_is_enabled() {
        let on =
            LightBlob::model([0.0; 3], [0.0; 3], Vec3::NEG_Y).fog([0.1, 0.2, 0.3], 400.0, true);
        assert_eq!(on.rows[4], [0.1, 0.2, 0.3, 1.0]);
        assert_eq!(on.rows[5], [0.0, 400.0, 0.0, 10_000.0]);
        let off =
            LightBlob::model([0.0; 3], [0.0; 3], Vec3::NEG_Y).fog([0.1, 0.2, 0.3], 400.0, false);
        assert_eq!(off.rows[4], [0.1, 0.2, 0.3, 0.0]);
        assert_eq!(off.rows[5], on.rows[5]);
    }
}

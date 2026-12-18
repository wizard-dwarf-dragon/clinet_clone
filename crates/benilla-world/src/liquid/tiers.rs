//! **What a liquid surface needs from the reflection tiers**, summarised once from its geometry
//! ([`SurfaceTiers`]): patches about a liquid cell wide, the triangles the mirrors serve whole
//! apart from the others, with the probe spots those read and whether any has neither tier. The
//! Improved Water reads it every frame to decide whether any water on screen can show the sky
//! floor (`benilla-water`'s `floor_share`).
//!
//! It is made here, where the mesh is built, because a liquid mesh is render-world only: its
//! vertices leave the main world the frame it is added. An ADT surface is summarised on its
//! build task ([`mesh_tiers`], its placement the identity); a WMO pool's mesh is shared by every
//! placement of its root, so the pool keeps the three lanes the summary reads
//! ([`TierGeometry`]) and each placement is summarised under its own transform.

use std::sync::Arc;

use benilla_assets::materials::ATTRIBUTE_WOW_PLANAR;
use bevy::mesh::Indices;
use bevy::mesh::Mesh;
use bevy::mesh::VertexAttributeValues;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use formats::NO_SPOT;

/// `liquid.wgsl`'s `SLOPE_TRUSTED`: the facet tilt, radians, up to which a mirror's image is
/// trusted completely (a test compares them).
pub const SLOPE_TRUSTED: f32 = 0.03;

/// How far under [`SLOPE_TRUSTED`] a facet must stay to count as fully trusted here, radians: the
/// shader takes the tilt from screen-space derivatives of the interpolated position.
const SLOPE_MARGIN: f32 = 0.005;

/// How wide a patch of a surface's water is, in yards: about one liquid cell (4.17 yd).
const PATCH_YD: f32 = 4.0;

/// A patch of a surface's water, about one liquid cell: its world box and what it needs from the
/// reflection tiers for the sky floor to have no share of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Patch {
    pub min: Vec3,
    pub max: Vec3,
    /// Every triangle in it is served by the mirrors alone; else by the probe `spots`.
    pub mirror: bool,
    /// The probe spots its triangles read, sorted, without repeats.
    pub spots: Vec<u16>,
    /// A triangle neither tier serves whole: a mirror weight below one or a tilt past full trust,
    /// and a probe spot missing where its share is needed.
    pub bare: bool,
}

/// What a liquid surface needs from the reflection tiers, patch by patch.
#[derive(Component, Clone, Debug, Default, PartialEq)]
pub struct SurfaceTiers {
    /// Its lowest water, world Y: an eye at or under it sees only the underside, which the floor
    /// occlusion leaves alone.
    pub low: f32,
    /// The lowest and highest mirror water, every spot and whether any patch is bare: the whole
    /// surface at once, which serves it without a look at its patches.
    pub mirror: Option<(f32, f32)>,
    pub spots: Vec<u16>,
    pub bare: bool,
    pub patches: Vec<Patch>,
    /// The placement it was summarised under.
    pub placed: GlobalTransform,
}

/// The default `ATTRIBUTE_WOW_PLANAR` of a mesh without it: the mirrors' water, no spots.
const NO_PLANAR: [f32; 4] = [1.0, NO_SPOT as f32, NO_SPOT as f32, 0.0];

/// Summarise a surface from its world positions, its `ATTRIBUTE_WOW_PLANAR` (mirror weight, the
/// two spots, the second's share; [`NO_PLANAR`] where absent) and its triangles, into patches by
/// each triangle's centre.
pub fn surface_tiers(
    positions: &[Vec3],
    planar: Option<&[[f32; 4]]>,
    triangles: impl Iterator<Item = [usize; 3]>,
) -> SurfaceTiers {
    let spot = |v: f32| v.round() as u16;
    let mut patches: Vec<((i32, i32, bool), Patch)> = Vec::new();
    // Where each key's patch sits: a tile's sea is thousands of patches, and a scan of them per
    // triangle was the frame a row of water landed in.
    let mut slots: HashMap<(i32, i32, bool), usize> = HashMap::new();
    for tri in triangles {
        let p = tri.map(|i| positions[i]);
        let a = tri.map(|i| planar.map_or(NO_PLANAR, |pl| pl[i]));
        let n = (p[1] - p[0]).cross(p[2] - p[0]);
        let len = n.length();
        let tilt = if len > 0.0 {
            (n.y.abs() / len).clamp(0.0, 1.0).acos()
        } else {
            0.0
        };
        let mirror = a.iter().all(|a| a[0] >= 1.0) && tilt <= SLOPE_TRUSTED - SLOPE_MARGIN;
        let centre = (p[0] + p[1] + p[2]) / 3.0;
        let key = (
            (centre.x / PATCH_YD).floor() as i32,
            (centre.z / PATCH_YD).floor() as i32,
            mirror,
        );
        let at = *slots.entry(key).or_insert_with(|| {
            patches.push((
                key,
                Patch {
                    min: Vec3::INFINITY,
                    max: Vec3::NEG_INFINITY,
                    mirror,
                    spots: Vec::new(),
                    bare: false,
                },
            ));
            patches.len() - 1
        });
        let patch = &mut patches[at].1;
        for v in p {
            patch.min = patch.min.min(v);
            patch.max = patch.max.max(v);
        }
        if mirror {
            continue;
        }
        // The probe's share: the first spot by `1 − share`, the second by `share`, so the first
        // must exist everywhere and the second wherever its share is above zero.
        for a in a {
            let (first, second, share) = (spot(a[1]), spot(a[2]), a[3]);
            if first == NO_SPOT || (share > 0.0 && second == NO_SPOT) {
                patch.bare = true;
            }
            for (s, needed) in [(first, true), (second, share > 0.0)] {
                if needed && s != NO_SPOT && !patch.spots.contains(&s) {
                    patch.spots.push(s);
                }
            }
        }
    }
    let mut out = SurfaceTiers {
        low: f32::INFINITY,
        ..default()
    };
    for (_, mut patch) in patches {
        patch.spots.sort_unstable();
        out.low = out.low.min(patch.min.y);
        if patch.mirror {
            let (lo, hi) = out.mirror.unwrap_or((f32::INFINITY, f32::NEG_INFINITY));
            out.mirror = Some((lo.min(patch.min.y), hi.max(patch.max.y)));
        }
        out.bare |= patch.bare;
        out.spots.extend(&patch.spots);
        out.patches.push(patch);
    }
    out.spots.sort_unstable();
    out.spots.dedup();
    out
}

/// The lanes of a liquid mesh [`surface_tiers`] reads, in the mesh's own space: what a WMO pool
/// keeps of its mesh on the main world, shared by every placement of its root.
#[derive(Debug)]
pub struct TierGeometry {
    positions: Vec<Vec3>,
    planar: Option<Vec<[f32; 4]>>,
    triangles: Vec<[u32; 3]>,
}

impl TierGeometry {
    /// `None` while the mesh lacks its positions or indices.
    pub fn of(mesh: &Mesh) -> Option<Self> {
        let Some(VertexAttributeValues::Float32x3(local)) =
            renderer_feeder::RendererFeeder::mesh_attribute(mesh, Mesh::ATTRIBUTE_POSITION)
        else {
            return None;
        };
        let planar =
            match renderer_feeder::RendererFeeder::mesh_attribute(mesh, ATTRIBUTE_WOW_PLANAR) {
                Some(VertexAttributeValues::Float32x4(v)) => Some(v.clone()),
                _ => None,
            };
        let indices: Vec<u32> = match renderer_feeder::RendererFeeder::mesh_indices(mesh)? {
            Indices::U32(v) => v.clone(),
            Indices::U16(v) => v.iter().map(|&i| u32::from(i)).collect(),
        };
        Some(Self {
            positions: local.iter().map(|p| Vec3::from(*p)).collect(),
            planar,
            triangles: indices.as_chunks::<3>().0.to_vec(),
        })
    }

    /// [`surface_tiers`] of the geometry placed by `transform`.
    pub fn tiers(&self, transform: &GlobalTransform) -> SurfaceTiers {
        let positions: Vec<Vec3> = self
            .positions
            .iter()
            .map(|p| transform.transform_point(*p))
            .collect();
        let triangles = self.triangles.iter().map(|t| t.map(|i| i as usize));
        SurfaceTiers {
            placed: *transform,
            ..surface_tiers(&positions, self.planar.as_deref(), triangles)
        }
    }
}

/// A WMO pool's [`TierGeometry`], on its surface: the Improved Water summarises the placement
/// from it, and again should the placement move.
#[derive(Component, Clone)]
pub struct LiquidTierGeometry(pub Arc<TierGeometry>);

/// [`surface_tiers`] of a liquid mesh placed by `transform`, read before the mesh is handed to
/// the asset store; `None` while it lacks its positions or indices.
pub fn mesh_tiers(mesh: &Mesh, transform: &GlobalTransform) -> Option<SurfaceTiers> {
    Some(TierGeometry::of(mesh)?.tiers(transform))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat square of two triangles at height `y`, every vertex carrying `planar`.
    fn square(y: f32, planar: [f32; 4]) -> (Vec<Vec3>, Vec<[f32; 4]>) {
        let p = vec![
            Vec3::new(0.0, y, 0.0),
            Vec3::new(4.0, y, 0.0),
            Vec3::new(0.0, y, 4.0),
            Vec3::new(4.0, y, 4.0),
        ];
        (p, vec![planar; 4])
    }

    const TRIS: [[usize; 3]; 2] = [[0, 2, 3], [0, 3, 1]];

    /// The one patch of a summary.
    fn one(t: &SurfaceTiers) -> &Patch {
        assert_eq!(t.patches.len(), 1, "{t:?}");
        &t.patches[0]
    }

    #[test]
    fn mirror_water_is_summarised_by_its_box() {
        let (p, pl) = square(10.0, [1.0, NO_SPOT as f32, NO_SPOT as f32, 0.0]);
        let t = surface_tiers(&p, Some(&pl), TRIS.into_iter());
        let patch = one(&t);
        assert!(patch.mirror && patch.spots.is_empty() && !patch.bare);
        assert_eq!(
            (patch.min, patch.max),
            (Vec3::new(0.0, 10.0, 0.0), Vec3::new(4.0, 10.0, 4.0))
        );
        assert_eq!((t.low, t.mirror, t.bare), (10.0, Some((10.0, 10.0)), false));
        // Without the attribute: the mirrors' water.
        assert_eq!(surface_tiers(&p, None, TRIS.into_iter()), t);
    }

    /// Triangles fall into patches by their centres, a cell wide, mirror water apart.
    #[test]
    fn water_is_cut_into_patches() {
        let mut p = Vec::new();
        let mut pl = Vec::new();
        for (x0, w) in [(0.0, 1.0), (4.0, 1.0), (8.0, 0.5)] {
            let (q, a) = square(1.0, [w, 7.0, NO_SPOT as f32, 0.0]);
            p.extend(q.iter().map(|v| *v + Vec3::new(x0, 0.0, 0.0)));
            pl.extend(a);
        }
        let tris = (0..3).flat_map(|k| TRIS.map(|t| t.map(|i| i + 4 * k)));
        let t = surface_tiers(&p, Some(&pl), tris);
        assert_eq!(t.patches.len(), 3, "{t:?}");
        assert_eq!(t.patches.iter().filter(|p| p.mirror).count(), 2);
        assert_eq!(
            (t.spots.clone(), t.mirror, t.low),
            (vec![7], Some((1.0, 1.0)), 1.0)
        );
        let probe = t.patches.iter().find(|p| !p.mirror).unwrap();
        assert_eq!(
            (probe.spots.clone(), probe.min.x, probe.max.x),
            (vec![7], 8.0, 12.0)
        );
    }

    #[test]
    fn probe_and_ramp_water_reads_its_spots() {
        let (p, pl) = square(3.0, [0.4, 7.0, 9.0, 0.25]);
        let t = surface_tiers(&p, Some(&pl), TRIS.into_iter());
        let patch = one(&t);
        assert_eq!(
            (patch.mirror, patch.spots.clone(), patch.bare),
            (false, vec![7, 9], false)
        );
        // A second spot with no share is not needed.
        let (_, pl) = square(3.0, [0.0, 7.0, 9.0, 0.0]);
        assert_eq!(
            one(&surface_tiers(&p, Some(&pl), TRIS.into_iter())).spots,
            vec![7]
        );
        // No spot: neither tier serves it whole.
        let (_, pl) = square(3.0, [0.5, NO_SPOT as f32, NO_SPOT as f32, 0.0]);
        assert!(one(&surface_tiers(&p, Some(&pl), TRIS.into_iter())).bare);
        // A share on a missing second spot.
        let (_, pl) = square(3.0, [0.0, 7.0, NO_SPOT as f32, 0.5]);
        assert!(one(&surface_tiers(&p, Some(&pl), TRIS.into_iter())).bare);
    }

    /// A tilted facet loses the mirror's full trust: it needs the probe, and with no spot it is
    /// bare.
    #[test]
    fn a_sloped_facet_is_not_the_mirrors_alone() {
        let (mut p, pl) = square(0.0, [1.0, NO_SPOT as f32, NO_SPOT as f32, 0.0]);
        // 0.2 yd over 4 yd: 0.05 rad, past full trust.
        p[1].y = 0.2;
        p[3].y = 0.2;
        let t = surface_tiers(&p, Some(&pl), TRIS.into_iter());
        assert!(one(&t).bare && !one(&t).mirror, "{t:?}");
        // 0.08 yd over 4 yd: 0.02 rad, trusted.
        p[1].y = 0.08;
        p[3].y = 0.08;
        let t = surface_tiers(&p, Some(&pl), TRIS.into_iter());
        assert!(one(&t).mirror && one(&t).max.y == 0.08);
    }

    /// The trust constant is the shader's.
    #[test]
    fn the_slope_trust_is_the_shaders() {
        let wgsl = include_str!("../../../benilla-assets/src/shaders/liquid.wgsl");
        assert!(wgsl.contains(&format!("const SLOPE_TRUSTED: f32 = {SLOPE_TRUSTED};")));
    }

    /// A mesh's summary is its lanes' under the placement: the identity leaves every position
    /// as built, a lift moves the boxes with it.
    #[test]
    fn a_mesh_is_summarised_from_its_own_lanes() {
        use bevy::asset::RenderAssetUsages;
        use bevy::mesh::PrimitiveTopology;
        let (p, pl) = square(10.0, [0.0, 7.0, NO_SPOT as f32, 0.0]);
        let mut mesh = renderer_feeder::RendererFeeder::mesh_new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        );
        renderer_feeder::RendererFeeder::mesh_insert_attribute(
            &mut mesh,
            Mesh::ATTRIBUTE_POSITION,
            p.iter().map(|v| v.to_array()).collect::<Vec<_>>(),
        );
        renderer_feeder::RendererFeeder::mesh_insert_attribute(
            &mut mesh,
            ATTRIBUTE_WOW_PLANAR,
            pl.clone(),
        );
        renderer_feeder::RendererFeeder::mesh_insert_indices(
            &mut mesh,
            Indices::U32(vec![0, 2, 3, 0, 3, 1]),
        );
        let flat = mesh_tiers(&mesh, &GlobalTransform::IDENTITY).expect("both lanes are in");
        assert_eq!(
            flat,
            SurfaceTiers {
                placed: GlobalTransform::IDENTITY,
                ..surface_tiers(&p, Some(&pl), TRIS.into_iter())
            }
        );
        let lifted = GlobalTransform::from_xyz(0.0, 5.0, 0.0);
        let geometry = TierGeometry::of(&mesh).expect("both lanes are in");
        let up = geometry.tiers(&lifted);
        assert_eq!((up.low, up.placed), (15.0, lifted));
        assert_eq!(one(&up).spots, vec![7]);
    }
}

//! Which entity M2s (units, players, GameObjects, held items) stand in a WMO room.
//!
//! One verdict per light node at its anchor: the attach ray finds the nearest WMO face under it,
//! and indoors is that face's lighting class (`[node+0xc]`: outdoor iff `MOGI & 0x48`), not the
//! zone-text bit, which calls `0x40`-only streets indoors. The verdict decides the room's fog bit in each
//! part's `MeshTag` ([`crate::mesh_tag::with_verdict`]) and nothing of its light: that is one law indoors
//! and out.

use std::collections::HashSet;

use benilla_assets::{AdtTile, WmoModel};
use bevy::asset::AssetId;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::relationship::RelationshipTarget as _;
use bevy::ecs::world::DeferredWorld;
use bevy::mesh::MeshTag;
use bevy::prelude::*;

use crate::terrain_stream::TerrainStreamer;
use crate::wmo_portal::{indoor_verdict_at, IndoorVerdict, WmoPortalInstance};

/// Squared distance (yd²) before a re-test: an epsilon, since the reference re-runs a unit's
/// classify every tick (`0x69e280`).
const RESAMPLE_DIST_SQ: f32 = 1e-4;

/// Which WMO placements are resident — a generation counter the classifier re-evaluates entities on
/// (a building streaming in under a standing NPC must re-classify it even though it didn't move).
/// Rebuilt each frame by the streamer ([`crate::terrain_stream`]) from its live placements; the
/// down-ray itself reads the live [`WmoPortalInstance`]s, so this only carries the change signal.
#[derive(Resource, Default)]
pub struct WmoResidency {
    resident: HashSet<AssetId<WmoModel>>,
    generation: u32,
}

impl WmoResidency {
    /// The change counter — bumped whenever the resident set actually changes. Read by the per-unit
    /// room claim (`wmo_portal::track_unit_interiors`), whose re-test gate is otherwise movement
    /// alone: a building streaming in under a STANDING unit must still re-claim it.
    ///
    /// MONKEY (GO room claims): `pub` — a CARRIED light's room-claim set is keyed to a resident
    /// placement, so it must be rebuilt on the same tick a building streams in or out
    /// (`benilla_app::entities::carried_light`). Same generation, same gate, one counter.
    pub fn generation(&self) -> u32 {
        self.generation
    }

    /// Bumps the generation only on a real change, so the per-frame rebuild keeps anchors settled.
    pub(crate) fn update(&mut self, next: impl IntoIterator<Item = AssetId<WmoModel>>) {
        let next_ids: HashSet<AssetId<WmoModel>> = next.into_iter().collect();
        if next_ids != self.resident {
            self.resident = next_ids;
            self.generation = self.generation.wrapping_add(1);
        }
    }
}

/// One M2 batch's classifier membership, or `None` when `classified` is false (a WMO-display
/// part, whose surfaces say indoors through their own material). Every batch of a model takes it,
/// billboard cards included, all anchored at the model's net entity root, so a model never splits
/// across verdicts. The caller seeds the part's [`MeshTag`] (rig slot, fade alpha); the classifier
/// composes into it.
pub fn part_interior_lit(classified: bool, anchor: Entity) -> Option<(InteriorLit, ClassifiedBy)> {
    classified.then(|| (InteriorLit::default(), ClassifiedBy(anchor)))
}

/// Where an anchor stands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum AppliedLaw {
    Exterior,
    /// In a WMO room (an interior-class face is the nearest under the attach).
    Indoor,
}

/// The body model's vertex-box centre (model-local) on the net entity root: for a
/// [`ContainmentAttach`] anchor the attach point, the reference's `[node+0x5c]`.
#[derive(Component, Clone, Copy)]
pub struct BodyCenter(pub Vec3);

/// This anchor's node takes the containment attach from its bounding-box centre (`0x6a8c10`), not
/// the down-ray from its position (`0x6a8a20`): `[node+0x90]` bit 13, set from the TYPEMASK at node
/// creation (`0x613e10`/`0x670db0`) for GameObjects alone, forked at `0x6a86d0`. A GameObject's
/// origin often sits at or under its own floor.
#[derive(Component)]
pub struct ContainmentAttach;

/// A part's net entity root, its anchor; bevy keeps the anchor's [`LitParts`] in step.
#[derive(Component)]
#[relationship(relationship_target = LitParts)]
pub struct ClassifiedBy(pub Entity);

/// An anchor's parts, maintained by [`ClassifiedBy`]; never edited by hand.
#[derive(Component)]
#[relationship_target(relationship = ClassifiedBy)]
pub struct LitParts(Vec<Entity>);

/// An anchor's classification: its verdict and room, and the movement/residency re-test gate.
#[derive(Component)]
pub struct InteriorAnchor {
    law: AppliedLaw,
    /// The attach's room, `None` outside; kept while settled, as its fog gate tracks the camera.
    room: Option<crate::wmo_portal::WmoRoom>,
    /// That room's fog verdict, re-read every frame ([`anchor_room_fogged`]).
    fog: bool,
    /// The position and residency generation at the last ray: the re-test gate.
    last_pos: Vec3,
    generation: u32,
}

impl InteriorAnchor {
    /// MONKEY (fire GO lights): the room this anchor's own attach ray claimed — `None` outdoors.
    pub fn room(&self) -> Option<crate::wmo_portal::WmoRoom> {
        self.room
    }

    /// One line naming the verdict, for the inspect card's light readout (`crate::interact`).
    pub fn law_label(&self) -> &'static str {
        match self.law {
            AppliedLaw::Exterior => "outdoors",
            AppliedLaw::Indoor => "indoors",
        }
    }
}

/// Parts that joined an anchor since the last classifier run: the [`InteriorLit`] `on_add` hook
/// queues them, so a part joining a settled anchor (a gear swap indoors) still takes the standing
/// verdict. Drained every run; entries whose part is gone are dropped.
#[derive(Resource, Default)]
pub struct InteriorReauthor(Vec<Entity>);

/// One M2 entity part's classifier record; adding it queues the part, so a part joining a settled
/// anchor still takes the standing verdict.
#[derive(Component, Default)]
#[component(on_add = enqueue_new_part)]
pub struct InteriorLit {
    /// The verdict last written, the write gate; the anchor's [`InteriorAnchor`] is the authority.
    applied: Option<AppliedLaw>,
    /// The [`crate::mesh_tag::INTERIOR_FOG_BIT`] last written; it follows the camera, not the law.
    fogged: bool,
}

/// Queues a new part: one joining a settled anchor would get no verdict-change write otherwise.
fn enqueue_new_part(mut world: DeferredWorld, ctx: HookContext) {
    if let Some(mut queue) = world.get_resource_mut::<InteriorReauthor>() {
        queue.0.push(ctx.entity);
    }
}

/// The residency registry, the reauthor queue and the classifier.
pub(crate) struct InteriorPlugin;

impl Plugin for InteriorPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WmoResidency>()
            .init_resource::<InteriorReauthor>()
            // After the room flood: the fog half of a part's channel is the flood's `[0xca7f00]`
            // chain, and before it a camera move would read last frame's rooms.
            .add_systems(
                Update,
                classify_entity_interior
                    .after(crate::wmo_portal::WmoPvsSet)
                    .in_set(crate::lighting::LightingConsumeSet),
            );
    }
}

/// Classifies each entity anchor indoors or out by where it stands. An anchor rays again only
/// when it moves or a building streams; its parts are written only when its verdict or room fog
/// changes, or through [`InteriorReauthor`].
#[allow(clippy::type_complexity)]
pub fn classify_entity_interior(
    mut commands: Commands,
    time: Res<Time>,
    residency: Res<WmoResidency>,
    wmos: Res<Assets<WmoModel>>,
    instances: Query<(Entity, &WmoPortalInstance)>,
    streamer: Res<TerrainStreamer>,
    adt_tiles: Res<Assets<AdtTile>>,
    mut anchors: Query<(
        Entity,
        &GlobalTransform,
        &LitParts,
        Option<&mut InteriorAnchor>,
        Has<ContainmentAttach>,
        Option<&BodyCenter>,
    )>,
    mut queue: ResMut<InteriorReauthor>,
    part_anchors: Query<&ClassifiedBy>,
    // Fading parts included, or an entity streaming in indoors fades in under the outdoor fog.
    // The writes keep the tag's alpha, so the fade and the classifier never fight.
    mut parts: Query<(&mut InteriorLit, &mut MeshTag)>,
) {
    let _t0 = std::time::Instant::now();
    let (mut n_anchors, mut n_resolved, mut n_written) = (0usize, 0usize, 0usize);
    let mut resolve_us = 0.0f32;
    for (anchor, anchor_t, lit_parts, mut state, containment, center) in &mut anchors {
        n_anchors += 1;
        let pos = anchor_t.translation();
        let had_state = state.is_some();
        // A settled anchor skips the ray.
        if let Some(state) = state.as_deref_mut() {
            let settled = state.generation == residency.generation
                && pos.distance_squared(state.last_pos) < RESAMPLE_DIST_SQ;
            if settled {
                // The fog is not settled: its gate is the camera's chain, so a still unit leaves
                // and rejoins its building's MFOG as the camera walks between rooms.
                let fog = anchor_room_fogged(state.room, &instances);
                if state.fog != fog {
                    state.fog = fog;
                    n_written += write_anchor_parts(state.law, fog, lit_parts, &mut parts);
                }
                continue;
            }
        }
        n_resolved += 1;
        let _r = std::time::Instant::now();
        let (attach, attach_at) = attach_anchor(containment, center, anchor_t);
        let (law, room) =
            resolve_anchor_law(&wmos, &instances, &streamer, &adt_tiles, attach, attach_at);
        resolve_us += _r.elapsed().as_secs_f32() * 1e6;
        let fog = anchor_room_fogged(room, &instances);
        let changed = match state.as_deref_mut() {
            Some(state) => {
                let changed = state.law != law || state.fog != fog;
                state.law = law;
                state.room = room;
                state.fog = fog;
                state.last_pos = pos;
                state.generation = residency.generation;
                changed
            }
            None => {
                // `try_insert`: the anchor may carry a same-frame despawn already queued.
                commands.entity(anchor).try_insert(InteriorAnchor {
                    law,
                    room,
                    fog,
                    last_pos: pos,
                    generation: residency.generation,
                });
                true
            }
        };
        if !changed {
            continue;
        }
        // `WOW_INTERIOR_LOG=1` prints indoor verdicts and flips out of them, with the attach and
        // the point it probed; `=all` adds the first-resolve exteriors.
        let log = std::env::var("WOW_INTERIOR_LOG").ok();
        if log.is_some()
            && (law != AppliedLaw::Exterior || had_state || log.as_deref() == Some("all"))
        {
            let room = match room {
                Some(r) => format!(
                    " room g{} of {:?} · fog {}",
                    r.group,
                    r.instance,
                    if fog { "INTERIOR" } else { "scene (off-chain)" }
                ),
                None => String::new(),
            };
            eprintln!(
                "[interior] t {:.2} anchor {anchor:?} ({} parts) at ({:.1}, {:.1}, {:.1}) {} \
                 probe ({:.1}, {:.1}, {:.1}) -> {law:?}{room}",
                time.elapsed_secs(),
                lit_parts.len(),
                pos.x,
                pos.y,
                pos.z,
                match attach {
                    crate::wmo_portal::LightAttach::Containment => "containment",
                    crate::wmo_portal::LightAttach::DownRay => "down-ray",
                },
                attach_at.x,
                attach_at.y,
                attach_at.z,
            );
        }
        n_written += write_anchor_parts(law, fog, lit_parts, &mut parts);
    }
    // Drain the queue past each part's change gate: a fresh part has no record of the standing
    // verdict, which its anchor will not rewrite unprompted.
    for part in std::mem::take(&mut queue.0) {
        let Ok(edge) = part_anchors.get(part) else {
            continue; // despawned since enqueue
        };
        let Ok((_, _, _, Some(state), ..)) = anchors.get(edge.0) else {
            continue; // unresolved: the anchor's first resolve writes every part
        };
        let Ok((mut lit, mut tag)) = parts.get_mut(part) else {
            continue;
        };
        n_written += usize::from(write_part_law(
            state.law, state.fog, &mut lit, &mut tag, true,
        ));
    }
    // `WOW_INTERIOR_COST=1`: anchors visited and resolved, parts written, and the cost per frame.
    static COST: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *COST.get_or_init(|| std::env::var_os("WOW_INTERIOR_COST").is_some()) {
        // `WOW_COLUMN_COST=1` adds this lane's column-grid queries; `spanning` (oversized floor
        // slabs tested on every query) should read near zero.
        let column = if benilla_assets::column_grid::column_cost_enabled() {
            let (queries, binned, coarse, spanning) =
                benilla_assets::column_grid::take_column_query_stats();
            let tested = binned + coarse + spanning;
            let pct = if tested == 0 {
                0.0
            } else {
                100.0 * spanning as f32 / tested as f32
            };
            format!(
                " col_queries={queries} col_tested={tested} col_binned={binned} col_coarse={coarse} col_spanning={spanning} spanning_pct={pct:.1}"
            )
        } else {
            String::new()
        };
        eprintln!(
            "[interior-cost] anchors={n_anchors} resolved={n_resolved} parts_written={n_written} resolve_ms={:.2} total_ms={:.2}{column}",
            resolve_us / 1000.0,
            _t0.elapsed().as_secs_f32() * 1000.0
        );
    }
}

/// Writes every part of one anchor: the one loop the resolve and the fog gate share.
fn write_anchor_parts(
    law: AppliedLaw,
    fog: bool,
    lit_parts: &LitParts,
    parts: &mut Query<(&mut InteriorLit, &mut MeshTag)>,
) -> usize {
    let mut written = 0;
    for part in lit_parts.iter() {
        if let Ok((mut lit, mut tag)) = parts.get_mut(part) {
            written += usize::from(write_part_law(law, fog, &mut lit, &mut tag, false));
        }
    }
    written
}

/// Write one part's tag — the single place a part's verdict is authored. Change-gated on the
/// part's last-written record unless `force`. Returns whether it wrote.
///
/// `fog` is the INTERIOR_FOG_BIT, decided by the caller and orthogonal to the verdict: the
/// reference fogs a unit by its own interior classification **and** by whether the room it
/// attached to is on the camera's `[0xca7f00]` chain this frame (decision 1792 §4).
fn write_part_law(
    law: AppliedLaw,
    fog: bool,
    lit: &mut InteriorLit,
    tag: &mut MeshTag,
    force: bool,
) -> bool {
    if lit.applied == Some(law) && lit.fogged == fog && !force {
        return false;
    }
    lit.applied = Some(law);
    lit.fogged = fog;
    tag.0 = crate::mesh_tag::with_verdict(tag.0, fog);
    true
}

/// **Is this anchor's room on the camera's interior-fog chain this frame?** — the `[P+0x98]` half
/// of a unit's fog lane (decision 1792 §4). Fails CLOSED at every seam (no room, despawned
/// placement, a group past the set): the scene fog is what every un-gated draw already wears.
fn anchor_room_fogged(
    room: Option<crate::wmo_portal::WmoRoom>,
    instances: &Query<(Entity, &WmoPortalInstance)>,
) -> bool {
    let Some(room) = room else {
        return false;
    };
    let Ok((_, inst)) = instances.get(room.instance) else {
        return false;
    };
    inst.fogs_group(room.group)
}

/// The attach and its point, one fork at `0x6a86d0`: containment from the world bounding-box
/// centre (`[node+0x5c]`) for a GameObject, else the down-ray from the position (`[node+0xa8]`).
fn attach_anchor(
    containment: bool,
    center: Option<&BodyCenter>,
    anchor_t: &GlobalTransform,
) -> (crate::wmo_portal::LightAttach, Vec3) {
    use crate::wmo_portal::LightAttach;
    match (containment, center) {
        (true, Some(BodyCenter(center))) => {
            (LightAttach::Containment, anchor_t.transform_point(*center))
        }
        // No bounds yet: the origin, the down-ray's own point.
        (true, None) => (LightAttach::Containment, anchor_t.translation()),
        (false, _) => (LightAttach::DownRay, anchor_t.translation()),
    }
}

/// Rays one anchor: its verdict, and its room when indoors (only an indoor verdict keeps a room,
/// so the fog gate never fires on a unit on a porch).
fn resolve_anchor_law(
    wmos: &Assets<WmoModel>,
    instances: &Query<(Entity, &WmoPortalInstance)>,
    streamer: &TerrainStreamer,
    adt_tiles: &Assets<AdtTile>,
    attach: crate::wmo_portal::LightAttach,
    attach_at: Vec3,
) -> (AppliedLaw, Option<crate::wmo_portal::WmoRoom>) {
    let (verdict, claimed) = indoor_verdict_at(
        wmos,
        instances.iter(),
        streamer,
        adt_tiles,
        attach_at,
        attach,
    );
    match verdict {
        IndoorVerdict::Outdoors => (AppliedLaw::Exterior, None),
        IndoorVerdict::Indoors => (
            AppliedLaw::Indoor,
            claimed.map(|(instance, group)| crate::wmo_portal::WmoRoom {
                instance,
                group: group as u16,
            }),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    fn classifier_world() -> World {
        let mut world = World::new();
        world.init_resource::<Time>();
        world.init_resource::<WmoResidency>();
        world.init_resource::<Assets<WmoModel>>();
        world.init_resource::<Assets<AdtTile>>();
        world.init_resource::<TerrainStreamer>();
        world.init_resource::<InteriorReauthor>();
        world
    }

    /// A one-group placement whose interior-fog gate (the `[0xca7f00]` chain) is `gate`.
    fn placement_with_gate(world: &mut World, gate: bool) -> Entity {
        world
            .spawn(WmoPortalInstance {
                handle: Handle::default(),
                world_from_local: bevy::math::Affine3A::IDENTITY,
                name_set: 0,
                visible: vec![true],
                interior_fog: vec![gate],
                liquid_visited: vec![false],
                flooded: vec![None],
            })
            .id()
    }

    /// A settled indoor anchor in a one-group room whose fog gate is `gate`.
    fn settled_indoor_anchor(world: &mut World, gate: bool) -> Entity {
        let generation = world.resource::<WmoResidency>().generation;
        let instance = placement_with_gate(world, gate);
        world
            .spawn((
                GlobalTransform::default(),
                InteriorAnchor {
                    law: AppliedLaw::Indoor,
                    room: Some(crate::wmo_portal::WmoRoom { instance, group: 0 }),
                    fog: gate,
                    last_pos: Vec3::ZERO, // matches the transform: settled, no movement
                    generation,
                },
            ))
            .id()
    }

    fn spawn_part(world: &mut World, anchor: Entity, tag: u32) -> Entity {
        let (lit, edge) = part_interior_lit(true, anchor).unwrap();
        world.spawn((lit, edge, MeshTag(tag))).id()
    }

    /// A gear swap indoors: no verdict change and no movement, yet the new part gets the room's fog.
    #[test]
    fn a_fresh_part_on_a_settled_anchor_takes_the_standing_verdict() {
        let mut world = classifier_world();
        let anchor = settled_indoor_anchor(&mut world, true);
        let part = spawn_part(&mut world, anchor, crate::mesh_tag::rig_bits(4) | 63);

        world.run_system_once(classify_entity_interior).unwrap();

        let tag = world.get::<MeshTag>(part).unwrap().0;
        assert_eq!(
            tag & !crate::mesh_tag::INTERIOR_FOG_BIT,
            crate::mesh_tag::rig_bits(4) | 63,
            "rig and alpha kept"
        );
        assert_ne!(
            tag & crate::mesh_tag::INTERIOR_FOG_BIT,
            0,
            "and the room's fog bit, its gate being on"
        );
    }

    /// The `[P+0x98]` conjunct: when the camera, not the unit, takes the room off the chain, the
    /// unit returns to the scene fog with its verdict unchanged.
    #[test]
    fn a_settled_anchor_follows_its_rooms_fog_gate_without_moving() {
        let mut world = classifier_world();
        let anchor = settled_indoor_anchor(&mut world, true);
        let instance = world
            .get::<InteriorAnchor>(anchor)
            .unwrap()
            .room
            .unwrap()
            .instance;
        let part = spawn_part(&mut world, anchor, 0);
        world.run_system_once(classify_entity_interior).unwrap();
        let fog_of = |world: &World, part| {
            world.get::<MeshTag>(part).unwrap().0 & crate::mesh_tag::INTERIOR_FOG_BIT != 0
        };
        assert!(fog_of(&world, part), "gate on ⇒ the room's fog");

        world
            .get_mut::<WmoPortalInstance>(instance)
            .unwrap()
            .interior_fog[0] = false;
        world.run_system_once(classify_entity_interior).unwrap();
        assert!(!fog_of(&world, part), "gate off ⇒ back on the scene fog");
        assert_eq!(
            world.get::<InteriorLit>(part).unwrap().applied,
            Some(AppliedLaw::Indoor),
            "and the verdict is untouched — the unit is still standing in the same room"
        );

        world
            .get_mut::<WmoPortalInstance>(instance)
            .unwrap()
            .interior_fog[0] = true;
        world.run_system_once(classify_entity_interior).unwrap();
        assert!(fog_of(&world, part), "the camera comes back into the chain");
    }

    /// The card is a world root, not the model's child, yet names the same anchor; a WMO-display
    /// part classifies out entirely.
    #[test]
    fn a_models_billboard_card_takes_the_same_verdict_as_its_mesh_parts() {
        let mut world = classifier_world();
        let anchor = settled_indoor_anchor(&mut world, false);
        let mesh = spawn_part(&mut world, anchor, 0);
        world.entity_mut(anchor).add_child(mesh);
        let card = spawn_part(&mut world, anchor, crate::mesh_tag::alpha_bits(1.0));

        world.run_system_once(classify_entity_interior).unwrap();

        assert_eq!(
            world.get::<InteriorLit>(card).unwrap().applied,
            Some(AppliedLaw::Indoor),
            "the world-root card takes its model's verdict, not the world's"
        );
        assert_eq!(
            world.get::<InteriorLit>(mesh).unwrap().applied,
            world.get::<InteriorLit>(card).unwrap().applied,
        );
        assert!(part_interior_lit(false, anchor).is_none());
    }

    /// An entity streaming in indoors mid-fade takes the verdict during the ramp, alpha intact.
    #[test]
    fn an_anchor_whose_parts_are_all_fading_still_resolves_and_keeps_the_alpha() {
        let mut world = classifier_world();
        let anchor = settled_indoor_anchor(&mut world, false);
        let mid_ramp = crate::mesh_tag::alpha_bits(0.125);
        let part = spawn_part(&mut world, anchor, mid_ramp);
        world
            .entity_mut(part)
            .insert(crate::model_fade::RenderFade {
                started: 0.0,
                duration: 2.0,
                from: 0.0,
                to: 1.0,
                curve: crate::model_fade::FadeCurve::Cubic,
            });

        world.run_system_once(classify_entity_interior).unwrap();

        assert_eq!(
            world.get::<InteriorLit>(part).unwrap().applied,
            Some(AppliedLaw::Indoor)
        );
        assert_eq!(
            world.get::<MeshTag>(part).unwrap().0,
            crate::mesh_tag::with_verdict(mid_ramp, false),
        );
    }

    /// A Stratholme portcullis spawns 15 cm under its corridor slab, so only its centre rays into
    /// the room. The centre is model-local, so a scaled placement carries it through the transform.
    #[test]
    fn a_gameobject_anchors_at_its_box_centre_and_a_unit_at_its_position() {
        use crate::wmo_portal::LightAttach;

        let at = GlobalTransform::from(
            Transform::from_translation(Vec3::new(10.0, 100.0, -5.0)).with_scale(Vec3::splat(2.0)),
        );
        let centre = BodyCenter(Vec3::new(0.0, 3.5, 0.0));

        let (attach, anchor) = attach_anchor(true, Some(&centre), &at);
        assert_eq!(attach, LightAttach::Containment);
        assert_eq!(anchor, Vec3::new(10.0, 107.0, -5.0));

        let (attach, anchor) = attach_anchor(false, Some(&centre), &at);
        assert_eq!(attach, LightAttach::DownRay);
        assert_eq!(anchor, at.translation());

        let (attach, anchor) = attach_anchor(true, None, &at);
        assert_eq!(attach, LightAttach::Containment);
        assert_eq!(anchor, at.translation());
    }
}

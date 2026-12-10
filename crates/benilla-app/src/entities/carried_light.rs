//! Carried M2 lights: the point lights an entity's models bring, beside the placed ones
//! (`benilla_world::terrain_stream`'s `spawn_lights_for`). The reference makes no distinction:
//! `0x718960` gathers every drawn model's `type == 1` lights each frame, attached children included
//! (`0x7191b9`, `0x719286`), at the live bone matrix into the one scene light DB (`0x71b650`,
//! `0x71bb60`), so a held torch lights the ground. Each light here rides its host bone's joint.

use benilla_assets::coords::wow_to_bevy;
use benilla_assets::ModelLight;
use bevy::prelude::*;

use benilla_world::lighting::{
    ShadowProxyLight, SpellFxLight, SyntheticFireLight, WorldPointLight,
};
use benilla_world::static_gx::LightOwner;
use benilla_world::terrain_stream::point_light;

// MONKEY (spell light): the effect-side lifecycle this file's spawn helper stamps on — the
// envelope, the budget and the kill switch all live beside the rest of the effect lifecycle
// (`spell_fx::lifecycle`), because that is what a spell light's lifetime IS.
// MONKEY (area spell light): `AreaSpellLight` too — the persistent ground lane's marker, stamped
// here beside the rest of a spell light's tags.
use super::spell_fx::{
    spell_lights_enabled, AreaSpellLight, SpellLight, SpellLightMode, SPELL_BURST_SPAN,
};

/// Spawn a point light child for each casting M2 light of an entity's model. A light whose bone
/// `joint` resolves rides that joint at `position − bone_pivot`; one without (a held item has no
/// skeleton, a `-1` bone) hangs off `frame` in model space. As children, the lights leave with a
/// gear change, a despawn or a mount transition.
pub(super) fn spawn_carried_lights(
    commands: &mut Commands,
    lights: &[ModelLight],
    frame: Entity,
    joint: impl Fn(i16) -> Option<Entity>,
) {
    for l in lights {
        if !l.def.casts() {
            continue; // directionals feed an ambient term; a static `0` visibility key is dark
        }
        // MONKEY (carried light stability): a SYNTHESISED light (`fire_light` — the imp's hand
        // flames, a brazier GameObject, a fire elemental) does NOT ride its host bone; an
        // AUTHORED one still does.
        //
        // The distinction is what the position MEANS. An authored light block is a fixture an
        // artist put on a bone, and `0x718960` re-registering it through the live bone matrix is
        // the reference's own behaviour — the held torch that tracks the swinging hand, and that
        // case takes the boneless arm below anyway (a held item spawns no skeleton). A synthesised
        // one is a stand-in for a whole flame VOLUME whose position we GUESSED off the emitter
        // record: it is already approximate to within the flame's own size, and riding a hand bone
        // through an idle animation adds high-frequency motion that every consumer downstream
        // reads as an EVENT rather than as a wobble. The per-vertex nearest-3 in `point_light_sum`
        // re-ranks; and the cube-shadow cache tripped its 0.1 yd staleness test
        // (`torch_shadow::map_publishable`) every single frame and withdrew its map, which
        // `TorchTable::pack` answers by forcing that slot's cross-fade weight to 0 with no ramp —
        // a full-strength shadow toggling at frame rate. That is the reported "the imp produces a
        // DISCO with its light".
        //
        // The rest pose is identity about the pivot ([`ModelLight::bone_pivot`]), so hanging the
        // light off `frame` at the raw model-space `def.position` puts it EXACTLY where the bone
        // ride puts it in the rest pose — and `frame` is the model root, so the light still
        // follows the unit's own motion with zero lag. Only the animation is dropped.
        let host = if l.synthetic { None } else { joint(l.def.bone) };
        let (parent, local) = match host {
            Some(j) => (
                j,
                [
                    l.def.position[0] - l.bone_pivot[0],
                    l.def.position[1] - l.bone_pivot[1],
                    l.def.position[2] - l.bone_pivot[2],
                ],
            ),
            None => (frame, l.def.position),
        };
        // MONKEY (spell light): a SPELL/FIREWORK-derived light is not a carried FIXTURE and does
        // not take this lane's rules. It has an onset, a lifecycle envelope and a budget, and it
        // never flickers — all of which live on [`SpellLight`]. The branch is here because the
        // firework GameObject arrives HERE: its shell (`World\Goober\G_Firework0*`) is a GO model
        // like any other, so the entity lane is the only place its light can be born.
        if let Some(fx) = l.spell {
            spawn_spell_light_child(
                commands,
                parent,
                local,
                SpellLightSource {
                    color: l.def.diffuse_color,
                    intensity: l.def.diffuse_intensity,
                    kind: fx.kind,
                    onset: fx.onset,
                },
                // A GameObject that carries a spell light IS a one-shot: a firework shell, a
                // trigger's effect model. Nothing on this lane holds.
                SpellLightMode::Burst {
                    span: SPELL_BURST_SPAN,
                },
            );
            continue;
        }
        let mut glow = commands.spawn((
            point_light(l.def.diffuse_color, l.def.diffuse_intensity),
            Transform::from_translation(wow_to_bevy(local)),
            Visibility::default(),
        ));
        // MONKEY (fire GO lights): a light we DERIVED from the model's flame emitter is tagged, so
        // the packer can ride the live `fireLightGain` over it (and only over it). The entity lanes
        // take synthetic lights: a placed brazier GameObject, a fire elemental, a flaming helm have
        // no MOLT fixture standing beside them the way a WMO's own wall torches do.
        if l.synthetic {
            glow.insert(SyntheticFireLight);
        }
        // MONKEY (torch owner exclusion): and the light's OWNER — the model frame it belongs to.
        // Same bug as the placed lane's (`terrain_stream::spawn`'s `tag_light_owner`): the flame
        // sits INSIDE the thing that burns it, so a placed brazier GameObject was the nearest
        // occluder on all six of its own cube faces and stamped a black disc on the ground under
        // itself. No `WorldObject` exists at this spawn site — a carried light's host is a net
        // entity, not a placement — so the identity is the FRAME, and the caster gather asks
        // "is this part a descendant of it?" (`LightOwner::Instance`).
        glow.insert(LightOwner::Instance(frame));
        // MONKEY (flame flicker): a carried flame breathes like any other — the imp's hand fire, a
        // held torch, a brazier GameObject. It is safe on THIS lane specifically because the
        // modulation touches neither position nor reach: the settle logic
        // ([`CarriedLightMotion`]) and the shadow slot's staleness test all
        // key on where the light IS, and none of them can see a brightness change. The seed mixes
        // the light's model-space offset with its PARENT, so two imps in one room never burn in
        // step (position alone would give every copy of a model the same phase).
        if let Some(kind) = benilla_world::lighting::flame_kind_for(
            l.flame,
            l.synthetic,
            l.def.diffuse_color,
            l.def.diffuse_intensity,
        ) {
            let seed = benilla_world::lighting::flicker_seed(wow_to_bevy(local))
                ^ parent.to_bits().rotate_left(11) as u32;
            glow.insert(benilla_world::lighting::FlameFlicker::new(kind, seed));
        }
        let glow = glow.id();
        commands.entity(parent).add_child(glow);
    }
}

/// MONKEY (spell light): spawn the ONE spell light a luminous effect model carries, as a child of
/// that effect's root. `false` when the model carries none — which is the great majority of the
/// corpus (frost, nature, arcane, shadow and everything unnamed synthesise nothing at all), and
/// when the env kill switch `WOW_SPELL_LIGHT=0` is set.
///
/// `root` is the effect INSTANCE's root entity — the kit instance's attach node, the missile, the
/// dest-anchored plant, the firework's GameObject frame. That parentage is the whole lifetime
/// contract: every one of those lanes despawns its root when the effect ends (the reap, the
/// arrival, the expiry), and a child light goes with it. There is no separate reaping path to get
/// wrong, and no `on_owner_loss` case to answer — a light is not a particle pool and never drains.
///
/// The light hangs at the emitter's own model-space position, exactly as a synthesised fire light
/// does, and does NOT ride a bone: a synthesised light stands for a whole flame VOLUME whose
/// position was inferred, and riding an animating joint adds motion that the shadow/claim lanes
/// read as an event (the same reasoning [`spawn_carried_lights`] gives for its `l.synthetic` arm).
pub(super) fn spawn_spell_light(
    commands: &mut Commands,
    lights: &[benilla_assets::ModelLight],
    root: Entity,
    mode: SpellLightMode,
) -> bool {
    let Some((l, fx)) = lights.iter().find_map(|l| l.spell.map(|fx| (l, fx))) else {
        return false;
    };
    spawn_spell_light_child(
        commands,
        root,
        l.def.position,
        SpellLightSource {
            color: l.def.diffuse_color,
            intensity: l.def.diffuse_intensity,
            kind: fx.kind,
            onset: fx.onset,
        },
        mode,
    )
    .is_some()
}

/// MONKEY (area spell light): the ONE light a persistent ground effect throws, hung on the
/// DynamicObject anchor itself so it lives and dies with the area object.
///
/// `kind` is the area lane's own verdict ([`benilla_formats::area_light_kind`] — the model path,
/// then the spell's school, then the model's hue), and it is handed in rather than read back off
/// the model because **the model routinely has nothing to read**: Flamestrike's burning patch and
/// Explosive Trap's are flat animated decals with zero particle emitters, so
/// `synthesize_spell_light` returns `None` for exactly the effects this feature is about. Where the
/// model DOES carry a synthesised light we take its colour, intensity and onset (the artist's own
/// ramp beats any default); where it does not we light it from the school's hue at the area
/// fallback rung.
///
/// The light hangs [`AREA_LIGHT_LIFT`](benilla_formats::AREA_LIGHT_LIFT) above the emitter's own
/// point — a dynobj sits ON the ground, and the faithful `1/(0.7d + 0.03d²)` falloff at `d → 0`
/// would blow out the terrain under the centre while the rim of the same patch got nothing.
///
/// `radius` is the wire `DYNAMICOBJECT_RADIUS`: it sizes the interior pool
/// ([`benilla_formats::area_reach`], not the shared intensity bucket — an area effect's footprint
/// is stated on the wire and guessing it from particle size would be a worse answer than the one we
/// were handed) and it is the impact dedupe's test radius.
pub(super) fn spawn_area_spell_light(
    commands: &mut Commands,
    lights: &[benilla_assets::ModelLight],
    kind: benilla_formats::SpellLightKind,
    anchor: Entity,
    radius: f32,
) -> bool {
    if !kind.lights() {
        return false;
    }
    // The model's own synthesised light, if it has one — its `SpellLightInfo` is deliberately NOT
    // read: the school is the area lane's (handed in above, school column included) and the onset
    // is a fact about an emitter's FIRST pass, i.e. a fuse, on an object that loops until the
    // server destroys it. The ground catches when the object appears.
    let synth = lights.iter().find(|l| l.spell.is_some());
    let (local, source) = match synth {
        Some(l) => (
            l.def.position,
            SpellLightSource {
                color: benilla_formats::area_color(kind, Some(l.def.diffuse_color)),
                intensity: l.def.diffuse_intensity,
                kind,
                onset: 0.0,
            },
        ),
        // The decal-only half: no emitter to read, so the school's own hue at the area rung, hung
        // over the object's origin (its model has no emitter position either).
        None => (
            [0.0, 0.0, 0.0],
            SpellLightSource {
                color: benilla_formats::area_color(kind, None),
                intensity: benilla_formats::AREA_FALLBACK_INTENSITY,
                kind,
                onset: 0.0,
            },
        ),
    };
    let lifted = [
        local[0],
        local[1],
        local[2] + benilla_formats::AREA_LIGHT_LIFT,
    ];
    // The breathing phase: seeded from the anchor's bits so two overlapping patches swell out of
    // step, and stable for the light's whole life (it is baked into the mode, never re-rolled).
    let phase = (anchor.to_bits() % 1000) as f32 * 0.006_283_2;
    let Some(glow) = spawn_spell_light_child(
        commands,
        anchor,
        lifted,
        source,
        SpellLightMode::Area { phase },
    ) else {
        return false;
    };
    let reach = benilla_formats::area_reach(radius);
    commands.entity(glow).insert((
        AreaSpellLight { radius },
        // The pool's own size, stated rather than bucketed — see [`benilla_formats::area_reach`].
        benilla_world::lighting::LightReach(reach),
    ));
    if benilla_assets::trace::enabled() {
        // Beside the shared `spell light` line the helper already wrote: the two numbers only an
        // area light has, so "did the patch light, and how big was its pool" is answered from the
        // trace instead of by eye.
        benilla_assets::trace::line(
            "fx",
            &format!("area light e={glow} radius={radius:.1} reach={reach:.1}"),
        );
    }
    true
}

/// What one spell light is made of, as its spawn site knows it — the synthesised model light's
/// numbers, or (MONKEY (area spell light)) the area lane's school-derived stand-in for a model that
/// carries none.
struct SpellLightSource {
    /// Linear RGB, hue preserved.
    color: [f32; 3],
    /// The authored `diffuse_intensity` the [`point_light`] recipe scales.
    intensity: f32,
    /// The school, for the trace and any future per-school gain.
    kind: benilla_formats::SpellLightKind,
    /// Seconds from the instance's birth before the light comes up (a firework's fuse).
    onset: f32,
}

/// The shared body of the two spawn sites (the effect lanes' [`spawn_spell_light`] and the
/// entity lane's firework branch): one `PointLight` child at `local` (WoW model space, relative to
/// `parent`), carrying the tags every spell light must have.
///
/// The tag set is three separate promises, and each one is load-bearing:
/// - [`SyntheticFireLight`] — this light was INVENTED, not authored, so the packer's synthetic gain
///   owns it and the `WOW_POINTS_DUMP` census counts it as one.
/// - [`SpellFxLight`] — MONKEY (spellLightGain): the world-side twin of [`SpellLight`], and the
///   one thing benilla-world is told about a spell light. It OVERRIDES the tag above in the
///   packer's gain fold: a spell row takes `spellLightGain`, never `fireLightGain` (they compose
///   nowhere — see [`benilla_world::lighting::SpellFxLight`] for why the marker is world-side
///   rather than `SpellLight` itself moving down).
/// - [`SpellLight`] — the envelope and the budget ([`advance_spell_lights`] /
///   [`budget_spell_lights`]), and the handle any future per-school gain targets.
///
/// No [`FlameFlicker`](benilla_world::lighting::FlameFlicker), deliberately: the flicker makes a
/// fire breathe, and a spell light already has a shape of its own. The two together read as the
/// effect stuttering rather than as fire.
///
/// `None` when the kill switch is off — so a caller can tell "disabled" from "this model has no
/// light", though neither has any further consequence.
fn spawn_spell_light_child(
    commands: &mut Commands,
    parent: Entity,
    local: [f32; 3],
    fx: SpellLightSource,
    mode: SpellLightMode,
) -> Option<Entity> {
    if !spell_lights_enabled() {
        return None;
    }
    let lit = point_light(fx.color, fx.intensity);
    // Born DARK and raised by the envelope: the onset is real time (a firework's fuse), and a
    // light that showed its full strength on its first frame and only then ramped would flash
    // once before every effect it belongs to.
    let base = lit.intensity;
    let glow = commands
        .spawn((
            WorldPointLight {
                intensity: 0.0,
                ..lit
            },
            Transform::from_translation(wow_to_bevy(local)),
            Visibility::default(),
            SyntheticFireLight,
            SpellFxLight,
            SpellLight::new(base, fx.onset, mode),
            // The same owner exclusion every carried light takes: the flame sits INSIDE the thing
            // that burns it, so the effect's own meshes must not occlude their own light.
            LightOwner::Instance(parent),
        ))
        .id();
    commands.entity(parent).add_child(glow);
    if benilla_assets::trace::enabled() {
        benilla_assets::trace::line(
            "fx",
            &format!(
                "spell light e={glow} school={} onset={:.2} base={base:.1}",
                fx.kind.label(),
                fx.onset
            ),
        );
    }
    Some(glow)
}

/// MONKEY (carried light stability): how far a carried light may drift and still count as standing
/// still. Deliberately HALF `torch_shadow`'s 0.1 yd cache-staleness radius: the settle test has to
/// be the stricter of the two, or a light could qualify as a shadow caster while already sitting
/// far enough from its baked map to have that map withdrawn again on the next step.
const STILL_DRIFT: f32 = 0.05;

/// MONKEY (carried light stability): how long a carried light must hold still before it may cast.
/// Long enough that a pet fidgeting between waypoints never qualifies, short enough that a placed
/// brazier GameObject is eligible well inside the first second it exists.
const STILL_HOLD: f32 = 0.75;

/// MONKEY (carried light stability): how long a carried light has been standing still, so the
/// torch-shadow lane can refuse a MOVING one.
///
/// The cube-shadow cache is built for fixtures that do not move: a slot keeps its baked depth only
/// while its fixture stays within 0.1 yd of where the map was baked
/// (`torch_shadow::map_publishable`), and a slot whose map is withdrawn has its cross-fade weight
/// forced to 0 with no ramp (`static_gx::torch_depth`'s `TorchTable::pack`). A walking bearer
/// crossed that threshold every frame, which is a full-strength shadow blinking at frame rate —
/// and worse, it burned the lane's global two-rebuilds-a-frame budget re-baking a mesh that was
/// stale again immediately, starving the STATIC candles around it so those flickered too. One
/// pet's shadow is not worth that.
///
/// A carried light is not excluded outright, because the same `ChildOf` spawn path carries the
/// stationary cases the shadow lane was written for: a GM-placed brazier GameObject in the Lion's
/// Pride Inn, a campfire. Those settle within [`STILL_HOLD`] and cast normally; only things that
/// actually move are refused. Refusal is a *candidacy* verdict, so an incumbent that starts
/// walking is cross-faded out by the lane's own eviction path rather than cut.
#[derive(Component)]
pub(crate) struct CarriedLightMotion {
    /// World position at the last frame the light was judged to have MOVED. Not re-anchored while
    /// it is still, so a slow creep accumulates and eventually trips the test — which is right,
    /// because the shadow cache's own staleness test is likewise absolute from the bake point.
    last: Vec3,
    /// Seconds held within [`STILL_DRIFT`] of `last`, capped at [`STILL_HOLD`]. The cap is what
    /// keeps a settled light a pure READ: no field write, so no change tick, so nothing
    /// downstream is woken by a light that is doing nothing.
    still_for: f32,
}

impl CarriedLightMotion {
    /// Has this light held still long enough to be trusted with a cached cube shadow?
    pub(crate) fn settled(&self) -> bool {
        self.still_for >= STILL_HOLD
    }
}

/// MONKEY (carried light stability): maintain [`CarriedLightMotion`] for every carried light.
///
/// `PostUpdate`, **after transform propagation**, for the same reason the packer is there: a
/// carried light is a child of a moving parent, so its `GlobalTransform` is only this frame's once
/// `Propagate` has run. `update_torch_shadows` reads the verdict in `Last`, i.e. later in the same
/// frame — never one stale.
#[allow(clippy::type_complexity)] // one Bevy system's full input set
pub(crate) fn track_carried_light_motion(
    mut commands: Commands,
    time: Res<Time>,
    mut lights: Query<
        (Entity, &GlobalTransform, Option<&mut CarriedLightMotion>),
        (
            With<WorldPointLight>,
            With<ChildOf>,
            Without<ShadowProxyLight>,
        ),
    >,
) {
    let dt = time.delta_secs();
    for (light, gt, motion) in &mut lights {
        let p = gt.translation();
        match motion {
            Some(mut m) => {
                if p.distance_squared(m.last) > STILL_DRIFT * STILL_DRIFT {
                    m.last = p;
                    m.still_for = 0.0;
                } else if m.still_for < STILL_HOLD {
                    m.still_for += dt;
                }
            }
            // Born moving: a light that spawns mid-stride must not be eligible on its first frame
            // merely because it has no history yet.
            None => {
                commands.entity(light).try_insert(CarriedLightMotion {
                    last: p,
                    still_for: 0.0,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use benilla_formats::M2Light;
    use std::time::Duration;

    fn light(light_type: u16, bone: i16, position: [f32; 3], visibility_off: bool) -> ModelLight {
        ModelLight {
            def: M2Light {
                light_type,
                bone,
                position,
                bone_z: [0.0, 0.0, 1.0],
                ambient_color: [1.0; 3],
                ambient_intensity: 0.0,
                diffuse_color: [0.466_666_7, 0.290_196_1, 0.133_333_34], // the real torch's warm orange
                diffuse_intensity: 3.0,
                attenuation_start: 1.388_889,
                attenuation_end: 2.222_222_3,
                visibility_off,
            },
            bone_pivot: [1.0, 0.0, 0.5],
            synthetic: false,
            flame: false,
            spell: None,
        }
    }

    /// Only casting lights spawn (the gather's gate in `0x718960`), each a child of its bone's
    /// joint at `position − bone_pivot`; colour × intensity survives the packer's `intensity / 4π`.
    #[test]
    fn only_casting_lights_spawn_and_they_ride_their_bone() {
        let mut app = App::new();
        let frame = app.world_mut().spawn(Transform::IDENTITY).id();
        let joint = app.world_mut().spawn(Transform::IDENTITY).id();
        let lights = [
            light(1, 3, [2.0, 0.0, 1.5], false),  // casts, on bone 3
            light(0, 3, [2.0, 0.0, 1.5], false),  // directional → ambient term, never a GL light
            light(1, 3, [2.0, 0.0, 1.5], true),   // point but authored dark
            light(1, -1, [0.0, 0.0, 4.0], false), // casts, boneless → the frame itself
        ];
        app.world_mut().commands().queue(move |world: &mut World| {
            let mut q = world.commands();
            spawn_carried_lights(&mut q, &lights, frame, move |bone| {
                (bone == 3).then_some(joint)
            });
        });
        app.world_mut().flush();

        let mut spawned: Vec<(Entity, Vec3, Entity)> = app
            .world_mut()
            .query::<(Entity, &WorldPointLight, &Transform, &ChildOf)>()
            .iter(app.world())
            .map(|(e, _, t, c)| (e, t.translation, c.parent()))
            .collect();
        // Spawn order, i.e. light-table order: `Entity`'s own `Ord` is not index-ascending.
        spawned.sort_by_key(|(e, ..)| e.index());
        assert_eq!(
            spawned.len(),
            2,
            "the directional and the dark one stay out"
        );

        assert_eq!(spawned[0].2, joint);
        assert_eq!(spawned[0].1, wow_to_bevy([1.0, 0.0, 1.0]));
        // Boneless: off the frame in model space, as a held item's light always is.
        assert_eq!(spawned[1].2, frame);
        assert_eq!(spawned[1].1, wow_to_bevy([0.0, 0.0, 4.0]));

        let pl = app
            .world()
            .entity(spawned[0].0)
            .get::<WorldPointLight>()
            .unwrap();
        let recovered = pl.intensity / (4.0 * std::f32::consts::PI);
        assert!(
            (pl.color[0] * recovered - 1.4).abs() < 1e-3,
            "colour × intensity survives the packing"
        );
    }

    /// GOLDEN — MONKEY (carried light stability). A SYNTHESISED light does NOT ride its host
    /// bone even when the instance carries that joint: it hangs off the model FRAME at the raw
    /// model-space position, i.e. exactly where the bone ride would put it in the REST pose. The
    /// frame is the model root, so the light still follows the unit with zero lag; what is dropped
    /// is the per-frame animation swing that made the imp's green pool strobe (it re-ranked the
    /// shaders' per-vertex nearest-3 and invalidated the cube-shadow cache every frame).
    #[test]
    fn a_synthetic_light_stays_on_the_rest_pose_pivot() {
        let mut app = App::new();
        let frame = app.world_mut().spawn(Transform::IDENTITY).id();
        let joint = app.world_mut().spawn(Transform::IDENTITY).id();
        let mut synth = light(1, 3, [2.0, 0.0, 1.5], false);
        synth.synthetic = true;
        synth.flame = true; // MONKEY (flame flicker): the flame route — the imp's hand fire
        let lights = [synth];
        app.world_mut().commands().queue(move |world: &mut World| {
            let mut q = world.commands();
            spawn_carried_lights(&mut q, &lights, frame, move |bone| {
                (bone == 3).then_some(joint)
            });
        });
        app.world_mut().flush();

        let spawned: Vec<(Vec3, Entity)> = app
            .world_mut()
            .query::<(&WorldPointLight, &Transform, &ChildOf)>()
            .iter(app.world())
            .map(|(_, t, c)| (t.translation, c.parent()))
            .collect();
        assert_eq!(spawned.len(), 1);
        assert_eq!(spawned[0].1, frame, "the frame, never the joint");
        assert_eq!(
            spawned[0].0,
            wow_to_bevy([2.0, 0.0, 1.5]),
            "raw model-space position, NOT rebased by the bone pivot"
        );
        // The tag still rides it: the packer must keep folding `fireLightGain` over this one.
        assert!(app
            .world_mut()
            .query::<&SyntheticFireLight>()
            .iter(app.world())
            .next()
            .is_some());
    }

    /// GOLDEN — MONKEY (carried light stability). A carried light earns its cube-shadow
    /// eligibility by HOLDING STILL for [`STILL_HOLD`], and loses it the instant it moves further
    /// than [`STILL_DRIFT`]. This is what keeps a walking bearer out of `torch_shadow`'s candidate
    /// set: a moving fixture invalidates its cached depth map every frame, and a withdrawn map
    /// zeroes that slot's cross-fade weight with no ramp — a shadow blinking at frame rate.
    #[test]
    fn a_carried_light_casts_only_after_it_holds_still() {
        let mut app = App::new();
        app.insert_resource(Time::<()>::default());
        app.add_systems(Update, track_carried_light_motion);
        let bearer = app.world_mut().spawn(Transform::IDENTITY).id();
        let light = app
            .world_mut()
            .spawn((
                WorldPointLight {
                    color: [1.0, 1.0, 1.0],
                    intensity: 0.0,
                    range: 48.0,
                },
                Transform::IDENTITY,
                GlobalTransform::IDENTITY,
                ChildOf(bearer),
            ))
            .id();

        // First sight of it: history exists, but nothing has been HELD yet.
        app.update();
        let settled = |app: &App, e: Entity| {
            app.world()
                .entity(e)
                .get::<CarriedLightMotion>()
                .is_some_and(CarriedLightMotion::settled)
        };
        assert!(!settled(&app, light), "born moving is not settled");

        // A second of standing still clears the hold.
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(1.0));
        app.update();
        assert!(settled(&app, light), "held still past STILL_HOLD");

        // One stride and it is disqualified again, with no credit for the second it banked.
        *app.world_mut()
            .entity_mut(light)
            .get_mut::<GlobalTransform>()
            .unwrap() = GlobalTransform::from_translation(Vec3::new(1.0, 0.0, 0.0));
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(1.0 / 60.0));
        app.update();
        assert!(!settled(&app, light), "moved further than STILL_DRIFT");
    }
}

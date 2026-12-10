//! A placed model's point lights, particle emitters and ribbon trails, baked at its placement.

use benilla_assets::coords::wow_to_bevy;
use benilla_assets::{ModelEmitter, ModelLight};
use benilla_formats::WmoLight;
use bevy::prelude::*;

use crate::lighting::WorldPointLight;
use crate::particles;

/// Unit intensity in the `PointLight` convention, which the packer's `/(4π)` undoes to exactly
/// `diffuse_color × diffuse_intensity`; `wow_model.wgsl` applies the falloff `1/(0.7d + 0.03d²)`.
const POINT_LIGHT_INTENSITY: f32 = 4.0 * std::f32::consts::PI;
/// The ≤3-nearest selection radius (yd) around the lit unit's anchor, not a cutoff (a GL light has
/// none; att(48 yd) ≈ 0.01), wide enough to reach a hall's fixtures ~20 yd from its centre.
const POINT_LIGHT_RANGE: f32 = 48.0;
/// MONKEY (wmo exterior points): how close an authored MOLT fixture has to stand to a prop's flame
/// (yd) for that flame's SYNTHESISED light to be dropped as a duplicate. The vanilla convention is
/// a MOLT authored at the flame itself, so the real pairs sit well under a yard apart; 2.5 yd
/// covers a bracket-mounted torch whose fixture the artist put at the wall instead, without
/// reaching the next prop along a street (Stormwind's street lamps are ≥ 8 yd apart).
const MODD_SYNTH_DEDUPE: f32 = 2.5;

/// The [`WorldPointLight`] for an authored M2 or WMO MOLT light, `color` its linear RGB. As in the
/// reference it lights terrain, M2s and WMO walls, each taking its unit's ≤3 nearest, diffuse only.
pub fn point_light(color: [f32; 3], intensity_scale: f32) -> WorldPointLight {
    WorldPointLight {
        color,
        intensity: POINT_LIGHT_INTENSITY * intensity_scale.max(0.0),
        range: POINT_LIGHT_RANGE,
    }
}

fn spawn_point_light(
    commands: &mut Commands,
    world: Vec3,
    color: [f32; 3],
    intensity_scale: f32,
    // MONKEY (fire GO lights): tag a SYNTHESISED source so the packer can ride the live
    // `fireLightGain` cvar over it without respawning the world
    // ([`crate::lighting::SyntheticFireLight`]).
    synthetic: bool,
    // MONKEY (flame flicker): the fire this source IS, or `None` for anything that merely shines
    // (a lamp behind glass, a neutral fill light). Decided once by
    // [`crate::lighting::flame_kind_for`] — one rule, every lane — and the phase SEED is taken here
    // from the light's own world position, so two candles on one table are never in step and a
    // fixture keeps its phase across a stream-out/stream-in.
    flame: Option<crate::lighting::FlameKind>,
    // MONKEY (interior attenuation): the source's AUTHORED attenuation end (yd) where the record
    // carries a usable one — i.e. a WMO MOLT fixture, and nothing else. `None` for every M2 light,
    // whose authored pair is a template default rather than a reach; the packer buckets those from
    // intensity instead ([`crate::lighting::m2_light_reach`], and see [`crate::lighting::LightReach`]
    // for the corpus evidence).
    reach: Option<f32>,
    out: &mut Vec<Entity>,
) {
    let mut e = commands.spawn((
        point_light(color, intensity_scale),
        Transform::from_translation(world),
    ));
    if synthetic {
        e.insert(crate::lighting::SyntheticFireLight);
    }
    if let Some(kind) = flame {
        e.insert(crate::lighting::FlameFlicker::new(
            kind,
            crate::lighting::flicker_seed(world),
        ));
    }
    if let Some(reach) = reach.filter(|r| *r > 0.5) {
        e.insert(crate::lighting::LightReach(reach));
    }
    out.push(e.id());
}

/// Spawn a [`WorldPointLight`] for each casting `type==1` (point) **M2** light of a prop at `transform` (the
/// campfire/torch/brazier/lantern sources). Position is M2 model space at rest (bone matrix identity at
/// rest), placed via the prop's transform like the emitters — a placed prop never animates its light
/// bone, so the rest pose is exact here (the entity path, whose bones DO move, rides joints instead).
///
/// MONKEY (fire GO lights): `synthetic` says whether this lane accepts lights DERIVED from a
/// model's flame emitter ([`benilla_assets::ModelLight::synthetic`]). The ADT map-doodad lane does
/// — an outdoor campfire or wall torch has nothing else to light it.
///
/// MONKEY (wmo exterior points) / MONKEY (interior prop lights): the **WMO MODD prop lane now does
/// too — everywhere, indoors included.** It was first opened for EXTERIOR-class groups only (a
/// street, a courtyard, a porch), on the reasoning that a building's artists put a companion MOLT
/// fixture at each of its indoor torch flames, so a synthesised twin would double-light exactly the
/// rooms the interior lane is calibrated against. That assumption is FALSE for most buildings: the
/// `benilla-extract wmolamps` sweep counts 14,937 props across 506 roots whose model would
/// synthesise a light, and only 4,477 of them (30%) have an authored MOLT fixture within
/// [`MODD_SYNTH_DEDUPE`]. The Stormwind Bank's ceiling lanterns, the Crawford Winery's lanterns and
/// the Wizard's Sanctum's candelabras are all in the other 70%, and they lit nothing at all — the
/// reported bug. The DEDUPE, not the group class, is what stops the double-lighting where the
/// assumption did hold (the abbey pairs 41 of its 42 flames with a fixture; the inn 8 of 33).
///
/// `molt_world` is the same placement's authored MOLT fixtures in world space — that DUPLICATE
/// GUARD, applied to the synthesised light's own world position (the flame, not the prop origin,
/// which is why the check is here and not at resolve time).
pub(super) fn spawn_lights_for(
    commands: &mut Commands,
    lights: &[ModelLight],
    transform: Transform,
    synthetic: bool,
    molt_world: &[Vec3],
    out: &mut Vec<Entity>,
) {
    // MONKEY (spell light): `l.spell.is_none()` keeps the PLACED lane exactly as it was. The spell
    // route (`fire_light::synthesize_spell_light`) lights effect models and fireworks, whose whole
    // premise — a light that exists for the length of one cast, budgeted and enveloped — belongs to
    // the entity lanes that reap it with its effect. A spell model placed as scenery must not enter
    // a table built for fixtures that stand still for minutes.
    for l in lights
        .iter()
        .filter(|l| (synthetic || !l.synthetic) && l.spell.is_none())
    {
        let def = &l.def;
        if !def.casts() {
            continue; // directional lights feed an ambient term; a static `0` visibility key is dark
        }
        let world = transform.transform_point(wow_to_bevy(def.position));
        if l.synthetic
            && molt_world
                .iter()
                .any(|p| p.distance_squared(world) < MODD_SYNTH_DEDUPE * MODD_SYNTH_DEDUPE)
        {
            continue; // an authored MOLT fixture already stands at this flame
        }
        spawn_point_light(
            commands,
            world,
            def.diffuse_color,
            def.diffuse_intensity,
            l.synthetic,
            // MONKEY (flame flicker): the flame route burns whatever colour it is; the lamp route
            // never does; an authored block burns iff it was authored warm.
            crate::lighting::flame_kind_for(
                l.flame,
                l.synthetic,
                def.diffuse_color,
                def.diffuse_intensity,
            ),
            None, // an M2 light authors no usable reach — the packer buckets it
            out,
        );
    }
}

/// Spawn a [`WorldPointLight`] for each omni (`type==0`) **WMO MOLT** light at the building's `transform` (the
/// interior fixture sources — forge fire, inn fireplaces, chapel candles/chandeliers). These radiate onto
/// the NPCs/doodads near each fixture and onto the building's own walls/floor (decision 0273). Position
/// is WMO model space. The MOLT curve is the same fixed WoW falloff as the M2 path — byte-verified
/// (wow-re wmo-molt-runtime: the disk attenStart/End do not shape the GL falloff) and confirmed live in
/// the reference GL trace (committed c/l/q = 0/0.7/0.03, diffuse = colour × intensity, ambient 0).
///
/// MODERN (lighting, step B): a fixture claims no rooms. It lights whatever its reach covers, and
/// walls stop it where it casts a shadow — one light list, real occlusion.
pub(super) fn spawn_wmo_lights_for(
    commands: &mut Commands,
    lights: &[WmoLight],
    transform: Transform,
    out: &mut Vec<Entity>,
) {
    for l in lights {
        if !l.is_omni() {
            continue; // spot/directional/ambient MOLT types are not point sources
        }
        let world = transform.transform_point(wow_to_bevy(l.position));
        spawn_point_light(
            commands,
            world,
            l.color,
            l.intensity,
            false, // a MOLT fixture is authored, never synthesised
            // MONKEY (flame flicker): an authored fixture burns iff it was authored WARM. The MOLT
            // corpus is overwhelmingly candles and wall torches at that hue; what the warmth test
            // holds back is the neutral-white fill lights artists park in halls (which must stay
            // dead steady) and the cold magic sources.
            crate::lighting::flame_kind_for(false, false, l.color, l.intensity),
            // MONKEY (interior attenuation): the fixture's authored `attenuation_end` (`+0x2c`) —
            // the reference's own fold window (wow-re `trace-forensics-abbey-interior-d3d` §4), and
            // the number that turns a 10-candle inn from a uniform warm wash into ten pools. The
            // 48 yd `PointLight::range` beside it stays what it always was: candidacy, not reach.
            Some(l.attenuation_end),
            out,
        );
    }
}

/// The **one draw-set gate a placed model's emitters share** — the quad clouds and the ribbon
/// trails alike, built once per placement so the two families can never be handed different
/// answers about whether their model is in the frame's scene.
///
/// `fade` is the owner's bounding sphere as `(radius, MODEL-space centre)`; the world centre is the
/// placement applied to it — the same point the doodad's own visibility gate measures to.
/// `instance` is the WMO placement this model's doodad set belongs to (`None` for an ADT map
/// doodad), carrying the exterior-window exemption for a prop of the building the camera is
/// standing in (0786). `groups` are the rooms of that placement which name this prop — `None` or
/// empty ⇒ **no room gate**, which is the mesh path's own `d.groups.is_empty()` arm, spelled once
/// here so the two cannot diverge (0689/1289). It is borrowed rather than owned because the shared
/// `Arc` is exactly what wants cloning, and an ADT map doodad — the tens-of-thousands case — must
/// not allocate an empty one per placement to say "I have no rooms".
pub(super) fn emitter_fade(
    transform: Transform,
    fade: (f32, Vec3),
    instance: Option<Entity>,
    groups: Option<&std::sync::Arc<[u16]>>,
) -> particles::EmitterFade {
    let room = instance.zip(groups.filter(|g| !g.is_empty()));
    particles::EmitterFade {
        instance,
        room: room.map(|(instance, groups)| crate::wmo_portal::WmoGroupVis {
            instance,
            groups: groups.clone(),
        }),
        ..particles::EmitterFade::sphere(fade.0, transform.transform_point(fade.1))
    }
}

/// Spawns a model's emitters into `out`. With an anim `host` each rides its bone's anchor, which
/// holds a bone that never animates at its rest pivot, so riding is exact for every emitter.
pub(super) fn spawn_emitters_for(
    commands: &mut Commands,
    emitters: &[ModelEmitter],
    transform: Transform,
    host: Option<&super::assemble::PlacementHost>,
    fade: &particles::EmitterFade,
    out: &mut Vec<Entity>,
) {
    let arm = host.and_then(|h| h.arm);
    for em in emitters {
        let owner = host
            .and_then(|h| h.anchor(em.def.bone))
            .map(|a| (a, em.bone_pivot));
        if let Some(e) = particles::spawn_emitter(
            commands,
            em,
            transform,
            particles::EmitterFrames {
                owner,
                anchor: None, // anchor at the placement: an animated bone never drags the cloud
                // An animated doodad's rig goes only when its placement unloads, the model's end,
                // so the pool is freed rather than left draining at the old spot.
                on_owner_loss: particles::OwnerLoss::Free,
                ..default()
            },
            // A placed doodad re-rolls its variation every play window, so its emitters read the
            // slot and clip time off the host's live player, as the reference's animate kernel
            // (`0x714260`) does for every model.
            match arm {
                Some(root) => particles::EmitClock::Host(root),
                None => particles::EmitClock::Pinned,
            },
        ) {
            commands.entity(e).insert(fade.clone());
            out.push(e);
        }
    }
}

/// Spawns a model's ribbon trails, each riding its host bone's anchor or, on a static placement,
/// `fallback_owner`; a trail despawns with its owner, so none joins a despawn list.
pub(super) fn spawn_ribbons_for(
    commands: &mut Commands,
    ribbons: &[benilla_assets::ModelRibbon],
    transform: Transform,
    host: Option<&super::assemble::PlacementHost>,
    fallback_owner: Option<Entity>,
    // The emitters' gate, carried because a joint or submesh owner states no fade sphere or rooms.
    fade: &particles::EmitterFade,
) {
    let arm = host.and_then(|h| h.arm);
    for rb in ribbons {
        let (owner, use_pivot) = match host.and_then(|h| h.anchor(rb.def.bone)) {
            Some(a) => (a, true),
            None => match fallback_owner {
                Some(e) => (e, false),
                None => continue, // nothing to ride (an entity-less placement)
            },
        };
        // The `+0xc0` enable gate reads the live sequence, as the emitters do; an unanimated
        // placement has no clock and rests in `Stand`.
        crate::ribbons::spawn_ribbon(
            commands,
            rb,
            owner,
            use_pivot,
            transform.scale.max_element(),
            arm.map_or(
                crate::ribbons::RibbonSeq::Fixed(0),
                crate::ribbons::RibbonSeq::Host,
            ),
            // No model-alpha source: a placed prop / effect instance is always drawn.
            None,
            Some(fade.clone()),
        );
    }
}

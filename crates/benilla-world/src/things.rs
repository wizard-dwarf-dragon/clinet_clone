//! Which thing a part of the world belongs to, as the rendering interface carries it
//! (`InstanceData::belongs_to`, `PointLight::belongs_to`): a number all parts of one thing share. A
//! lamp's flame sits inside the lamp, so the lamp's own body must not block its light.
//!
//! A placed prop is one thing, and so is a character with all it wears and carries. A building is
//! none, except that a small piece of it may be a lamp built into it: each such piece is a thing.

use std::hash::{DefaultHasher, Hash, Hasher};

use bevy::platform::collections::HashMap;
use bevy::prelude::*;

use crate::interact::WorldObject;
use crate::lighting::WorldPointLight;
use crate::model_render::ModelKind;
use crate::static_gx::LightOwner;

/// How far up from a part its thing is looked for; a cycle could not hang the frame.
const MOST_PARENTS: usize = 64;

/// A number for `what`, never 0.
fn number(what: impl Hash) -> u32 {
    let mut h = DefaultHasher::new();
    what.hash(&mut h);
    ((h.finish() >> 32) as u32).max(1)
}

/// The thing a placed prop is.
fn placed(owner: LightOwner) -> u32 {
    number(owner)
}

/// The thing a piece of the scenery belongs to: `piece` is its place among its region's.
pub(crate) fn of_scenery(object: &WorldObject, piece: usize) -> u32 {
    let owner = LightOwner::placement(object);
    match object.kind {
        ModelKind::Wmo => number((owner, piece)),
        _ => placed(owner),
    }
}

/// The thing a model drawn on its own belongs to.
pub(crate) fn of_model(
    part: Entity,
    object: Option<&WorldObject>,
    parents: &Query<&ChildOf>,
) -> u32 {
    match object {
        Some(o) if o.kind == ModelKind::Doodad => placed(LightOwner::placement(o)),
        Some(o) if o.kind == ModelKind::Wmo => 0,
        _ => number(top_of(part, parents)),
    }
}

/// The thing a lamp belongs to, where its spawn said so.
pub(crate) fn of_owner(owner: &LightOwner, parents: &Query<&ChildOf>) -> u32 {
    match owner.instance() {
        Some(frame) => number(top_of(frame, parents)),
        None => placed(*owner),
    }
}

/// The topmost parent: a character for its body, its gear and the torch in its hand.
fn top_of(part: Entity, parents: &Query<&ChildOf>) -> Entity {
    let mut at = part;
    for _ in 0..MOST_PARENTS {
        match parents.get(at) {
            Ok(parent) => at = parent.parent(),
            Err(_) => break,
        }
    }
    at
}

/// The things of lamps whose spawn named none: a building's own lights stand in lamps that are
/// placed beside them, or built into its walls. Found where the scenery is registered.
#[derive(Resource, Default)]
pub(crate) struct LampThings(pub HashMap<Entity, u32>);

/// The lamps whose spawn named no thing.
pub(crate) type LooseLamps<'w, 's> =
    Query<'w, 's, (Entity, &'static GlobalTransform), (With<WorldPointLight>, Without<LightOwner>)>;

/// The loose lamps that appeared.
pub(crate) type NewLooseLamps<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static GlobalTransform),
    (Added<WorldPointLight>, Without<LightOwner>),
>;

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    #[test]
    fn a_torch_in_a_hand_is_part_of_whoever_holds_it() {
        let mut world = World::new();
        let holder = world.spawn_empty().id();
        let body = world.spawn(ChildOf(holder)).id();
        let hand = world.spawn(ChildOf(body)).id();
        let other = world.spawn_empty().id();
        world
            .run_system_once(move |parents: Query<&ChildOf>| {
                let light = of_owner(&LightOwner::Instance(hand), &parents);
                assert_ne!(light, 0);
                assert_eq!(light, of_model(body, None, &parents));
                assert_ne!(light, of_model(other, None, &parents));
            })
            .unwrap();
    }

    #[test]
    fn a_prop_is_one_thing_and_a_building_is_not() {
        let named = |kind, label: &str| WorldObject {
            kind,
            label: label.into(),
            id: 7,
            detail: String::new(),
        };
        let lantern = named(ModelKind::Doodad, "lantern.m2");
        assert_eq!(of_scenery(&lantern, 0), of_scenery(&lantern, 5));
        assert_ne!(
            of_scenery(&lantern, 0),
            of_scenery(&named(ModelKind::Doodad, "chair.m2"), 0)
        );
        let inn = named(ModelKind::Wmo, "inn.wmo");
        assert_ne!(of_scenery(&inn, 0), of_scenery(&inn, 1));
    }
}

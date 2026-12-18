//! The Bevy adapter: implements the rendering interface ([`renderer::Renderer`]) by translating
//! each call into Bevy's own work.
//!
//! Bevy's rendering code reads Bevy resources, so the adapter's translation of a light call is to
//! deliver the records into its resource [`SceneLight`], which that code reads. A call made by the
//! game is taken by [`BevyAdapter`] and put in the [`Inbox`]; the adapter's plugin schedules its
//! two delivery steps, which take the calls out and write [`SceneLight`]
//! (renderer-interface.md, section 3d).
//!
//! The adapter cannot know where in the game's frame its calls are made, so program start-up
//! hands it one [`Slot`] per delivery step: the place in the frame, after the call is made and
//! before anything reads the delivered light, where the step runs. Make the pair with [`new`]: the
//! adapter goes to the game behind the interface, the plugin into the Bevy app.

use std::sync::{Arc, Mutex, PoisonError};

use bevy::ecs::intern::Interned;
use bevy::ecs::schedule::{ScheduleLabel, SystemSet};
use bevy::prelude::*;
use render_records::{FrameLight, LightTable, SkySource};
use renderer::Renderer;

/// The frame's light as the adapter delivered it: what Bevy's rendering code reads (the light
/// packer, the fog effects, the sky, the clouds, the water, the shadow rig).
#[derive(Resource, Default)]
pub struct SceneLight {
    /// Sun, sky, fog and the directional shadow's weight.
    pub frame: FrameLight,
    /// Every point light, nearest the camera first.
    pub table: LightTable,
}

impl SceneLight {
    /// The delivered sun's direction, toward the sun.
    pub fn to_sun(&self) -> Vec3 {
        Vec3::from_array(self.frame.sun.direction)
    }

    /// The delivered moon's direction, toward the moon.
    pub fn to_moon(&self) -> Vec3 {
        Vec3::from_array(self.frame.moon.direction)
    }

    /// The travel direction of the body above the horizon (the sun by day, the moon by night):
    /// the body the one shadow map holds, and the light the water body still lights by until W3.
    /// The CPU twin of `scene::shadow_travel()`.
    pub fn shadow_travel(&self) -> Vec3 {
        let f = &self.frame;
        let body = if f.sun.direction[1] > 0.0 {
            &f.sun
        } else {
            &f.moon
        };
        -Vec3::from_array(body.direction)
    }
}

/// The calls taken by the adapter and not yet delivered into Bevy's world.
#[derive(Default)]
struct Pending {
    sky: Option<([f32; 3], SkySource, SkySource)>,
    light: Option<(FrameLight, LightTable)>,
}

/// What the adapter and its delivery steps share: the calls taken, not yet delivered.
#[derive(Resource, Clone, Default)]
struct Inbox(Arc<Mutex<Pending>>);

impl Inbox {
    fn with<T>(&self, f: impl FnOnce(&mut Pending) -> T) -> T {
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// The adapter the game calls, behind the interface.
pub struct BevyAdapter {
    inbox: Inbox,
}

/// A place in the frame where a delivery step runs: a schedule, and a system set in it that the
/// game orders after the call it delivers and before every reader of what it delivers.
#[derive(Clone, Copy, Debug)]
pub struct Slot {
    /// The schedule the step runs in.
    pub schedule: Interned<dyn ScheduleLabel>,
    /// The set the step runs in.
    pub set: Interned<dyn SystemSet>,
}

impl From<(Interned<dyn ScheduleLabel>, Interned<dyn SystemSet>)> for Slot {
    fn from((schedule, set): (Interned<dyn ScheduleLabel>, Interned<dyn SystemSet>)) -> Self {
        Self { schedule, set }
    }
}

impl Slot {
    /// The place `set` holds in `schedule`.
    pub fn new(schedule: impl ScheduleLabel, set: impl SystemSet) -> Self {
        Self {
            schedule: schedule.intern(),
            set: set.intern(),
        }
    }
}

/// Adds the adapter's side to a Bevy app: the [`Inbox`], [`SceneLight`], and the two delivery
/// steps, each in the slot it was given.
pub struct BevyAdapterPlugin {
    inbox: Inbox,
    sky: Slot,
    light: Slot,
}

/// The adapter and its plugin, sharing one inbox. `sky` is where the delivery of
/// [`Renderer::submit_sky`] runs, `light` where the delivery of [`Renderer::submit_light`] runs.
pub fn new(sky: Slot, light: Slot) -> (BevyAdapter, BevyAdapterPlugin) {
    let inbox = Inbox::default();
    (
        BevyAdapter {
            inbox: inbox.clone(),
        },
        BevyAdapterPlugin { inbox, sky, light },
    )
}

impl Plugin for BevyAdapterPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(self.inbox.clone())
            .init_resource::<SceneLight>()
            .add_systems(self.sky.schedule, deliver_sky.in_set(self.sky.set))
            .add_systems(self.light.schedule, deliver_light.in_set(self.light.set));
    }
}

impl Renderer for BevyAdapter {
    fn submit_sky(&mut self, sky: [f32; 3], sun: SkySource, moon: SkySource) {
        self.inbox.with(|p| p.sky = Some((sky, sun, moon)));
    }

    fn submit_light(&mut self, light: FrameLight, lights: LightTable) {
        self.inbox.with(|p| p.light = Some((light, lights)));
    }
}

/// Delivers the sky submitted this frame into [`SceneLight`]. Writes only what changed, so a
/// reader that watches for changes sees one only when the sky moved.
fn deliver_sky(inbox: Res<Inbox>, mut scene: ResMut<SceneLight>) {
    let Some((sky, sun, moon)) = inbox.with(|p| p.sky.take()) else {
        return;
    };
    let f = &scene.frame;
    if f.sun != sun || f.moon != moon || f.sky != sky {
        let f = &mut scene.frame;
        f.sun = sun;
        f.moon = moon;
        f.sky = sky;
    }
}

/// Delivers the light submitted this frame into [`SceneLight`]. Writes only what changed.
fn deliver_light(inbox: Res<Inbox>, mut scene: ResMut<SceneLight>) {
    let Some((frame, table)) = inbox.with(|p| p.light.take()) else {
        return;
    };
    if scene.frame != frame {
        scene.frame = frame;
    }
    if scene.table != table {
        scene.table = table;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use render_records::PointLight;

    #[derive(SystemSet, Clone, Copy, PartialEq, Eq, Hash, Debug)]
    enum Place {
        Sky,
        Light,
    }

    fn app() -> (App, BevyAdapter) {
        let (adapter, plugin) = new(
            Slot::new(Update, Place::Sky),
            Slot::new(Update, Place::Light),
        );
        let mut app = App::new();
        app.configure_sets(Update, Place::Sky.before(Place::Light))
            .add_plugins(plugin);
        (app, adapter)
    }

    #[test]
    fn a_submitted_light_is_delivered_into_the_scene_light_unchanged() {
        let (mut app, mut adapter) = app();
        let sun = SkySource {
            direction: [0.0, 1.0, 0.0],
            strength: 2.0,
            ..SkySource::default()
        };
        let light = FrameLight {
            sun,
            far_clip: 777.0,
            ..FrameLight::default()
        };
        let table = LightTable::new(vec![PointLight {
            reach: 9.0,
            ..PointLight::default()
        }]);
        adapter.submit_light(light, table.clone());
        app.update();
        let scene = app.world().resource::<SceneLight>();
        assert_eq!(scene.frame, light);
        assert_eq!(scene.table, table);
        assert_eq!(scene.to_sun(), Vec3::Y);
    }

    #[test]
    fn the_sky_is_delivered_alone_and_leaves_the_rest_of_the_frame() {
        let (mut app, mut adapter) = app();
        let before = FrameLight {
            far_clip: 123.0,
            ..FrameLight::default()
        };
        adapter.submit_light(before, LightTable::default());
        app.update();
        let moon = SkySource {
            direction: [0.0, -1.0, 0.0],
            ..SkySource::default()
        };
        adapter.submit_sky([0.5; 3], SkySource::default(), moon);
        app.update();
        let scene = app.world().resource::<SceneLight>();
        assert_eq!(scene.frame.sky, [0.5; 3]);
        assert_eq!(scene.frame.moon, moon);
        assert_eq!(scene.frame.far_clip, 123.0);
    }

    #[test]
    fn with_nothing_submitted_nothing_changes() {
        let (mut app, _adapter) = app();
        app.update();
        let tick = app.world().resource_ref::<SceneLight>().last_changed();
        app.update();
        assert_eq!(
            app.world().resource_ref::<SceneLight>().last_changed(),
            tick
        );
    }
}

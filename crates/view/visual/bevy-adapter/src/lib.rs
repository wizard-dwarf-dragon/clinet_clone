//! The Bevy adapter: implements the rendering interface ([`renderer::Renderer`]) by translating
//! each call into Bevy's own work.
//!
//! Bevy's rendering code reads Bevy resources, so the adapter's translation of a light call is to
//! deliver the records into its resource [`SceneLight`], which that code reads. A call made by the
//! game is taken by [`BevyAdapter`] and delivered by the adapter's own systems, [`deliver_sky`]
//! and [`deliver_light`], scheduled straight after the game's describing systems, so every reader
//! sees this frame's light at the same point in the frame as before the interface. Today the
//! game's lighting plugin schedules them; the adapter's own plugin is to (ledger row L1c).
//!
//! Make the pair with [`new`]: the adapter goes to the game behind the interface, the plugin into
//! the Bevy app.

use std::sync::{Arc, Mutex, PoisonError};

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

/// What the adapter and its delivering systems share. Public only because the delivering systems
/// name it; its contents are the adapter's alone.
#[derive(Resource, Clone, Default)]
pub struct Inbox(Arc<Mutex<Pending>>);

impl Inbox {
    fn with<T>(&self, f: impl FnOnce(&mut Pending) -> T) -> T {
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// The adapter the game calls, behind the interface.
pub struct BevyAdapter {
    inbox: Inbox,
}

/// Adds the adapter's side to a Bevy app: [`SceneLight`] and what the delivering systems read.
/// [`deliver_sky`] and [`deliver_light`] run after the systems that call the interface; today the
/// game's lighting plugin schedules them (ledger row L1c).
pub struct BevyAdapterPlugin {
    inbox: Inbox,
}

/// The adapter and its plugin, sharing one inbox.
pub fn new() -> (BevyAdapter, BevyAdapterPlugin) {
    let inbox = Inbox::default();
    (
        BevyAdapter {
            inbox: inbox.clone(),
        },
        BevyAdapterPlugin { inbox },
    )
}

impl Plugin for BevyAdapterPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(self.inbox.clone())
            .init_resource::<SceneLight>();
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
pub fn deliver_sky(inbox: Res<Inbox>, mut scene: ResMut<SceneLight>) {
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
pub fn deliver_light(inbox: Res<Inbox>, mut scene: ResMut<SceneLight>) {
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

    fn app() -> (App, BevyAdapter) {
        let (adapter, plugin) = new();
        let mut app = App::new();
        app.add_plugins(plugin)
            .add_systems(Update, (deliver_sky, deliver_light).chain());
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

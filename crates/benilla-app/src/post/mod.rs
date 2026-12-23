//! MONKEY (post): optional world-camera effects around the adapter's end step: bloom and the sun
//! shafts add light in front of it, grading and sharpening work on screen brightness behind it.

mod bloom;
// MONKEY (visualfix): crate-visible for `rendered_minute` (volumetric fog).
pub(crate) mod grading;
// GFX (sharpening): RCAS, after the glow's filter passes.
mod rcas;
mod sun_shafts;

pub(crate) struct PostPlugin;

impl bevy::prelude::Plugin for PostPlugin {
    fn build(&self, app: &mut bevy::prelude::App) {
        app.add_plugins(bloom::BloomPlugin);
        app.add_plugins(grading::GradingPlugin);
        app.add_plugins(rcas::SharpenPlugin);
        app.add_plugins(sun_shafts::SunShaftsPlugin);
    }
}

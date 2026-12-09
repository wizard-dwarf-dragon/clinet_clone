//! MONKEY (post): optional world-camera effects ahead of FFXGlow's gamma clamp.

mod bloom;
// GFX (auto-exposure): crate-visible to `bloom` for the render-graph edge.
mod exposure;
// MONKEY (visualfix): crate-visible for `rendered_minute` (volumetric fog).
pub(crate) mod grading;
// GFX (sharpening): RCAS, after the glow's filter passes.
mod rcas;
mod sun_shafts;
// MODERN (lighting model): the tone curve, after bloom and before grading.
mod tone;

pub(crate) struct PostPlugin;

impl bevy::prelude::Plugin for PostPlugin {
    fn build(&self, app: &mut bevy::prelude::App) {
        app.add_plugins(bloom::BloomPlugin);
        app.add_plugins(exposure::ExposurePlugin);
        app.add_plugins(grading::GradingPlugin);
        app.add_plugins(rcas::SharpenPlugin);
        app.add_plugins(sun_shafts::SunShaftsPlugin);
        app.add_plugins(tone::TonePlugin);
    }
}

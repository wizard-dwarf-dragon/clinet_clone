//! The `world-viewer` launcher: boots the `benilla-world` engine with no game attached, so an
//! engine system that needs a gameplay resource fails here, a coupling no compiler sees. Like
//! `benilla`, a shim that carries the build stamp, so a new commit recompiles only these lines.

use benilla_world::build_id::BuildId;
use benilla_world::{Delivery, Rendering};

fn main() -> benilla_world::AppExit {
    // The rendering interface: the Bevy adapter plugged in behind it, every call counted. The
    // one place that chooses the adapter (renderer-interface.md, section 3d).
    // DO NOT REMOVE the `Counting` wrapper: the adapter checks its world table against the counts.
    let (adapter, adapter_plugin) =
        bevy_adapter::new(Delivery::Sky.place().into(), Delivery::Light.place().into());
    let counted = renderer::Counting::new(adapter);
    let adapter_plugin = adapter_plugin.checked_by(counted.meter());
    benilla_world::worldview::run(
        BuildId {
            version: env!("CARGO_PKG_VERSION"),
            describe: env!("BENILLA_GIT_DESCRIBE"),
            sha: env!("BENILLA_GIT_SHA"),
            short: env!("BENILLA_GIT_SHORT"),
            date: env!("BENILLA_GIT_DATE"),
            profile: env!("BENILLA_PROFILE"),
        },
        benilla_water::ImprovedWaterPlugin { cache_dir: None },
        Rendering::new(counted),
        adapter_plugin,
    )
}

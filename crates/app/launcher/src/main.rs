//! The `benilla` launcher: a shim that carries the build stamp, so a new commit recompiles these
//! few lines and relinks instead of rebuilding `benilla-app`.

use benilla_app::BuildId;
use benilla_world::{Delivery, Rendering};

fn main() -> benilla_app::AppExit {
    // The rendering interface: the Bevy adapter plugged in behind it, every call counted. The
    // one place that chooses the adapter (renderer-interface.md, section 3d).
    // DO NOT REMOVE the `Counting` wrapper: the adapter checks its world table against the counts.
    let (adapter, adapter_plugin) =
        bevy_adapter::new(Delivery::Sky.place().into(), Delivery::Light.place().into());
    let counted = renderer::Counting::new(adapter);
    let adapter_plugin = adapter_plugin.checked_by(counted.meter());
    benilla_app::run(
        BuildId {
            version: env!("CARGO_PKG_VERSION"),
            describe: env!("BENILLA_GIT_DESCRIBE"),
            sha: env!("BENILLA_GIT_SHA"),
            short: env!("BENILLA_GIT_SHORT"),
            date: env!("BENILLA_GIT_DATE"),
            profile: env!("BENILLA_PROFILE"),
        },
        Rendering::new(counted),
        adapter_plugin,
    )
}

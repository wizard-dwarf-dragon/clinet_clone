//! The renderer the game runs on.
//!
//! The game makes its rendering calls on the rendering interface (`renderer::Renderer`), called on
//! this type: `<ActiveRenderer as Renderer>::render_device_create_buffer(&device, &desc)`. This is
//! the one place that names an adapter; another engine's adapter is chosen here, nowhere else.

/// The renderer the game runs on: the Bevy adapter.
pub type ActiveRenderer = bevy_adapter::BevyAdapter;

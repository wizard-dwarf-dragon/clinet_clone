//! UnitXP_SP3's `UnitXP("notify", …)`: ask the window manager for the player's attention.
//!
//! The mod's two spellings are `"taskbarIcon"` (flash the taskbar entry) and `"systemSound"` (a
//! Windows `MessageBeep`), and both are documented to do nothing while the game has focus. Both
//! reach **one** request here, winit's `request_user_attention`, because that is the one attention
//! channel a window manager offers portably: it is literally the taskbar flash on Windows, the
//! dock bounce on macOS and the urgency hint on X11/Wayland. There is no portable system beep, and
//! a client that played a sound through its own mixer instead would be claiming to have played the
//! desktop's alert when it had not (`docs/ADDON_COMPAT.md`).

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy::winit::WinitWindows;

use benilla_ui::script::UiScript;

/// Drain the VM's `UnitXP("notify", …)` asks onto the primary window.
///
/// `Informational` rather than `Critical`: the mod's own notify is "something happened while you
/// were alt-tabbed", not a demand, and `Critical` keeps bouncing until the window is focused on
/// macOS. A request made while the window already has focus is dropped by winit itself, which is
/// the mod's own "only takes effect when the game is in the background".
pub(crate) fn drain_attention_requests(
    script: Option<NonSendMut<UiScript>>,
    // `Option`: a headless run (`$WOW_CAPTURE`, the test harness) has no winit at all, and a
    // required `NonSend` there is a hard panic rather than a missing alert.
    windows: Option<NonSend<WinitWindows>>,
    primary: Query<Entity, With<PrimaryWindow>>,
) {
    let Some(mut script) = script else {
        return;
    };
    let asks = script.take_attention_requests();
    if asks.is_empty() {
        return;
    }
    let (Some(windows), Ok(entity)) = (windows, primary.single()) else {
        return;
    };
    let Some(window) = windows.get_window(entity) else {
        return;
    };
    window.request_user_attention(Some(winit::window::UserAttentionType::Informational));
}

/// The one system this module adds, after the tick: the requests are Lua's own, queued by handlers
/// the tick dispatched, and an alert must not wait a frame.
pub(crate) struct WindowAttentionPlugin;

impl Plugin for WindowAttentionPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            drain_attention_requests.after(crate::ui_script::UiInput),
        );
    }
}

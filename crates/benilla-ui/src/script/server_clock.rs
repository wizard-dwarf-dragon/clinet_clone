//! The server's wall clock ([`ServerClock`]), pushed once per minute for ClassicAPI's
//! `C_DateAndTime` (`compat/classic_api/date_and_time.rs`). 1.12's own Lua reaches only
//! `GetGameTime()`'s hour and minute, with no date, so this is new data rather than a re-shape.

use super::ServerClock;

impl super::UiScript {
    /// Push (or clear, with `None`) the server's broken-down wall clock.
    pub fn set_server_clock(&mut self, clock: Option<ServerClock>) {
        self.model_mut().server_clock = clock;
    }
}

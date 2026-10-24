//! The self player's own cast machinery ([`SelfCast`]): the reference's cast globals, which live
//! in `benilla-app`'s resources and have no descriptor field, pushed once per tick for nampower's
//! `GetCurrentCastingInfo` and `GetCastInfo` (`compat/nampower.rs`).

use super::SelfCast;

impl super::UiScript {
    /// Push this tick's self-cast snapshot.
    pub fn set_self_cast(&mut self, cast: SelfCast) {
        self.model_mut().self_cast = cast;
    }
}

//! The self player's posture ([`SelfMovement`]): not 1.12 data at all, fed once per tick for
//! ClassicAPI's `State` namespace (`IsSwimming`/`IsMounted`/`IsIndoors`/`IsOutdoors`/
//! `GetShapeshiftFormID`).
//!
//! **SuperWoW publishes three of these under the same names, not lowercase ones.** Its own string
//! pool lists `IsSwimming`, `IsMounted` and `IsIndoors` with that exact capitalisation (an earlier
//! note here guessed at `isIndoors`, which would have been a second global nothing calls), so this
//! one feed answers both mods and there is nothing to alias. `GetSpeed` is SuperWoW's alone: the
//! run and swim rates, carried on the same snapshot (`compat/superwow.rs`).

use super::SelfMovement;

impl super::UiScript {
    /// Push this tick's self-movement snapshot.
    pub fn set_self_movement(&mut self, movement: SelfMovement) {
        self.model_mut().self_movement = movement;
    }
}

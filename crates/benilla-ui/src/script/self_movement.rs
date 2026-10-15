//! The self player's posture ([`SelfMovement`]): not 1.12 data at all, fed once per tick for
//! ClassicAPI's `State` namespace (`IsSwimming`/`IsMounted`/`IsIndoors`/`IsOutdoors`/
//! `GetShapeshiftFormID`) and, eventually, SuperWoW's own lowercase-initial siblings of the same
//! facts.

use super::SelfMovement;

impl super::UiScript {
    /// Push this tick's self-movement snapshot.
    pub fn set_self_movement(&mut self, movement: SelfMovement) {
        self.model_mut().self_movement = movement;
    }
}

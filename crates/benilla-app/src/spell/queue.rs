//! nampower's explicit spell queue: the three slots behind `QueueSpellByName`, `QueueScript` and
//! `ChannelStopCastingNextTick`.
//!
//! **What this is, and what it deliberately is not.** Upstream's queue has two halves. One is the
//! Lua surface — "remember this spell and send it when the client will accept it" — and that is
//! what is built here. The other intercepts **every ordinary press**, so a keypress during a cast
//! is held rather than refused; that half is governed by `NP_QueueCastTimeSpells`,
//! `NP_QueueInstantSpells`, `NP_QueueTargetingSpells` and friends, and it is **not** built. It is
//! not a binding: it changes how every key in the game feels, it is the one piece whose bugs are
//! double-casts and dropped casts, and it is not something to switch on as a side effect of
//! porting three function names. Those CVars stay stored-only in `cvars.rs`, which says so at
//! each row.
//!
//! So: a spell reaches a slot only because Lua asked, and leaves it the moment the client would
//! accept that press anyway.
//!
//! **Three slots, because upstream has three and its own event says so.** `SPELL_QUEUE_EVENT`'s
//! first argument is `0` on-swing queued, `1` on-swing popped, `2` normal queued, `3` normal
//! popped, `4` non-GCD queued, `5` non-GCD popped — so the queue is keyed by what *kind* of cast a
//! spell is, and one slot per kind is the shape a consumer reads. The kind comes off the spell's
//! own `Spell.dbc` row, the same three tests the send path makes.

use std::time::{Duration, Instant};

use bevy::prelude::*;

/// `SPELL_QUEUE_EVENT`'s first argument. Numbers, not an enum, because they cross to Lua as
/// numbers and an addon compares them against these literals.
pub(crate) mod queue_event {
    pub(crate) const ON_SWING_QUEUED: i64 = 0;
    pub(crate) const ON_SWING_POPPED: i64 = 1;
    pub(crate) const NORMAL_QUEUED: i64 = 2;
    pub(crate) const NORMAL_POPPED: i64 = 3;
    pub(crate) const NON_GCD_QUEUED: i64 = 4;
    pub(crate) const NON_GCD_POPPED: i64 = 5;
}

/// Which slot a spell belongs in, from its own `Spell.dbc` row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// `Attributes & 0x404`: Heroic Strike, Cleave, Raptor Strike.
    OnSwing,
    /// `StartRecoveryTime == 0`: it costs no global cooldown, so it need not wait for one.
    NonGcd,
    /// Everything else.
    Normal,
}

impl Kind {
    /// The same three tests the send path makes, in the same order: the on-next-swing attribute
    /// first (it outranks everything, since such a spell never occupies the cast slot at all),
    /// then the GCD pair.
    pub(crate) fn of(spell: Option<&benilla_formats::SpellDisplay>) -> Self {
        match spell {
            Some(d) if d.on_next_swing() => Kind::OnSwing,
            Some(d) if d.start_recovery_ms == 0 => Kind::NonGcd,
            // An uncatalogued spell is Normal, which is the slot that waits for the most: a queue
            // that fires something early is worse than one that fires it late.
            _ => Kind::Normal,
        }
    }

    fn queued_code(self) -> i64 {
        match self {
            Kind::OnSwing => queue_event::ON_SWING_QUEUED,
            Kind::NonGcd => queue_event::NON_GCD_QUEUED,
            Kind::Normal => queue_event::NORMAL_QUEUED,
        }
    }

    fn popped_code(self) -> i64 {
        match self {
            Kind::OnSwing => queue_event::ON_SWING_POPPED,
            Kind::NonGcd => queue_event::NON_GCD_POPPED,
            Kind::Normal => queue_event::NORMAL_POPPED,
        }
    }
}

/// One occupied slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Slot {
    spell_id: u32,
    /// When this entry gives up. See [`SpellQueue::queue`] for where it comes from.
    expires: Instant,
}

/// One queued script, with the priority that orders it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Script {
    priority: i64,
    chunk: String,
    expires: Instant,
}

/// The queue: one slot per [`Kind`], plus the scripts.
///
/// `pub(crate)` fields are avoided on purpose — every mutation goes through [`Self::queue`] or
/// [`Self::pop`], so the `SPELL_QUEUE_EVENT` rows cannot be forgotten by a caller that writes a
/// slot directly.
#[derive(Resource, Default)]
pub(crate) struct SpellQueue {
    on_swing: Option<Slot>,
    non_gcd: Option<Slot>,
    normal: Option<Slot>,
    scripts: Vec<Script>,
    /// `(code, spellId)` rows for `SPELL_QUEUE_EVENT`, drained by the one system that holds the
    /// VM. A queue rather than a direct fire for the reason every producer here uses one: this
    /// resource is written from the send path, which holds no VM. (Naming the VM's type here —
    /// even in a comment — puts this file in `ui_script_wall.rs`'s gated family, which is the
    /// gate working as intended: this module really is gameplay state and not a feed.)
    events: Vec<(i64, u32)>,
    /// `NP_SpellQueueWindowMs`, the one window this half of the queue has a use for: how long an
    /// entry is held before it gives up. Seeded by the `CvarChanged` observer.
    window_ms: u32,
    /// `NP_QueueSpellsOnCooldown`: whether an entry may sit in the queue while the spell itself is
    /// on cooldown, or is dropped on the spot.
    allow_on_cooldown: bool,
    /// `ChannelStopCastingNextTick`: the channel is cancelled on the next frame, not this one.
    stop_channel: bool,
}

impl SpellQueue {
    /// Put `spell_id` in the slot its `kind` implies, replacing whatever was there.
    ///
    /// **Replacing, not refusing**, which is upstream's own behaviour — its log line is
    /// `Replacing queued nonGcd spell X with Y`. The replaced entry raises no popped event: it was
    /// never sent, and a consumer counting pops against queues would see one too many.
    ///
    /// The expiry is `max(now, in_flight_until) + window`: an entry queued during a three-second
    /// cast is held until that cast's own end plus the window, so a player who queues early is not
    /// punished for it, and one that nothing ever pops gives up rather than firing minutes later
    /// out of nowhere. That last part is the whole reason the window exists here.
    pub(crate) fn queue(
        &mut self,
        spell_id: u32,
        kind: Kind,
        now: Instant,
        in_flight_until: Option<Instant>,
    ) {
        let until = in_flight_until.unwrap_or(now).max(now);
        let slot = Slot {
            spell_id,
            expires: until + Duration::from_millis(u64::from(self.window_ms)),
        };
        *self.slot_mut(kind) = Some(slot);
        self.events.push((kind.queued_code(), spell_id));
    }

    /// Queue a chunk for [`Self::take_ready_scripts`].
    pub(crate) fn queue_script(&mut self, chunk: String, priority: i64, now: Instant) {
        self.scripts.push(Script {
            priority,
            chunk,
            expires: now + Duration::from_millis(u64::from(self.window_ms)),
        });
    }

    fn slot_mut(&mut self, kind: Kind) -> &mut Option<Slot> {
        match kind {
            Kind::OnSwing => &mut self.on_swing,
            Kind::NonGcd => &mut self.non_gcd,
            Kind::Normal => &mut self.normal,
        }
    }

    /// Take the spell in `kind`'s slot if it is still live, raising its popped event.
    pub(crate) fn pop(&mut self, kind: Kind) -> Option<u32> {
        let spell_id = self.slot_mut(kind).take()?.spell_id;
        self.events.push((kind.popped_code(), spell_id));
        Some(spell_id)
    }

    /// What is in `kind`'s slot, without taking it.
    pub(crate) fn peek(&self, kind: Kind) -> Option<u32> {
        match kind {
            Kind::OnSwing => self.on_swing,
            Kind::NonGcd => self.non_gcd,
            Kind::Normal => self.normal,
        }
        .map(|s| s.spell_id)
    }

    /// Drop every entry whose window has passed.
    ///
    /// **No popped event for an expiry**, and that is the point of the distinction: a consumer
    /// reads `*_POPPED` as "this spell was sent". An entry that timed out was not. Upstream has
    /// no code for it either.
    pub(crate) fn expire(&mut self, now: Instant) {
        for kind in [Kind::OnSwing, Kind::NonGcd, Kind::Normal] {
            if self.slot_mut(kind).is_some_and(|s| now >= s.expires) {
                let dropped = self.slot_mut(kind).take();
                if let Some(s) = dropped {
                    debug!(
                        "spell-queue: dropping {:?} spell {} — nothing popped it inside the window",
                        kind, s.spell_id
                    );
                }
            }
        }
        self.scripts.retain(|s| now < s.expires);
    }

    /// The queued scripts in priority order, taken.
    ///
    /// Ascending priority, which is the order `SuperCleveRoidMacros` assumes when it passes `3`
    /// for "after queued spells" (`Core.lua:312`) — a bigger number is later. Taken all at once
    /// because the caller runs them in one breath once the queue has drained.
    pub(crate) fn take_ready_scripts(&mut self) -> Vec<String> {
        let mut ready = std::mem::take(&mut self.scripts);
        // Stable, so two scripts at one priority keep the order they were queued in.
        ready.sort_by_key(|s| s.priority);
        ready.into_iter().map(|s| s.chunk).collect()
    }

    /// Whether every **spell** slot is empty — the gate the queued scripts wait behind, since
    /// their contract is "after queued spells" and not "after everything".
    pub(crate) fn no_spells_waiting(&self) -> bool {
        self.on_swing.is_none() && self.non_gcd.is_none() && self.normal.is_none()
    }

    /// Whether anything at all is waiting, spells or scripts. Tests only, for now: the drain's own
    /// gate is [`Self::no_spells_waiting`].
    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.no_spells_waiting() && self.scripts.is_empty()
    }

    /// Take the `SPELL_QUEUE_EVENT` rows.
    pub(crate) fn take_events(&mut self) -> Vec<(i64, u32)> {
        std::mem::take(&mut self.events)
    }

    /// `NP_QueueSpellsOnCooldown`'s applied value.
    pub(crate) fn allows_on_cooldown(&self) -> bool {
        self.allow_on_cooldown
    }

    /// Arm `ChannelStopCastingNextTick`.
    pub(crate) fn request_channel_stop(&mut self) {
        self.stop_channel = true;
    }

    /// Take the channel-stop request.
    pub(crate) fn take_channel_stop(&mut self) -> bool {
        std::mem::take(&mut self.stop_channel)
    }
}

/// `NP_SpellQueueWindowMs` and `NP_QueueSpellsOnCooldown`, the two rows this half of the queue
/// reads. Every other `NP_Queue*`/`NP_*BufferTimeMs` row tunes the press-interception half, which
/// is not built — `cvars.rs` says so at each.
pub(crate) const CVAR_QUEUE_WINDOW: &str = "NP_SpellQueueWindowMs";
pub(crate) const CVAR_QUEUE_ON_COOLDOWN: &str = "NP_QueueSpellsOnCooldown";

/// Apply a change of either row. The registry fires this at boot with the registered default, so
/// neither field is read before it has been seeded.
pub(crate) fn on_cvar(ev: On<crate::cvars::CvarChanged>, mut queue: ResMut<SpellQueue>) {
    if ev.is(CVAR_QUEUE_WINDOW) {
        // Clamped at 10 s: the window's whole job is to stop an entry firing out of nowhere, and
        // a player who types a huge number into the settings panel should not lose that.
        queue.window_ms = ev.num().clamp(0.0, 10_000.0) as u32;
    }
    if ev.is(CVAR_QUEUE_ON_COOLDOWN) {
        queue.allow_on_cooldown = ev.flag();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use benilla_formats::SpellDisplay;

    fn display(attributes: u32, start_recovery_ms: u32) -> SpellDisplay {
        SpellDisplay {
            attributes,
            start_recovery_ms,
            ..Default::default()
        }
    }

    /// The three kinds, off the same tests the send path makes. `0x404` is the on-next-swing pair.
    #[test]
    fn a_spells_kind_is_its_own_dbc_row() {
        assert_eq!(Kind::of(Some(&display(0x404, 0))), Kind::OnSwing);
        assert_eq!(
            Kind::of(Some(&display(0x404, 1500))),
            Kind::OnSwing,
            "the on-swing attribute outranks a GCD pair: such a spell never occupies the cast slot"
        );
        assert_eq!(Kind::of(Some(&display(0, 0))), Kind::NonGcd);
        assert_eq!(Kind::of(Some(&display(0, 1500))), Kind::Normal);
        assert_eq!(
            Kind::of(None),
            Kind::Normal,
            "an uncatalogued spell waits for the most — firing early is worse than firing late"
        );
    }

    /// Queue, replace, pop — and the events each raises.
    #[test]
    fn a_replacement_raises_no_pop_and_an_expiry_raises_nothing() {
        let t0 = Instant::now();
        let mut q = SpellQueue {
            window_ms: 500,
            ..Default::default()
        };

        q.queue(133, Kind::Normal, t0, None);
        assert_eq!(q.peek(Kind::Normal), Some(133));
        q.queue(116, Kind::Normal, t0, None);
        assert_eq!(
            q.peek(Kind::Normal),
            Some(116),
            "a second queue replaces, as upstream's own log line says"
        );
        assert_eq!(
            q.take_events(),
            vec![
                (queue_event::NORMAL_QUEUED, 133),
                (queue_event::NORMAL_QUEUED, 116),
            ],
            "two queues, and NO pop for the replaced entry — it was never sent, and a consumer \
             counting pops against queues would see one too many"
        );

        assert_eq!(q.pop(Kind::Normal), Some(116));
        assert_eq!(q.peek(Kind::Normal), None);
        assert_eq!(q.take_events(), vec![(queue_event::NORMAL_POPPED, 116)]);
        assert_eq!(q.pop(Kind::Normal), None, "an empty slot pops nothing");
        assert!(q.take_events().is_empty());

        // The three slots are independent: a normal spell does not displace a strike.
        q.queue(78, Kind::OnSwing, t0, None);
        q.queue(133, Kind::Normal, t0, None);
        q.queue(2139, Kind::NonGcd, t0, None);
        assert_eq!(
            (
                q.peek(Kind::OnSwing),
                q.peek(Kind::Normal),
                q.peek(Kind::NonGcd)
            ),
            (Some(78), Some(133), Some(2139))
        );
        let codes: Vec<i64> = q.take_events().into_iter().map(|(c, _)| c).collect();
        assert_eq!(
            codes,
            vec![
                queue_event::ON_SWING_QUEUED,
                queue_event::NORMAL_QUEUED,
                queue_event::NON_GCD_QUEUED
            ]
        );

        // An expiry raises nothing: `*_POPPED` means "this was sent", and this was not.
        q.expire(t0 + Duration::from_millis(499));
        assert_eq!(q.peek(Kind::Normal), Some(133), "inside the window");
        q.expire(t0 + Duration::from_millis(500));
        assert!(q.is_empty(), "every slot gave up at the window");
        assert!(
            q.take_events().is_empty(),
            "and an expiry is not a pop — upstream has no code for one either"
        );
    }

    /// The expiry is measured from the **end of the cast in flight**, not from the moment of
    /// queueing: a player who queues early during a long cast is not punished for it.
    #[test]
    fn an_entry_queued_during_a_cast_is_held_until_that_casts_own_end() {
        let t0 = Instant::now();
        let mut q = SpellQueue {
            window_ms: 500,
            ..Default::default()
        };
        let cast_ends = t0 + Duration::from_secs(3);
        q.queue(133, Kind::Normal, t0, Some(cast_ends));

        q.expire(t0 + Duration::from_millis(600));
        assert_eq!(
            q.peek(Kind::Normal),
            Some(133),
            "600 ms in, the cast is still running — the window has not started"
        );
        q.expire(cast_ends + Duration::from_millis(499));
        assert_eq!(q.peek(Kind::Normal), Some(133));
        q.expire(cast_ends + Duration::from_millis(500));
        assert_eq!(q.peek(Kind::Normal), None);

        // A deadline already in the past is not a shorter window than a fresh queue's: the `max`
        // is what stops a lapsed cast making the entry expire instantly.
        q.queue(133, Kind::Normal, t0, Some(t0 - Duration::from_secs(10)));
        q.expire(t0 + Duration::from_millis(499));
        assert_eq!(q.peek(Kind::Normal), Some(133));
    }

    /// Scripts come back in ascending priority, and two at one priority keep their order —
    /// `SuperCleveRoidMacros` passes `3` for "after queued spells", so a bigger number is later.
    #[test]
    fn queued_scripts_come_back_in_priority_order() {
        let t0 = Instant::now();
        let mut q = SpellQueue {
            window_ms: 500,
            ..Default::default()
        };
        q.queue_script("third".into(), 3, t0);
        q.queue_script("first".into(), 1, t0);
        q.queue_script("also-third".into(), 3, t0);
        q.queue_script("second".into(), 2, t0);
        assert_eq!(
            q.take_ready_scripts(),
            vec!["first", "second", "third", "also-third"]
        );
        assert!(q.is_empty(), "taking them empties the list");

        // And they expire on the same window as a spell does.
        q.queue_script("gone".into(), 1, t0);
        q.expire(t0 + Duration::from_millis(500));
        assert!(q.take_ready_scripts().is_empty());
    }
}

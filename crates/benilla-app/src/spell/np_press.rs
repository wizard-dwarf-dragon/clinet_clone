//! nampower's press side: the rules that sit at the top of the one cast path and decide what a
//! keypress does when the client would refuse it.
//!
//! This is the half of upstream's queue that `queue.rs` deliberately left out for a long while —
//! the half that intercepts **every ordinary press** rather than waiting for Lua to ask. The
//! slots are still `queue.rs`'s: upstream has one queue, one set of `SPELL_QUEUE_EVENT` codes and
//! one "Replacing queued nonGcd spell X with Y", and a second set of slots beside them would be a
//! different feature wearing the same name. What lives here is the *decision* — whether a press
//! is held, and for how long — because its inputs are not the queue's: a press is admitted or
//! refused by the player's own CVar set, and those rows are read nowhere else.
//!
//! Everything here is a pure function over its inputs, with the resource below as the only state,
//! so each rule can be tested without a cast path to run it through. The wiring is
//! `cast_send::send_spell_cast`, which is where the reference's own refusals live.
//!
//! ## What a window means, and how that was decided
//!
//! Upstream publishes four of them — `NP_SpellQueueWindowMs` 500, `NP_ChannelQueueWindowMs` 1500,
//! `NP_CooldownQueueWindowMs` 250, `NP_TargetingQueueWindowMs` 500 — and no sentence saying what
//! they measure. Two readings fit the names: *how long an entry survives* before it gives up, and
//! *how close to the guard's end a press must land* to be admitted at all.
//!
//! This takes the first, for three reasons. `queue.rs` already reads `NP_SpellQueueWindowMs` that
//! way for the explicit queue, and one number meaning two things in one client is a trap nobody
//! would find twice. Upstream's own `Replacing queued nonGcd spell X with Y` says a later press
//! replaces an earlier one, so holding every press costs nothing in staleness — the last one
//! wins, which is what a player pressing through a cast means. And the admission reading makes
//! the 250 ms cooldown window refuse almost every press made during a global cooldown, which is
//! the exact complaint nampower exists to answer.
//!
//! Two rows do read a window as a threshold on remaining time, and both say so themselves.
//! `NP_InterruptChannelsOutsideQueueWindow`'s *name* states one and names the channel window to
//! compare against. And `NP_CooldownQueueWindowMs` has to be one: a cast or a global cooldown ends
//! in a second or two, where a spell's own cooldown can be half an hour, and a quarter of a second
//! — which is what that row defaults to — is an allowance for pressing a touch early rather than
//! a queue. [`PressRules::admit`] says this again at the arm itself.

use std::time::{Duration, Instant};

use benilla_formats::SpellDisplay;
use bevy::prelude::*;

use crate::net::ObjectStore;

use super::queue::Kind;

/// `EffectApplyAuraName` 78, `SPELL_AURA_MOUNTED`: the aura every mount spell applies, and the
/// only thing that distinguishes one from any other summon.
///
/// Checked against this realm's own `Spell.dbc` by
/// [`tests::the_mount_aura_is_what_this_realms_mount_spells_actually_carry`] rather than taken on
/// trust from mangos' header — a wrong number here makes the refusal simply never fire, which no
/// amount of play distinguishes from the rule being off.
pub(crate) const SPELL_AURA_MOUNTED: u32 = 78;

/// nampower's press-side CVar rows, applied by [`on_cvar`].
///
/// **[`Default`] carries the value `cvars.rs` registers for every row, and it has to.** The
/// registry announces a `CvarChanged` only when a value *moves* — at boot that means the rows
/// `benilla-config/config.toml` overrides and nothing else, because the file holds only what left
/// its default. So a row the player never touched never reaches [`on_cvar`], and whatever
/// `Default` says is what the client runs with forever. A derived `Default` here read every
/// toggle as false and every window as 0, which is the whole queue switched off in play while
/// every test that built the resource by hand passed.
/// `tests::the_default_is_the_registry` welds the two.
#[derive(Resource)]
pub(crate) struct PressRules {
    /// `NP_PreventMountingWhenBuffCapped`.
    prevent_mounting_buff_capped: bool,
    /// `NP_QueueCastTimeSpells`: hold a press of a spell that has a cast bar.
    queue_cast_time: bool,
    /// `NP_QueueInstantSpells`: hold a press of an instant.
    queue_instant: bool,
    /// `NP_QueueChannelingSpells`: hold a press made while a channel runs.
    queue_channeling: bool,
    /// `NP_QueueTargetingSpells`: hold a press of a spell whose cast raises the terrain cursor.
    queue_targeting: bool,
    /// `NP_QueueOnSwingSpells`: hold a press of an on-next-swing strike. Upstream's default is 0
    /// "changed with 1.17.2 due to changes to on swing spells", so this is off unless asked for.
    queue_on_swing: bool,
    /// `NP_SpellQueueWindowMs`: how long a held press survives past the guard's end, for a cast
    /// in flight or a global cooldown.
    window_spell_ms: u32,
    /// `NP_ChannelQueueWindowMs`: the same, for a running channel — and the threshold
    /// `NP_InterruptChannelsOutsideQueueWindow` compares a channel's remaining time against
    /// ([`Self::admit`]'s channel arm).
    window_channel_ms: u32,
    /// `NP_CooldownQueueWindowMs`: the same, for a press whose own spell is still cold.
    window_cooldown_ms: u32,
    /// `NP_TargetingQueueWindowMs`: the same, for a terrain-targeting spell, whatever guards.
    window_targeting_ms: u32,
    /// `NP_MinBufferTimeMs`: the jitter margin added to a cast's own length before the guard
    /// reopens. See [`super::PendingCast::arm`] for why this is not a latency figure.
    buffer_ms: u32,
    /// `NP_NonGcdBufferTimeMs`: the same for a spell that costs no global cooldown, where the
    /// guard is the only thing between two presses and so has to be wider.
    buffer_non_gcd_ms: u32,
    /// `NP_SpamProtectionEnabled`: a repeat press of the spell already in flight is swallowed
    /// rather than held.
    spam_protection: bool,
    /// `NP_InterruptChannelsOutsideQueueWindow`: a press made while a channel has more than
    /// [`Self::window_channel_ms`] left ends the channel instead of being held.
    interrupt_channels_outside_window: bool,
    /// `NP_ReplaceMatchingNonGcdCategory`: a non-GCD press replaces a held one only when they
    /// share a `Spell.dbc` category, instead of always replacing.
    replace_matching_non_gcd_category: bool,
    /// `NP_RetryServerRejectedSpells`: a cast the server refuses for a timing reason is sent
    /// again instead of lost. The mitigation for the early guard — see [`Self::retry_reason`].
    retry_server_rejected: bool,
    /// `NP_ChannelLatencyReductionPercentage`: what fraction of the measured round trip comes off
    /// a channel's named end before the queue stops treating it as a guard.
    channel_latency_reduction_pct: u32,
}

/// `NP_PreventMountingWhenBuffCapped`.
pub(crate) const CVAR_PREVENT_MOUNTING: &str = "NP_PreventMountingWhenBuffCapped";
/// The press-queue admission toggles.
pub(crate) const CVAR_QUEUE_CAST_TIME: &str = "NP_QueueCastTimeSpells";
pub(crate) const CVAR_QUEUE_INSTANT: &str = "NP_QueueInstantSpells";
pub(crate) const CVAR_QUEUE_CHANNELING: &str = "NP_QueueChannelingSpells";
pub(crate) const CVAR_QUEUE_TARGETING: &str = "NP_QueueTargetingSpells";
pub(crate) const CVAR_QUEUE_ON_SWING: &str = "NP_QueueOnSwingSpells";
/// The four windows.
pub(crate) const CVAR_WINDOW_SPELL: &str = "NP_SpellQueueWindowMs";
pub(crate) const CVAR_WINDOW_CHANNEL: &str = "NP_ChannelQueueWindowMs";
pub(crate) const CVAR_WINDOW_COOLDOWN: &str = "NP_CooldownQueueWindowMs";
pub(crate) const CVAR_WINDOW_TARGETING: &str = "NP_TargetingQueueWindowMs";
/// The two buffers.
pub(crate) const CVAR_BUFFER: &str = "NP_MinBufferTimeMs";
pub(crate) const CVAR_BUFFER_NON_GCD: &str = "NP_NonGcdBufferTimeMs";
/// The behaviour toggles.
pub(crate) const CVAR_SPAM_PROTECTION: &str = "NP_SpamProtectionEnabled";
pub(crate) const CVAR_INTERRUPT_OUTSIDE_WINDOW: &str = "NP_InterruptChannelsOutsideQueueWindow";
pub(crate) const CVAR_REPLACE_MATCHING_NON_GCD: &str = "NP_ReplaceMatchingNonGcdCategory";
pub(crate) const CVAR_RETRY_REJECTED: &str = "NP_RetryServerRejectedSpells";
pub(crate) const CVAR_CHANNEL_LATENCY_REDUCTION: &str = "NP_ChannelLatencyReductionPercentage";

/// A window or buffer's ceiling. The windows hold a press, so a huge one would fire a cast
/// minutes after it was asked for; the buffers delay every cast, so a huge one would feel like
/// the client had stopped answering. Both are typed by a player into a settings panel.
const MS_CEILING: f32 = 10_000.0;

/// Apply a change of any press-side row.
///
/// Written as one `if` per row rather than a table of `&mut` fields, which borrowck refuses:
/// several mutable borrows of one struct cannot sit in an array together.
pub(crate) fn on_cvar(ev: On<crate::cvars::CvarChanged>, mut rules: ResMut<PressRules>) {
    if ev.is(CVAR_PREVENT_MOUNTING) {
        rules.prevent_mounting_buff_capped = ev.flag();
    }
    if ev.is(CVAR_QUEUE_CAST_TIME) {
        rules.queue_cast_time = ev.flag();
    }
    if ev.is(CVAR_QUEUE_INSTANT) {
        rules.queue_instant = ev.flag();
    }
    if ev.is(CVAR_QUEUE_CHANNELING) {
        rules.queue_channeling = ev.flag();
    }
    if ev.is(CVAR_QUEUE_TARGETING) {
        rules.queue_targeting = ev.flag();
    }
    if ev.is(CVAR_QUEUE_ON_SWING) {
        rules.queue_on_swing = ev.flag();
    }
    if ev.is(CVAR_WINDOW_SPELL) {
        rules.window_spell_ms = clamp_ms(&ev);
    }
    if ev.is(CVAR_WINDOW_CHANNEL) {
        rules.window_channel_ms = clamp_ms(&ev);
    }
    if ev.is(CVAR_WINDOW_COOLDOWN) {
        rules.window_cooldown_ms = clamp_ms(&ev);
    }
    if ev.is(CVAR_WINDOW_TARGETING) {
        rules.window_targeting_ms = clamp_ms(&ev);
    }
    if ev.is(CVAR_BUFFER) {
        rules.buffer_ms = clamp_ms(&ev);
    }
    if ev.is(CVAR_BUFFER_NON_GCD) {
        rules.buffer_non_gcd_ms = clamp_ms(&ev);
    }
    if ev.is(CVAR_SPAM_PROTECTION) {
        rules.spam_protection = ev.flag();
    }
    if ev.is(CVAR_INTERRUPT_OUTSIDE_WINDOW) {
        rules.interrupt_channels_outside_window = ev.flag();
    }
    if ev.is(CVAR_REPLACE_MATCHING_NON_GCD) {
        rules.replace_matching_non_gcd_category = ev.flag();
    }
    if ev.is(CVAR_RETRY_REJECTED) {
        rules.retry_server_rejected = ev.flag();
    }
    if ev.is(CVAR_CHANNEL_LATENCY_REDUCTION) {
        #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)] // clamped 0..=100
        {
            rules.channel_latency_reduction_pct = ev.num().clamp(0.0, 100.0) as u32;
        }
    }
}

#[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)] // clamped non-negative
fn clamp_ms(ev: &crate::cvars::CvarChanged) -> u32 {
    ev.num().clamp(0.0, MS_CEILING) as u32
}

/// What is keeping the client from sending this press right now, as the queue reads it.
///
/// Gathered by the caller because the caller already holds every one of these — the press rules
/// own no state but the player's CVar rows, which is what keeps the whole decision testable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PressGuard {
    /// The in-flight cast's guard end ([`super::PendingCast::guard_ends`]), and the spell it is
    /// for; `None` with nothing in flight.
    pub(crate) cast: Option<(u32, Instant)>,
    /// The running channel's end.
    pub(crate) channel: Option<Instant>,
    /// The global cooldown's end.
    pub(crate) gcd: Option<Instant>,
    /// When this spell's **own** cooldown — individual or shared category, not the global one —
    /// runs out.
    pub(crate) cooldown: Option<Instant>,
}

impl PressGuard {
    /// Whether anything at all is holding the press back.
    pub(crate) fn any(&self) -> bool {
        self.cast.is_some()
            || self.channel.is_some()
            || self.gcd.is_some()
            || self.cooldown.is_some()
    }
}

/// What a press should do when [`PressRules::admit`] has looked at it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Press {
    /// Hold it in this slot, giving up `window_ms` past the guard's end.
    Queue { kind: Kind, window_ms: u32 },
    /// End the running channel and let the press through: `NP_InterruptChannelsOutsideQueueWindow`
    /// with a channel that has more than its window left.
    InterruptChannel,
}

/// Every row at the value `cvars.rs` registers for it — see [`PressRules`] for why this is the
/// only place those numbers can live.
impl Default for PressRules {
    fn default() -> Self {
        Self {
            prevent_mounting_buff_capped: true,
            queue_cast_time: true,
            queue_instant: true,
            queue_channeling: true,
            queue_targeting: true,
            queue_on_swing: false,
            window_spell_ms: 500,
            window_channel_ms: 1_500,
            window_cooldown_ms: 250,
            window_targeting_ms: 500,
            buffer_ms: 55,
            buffer_non_gcd_ms: 100,
            spam_protection: true,
            interrupt_channels_outside_window: false,
            replace_matching_non_gcd_category: false,
            retry_server_rejected: true,
            channel_latency_reduction_pct: 75,
        }
    }
}

impl PressRules {
    /// The resource as the registry would have seeded it, for a test that runs the whole ladder
    /// rather than one rule. Test-only so [`on_cvar`] stays the only writer in the app.
    #[cfg(test)]
    pub(crate) fn for_tests(prevent_mounting_buff_capped: bool) -> Self {
        Self {
            prevent_mounting_buff_capped,
            ..Self::default()
        }
    }

    /// [`Default`] with the five admission toggles off: what a player who
    /// unticks nampower's queue in its settings panel runs, and the only configuration in which
    /// the reference's own timing refusals are still reachable. The buffers stay at their
    /// defaults, because those rows are not the queue and a player turning the queue off does not
    /// turn them off.
    #[cfg(test)]
    pub(crate) fn queue_off_for_tests() -> Self {
        Self {
            queue_cast_time: false,
            queue_instant: false,
            queue_channeling: false,
            queue_targeting: false,
            queue_on_swing: false,
            ..Self::default()
        }
    }

    /// The four windows and the two buffers, for the period line in `ui_spellbook.rs` — the one
    /// place the live values are printed, so a wrongly-seeded row reads as zeroes in the log
    /// instead of as a feel nobody can pin down.
    pub(crate) fn window_spell_ms(&self) -> u32 {
        self.window_spell_ms
    }

    pub(crate) fn window_channel_ms(&self) -> u32 {
        self.window_channel_ms
    }

    pub(crate) fn window_cooldown_ms(&self) -> u32 {
        self.window_cooldown_ms
    }

    pub(crate) fn window_targeting_ms(&self) -> u32 {
        self.window_targeting_ms
    }

    pub(crate) fn buffer_ms(&self) -> u32 {
        self.buffer_ms
    }

    pub(crate) fn buffer_non_gcd_ms(&self) -> u32 {
        self.buffer_non_gcd_ms
    }

    /// The guard buffer for a spell: `NP_NonGcdBufferTimeMs` when it costs no global cooldown,
    /// `NP_MinBufferTimeMs` otherwise.
    ///
    /// Why the two differ, which upstream's defaults of 100 and 55 only hint at: a spell with a
    /// global cooldown has that cooldown between two presses whatever the guard does, so its
    /// buffer need only cover packet jitter. A non-GCD spell has nothing else — the guard is the
    /// only gap — so too small a number there is a second press the server reads as a double
    /// cast.
    pub(crate) fn buffer_for(&self, spell: Option<&SpellDisplay>) -> u32 {
        if spell.is_some_and(|d| d.start_recovery_ms == 0) {
            self.buffer_non_gcd_ms
        } else {
            self.buffer_ms
        }
    }

    /// Whether the press of `spell_id` should be held, interrupted into, or left to the ladder's
    /// own refusals (`None`).
    ///
    /// The order of the tests is the order they can each disqualify a press:
    ///
    /// 1. **Nothing guards** — the common case, and the one that must cost nothing.
    /// 2. **Spam protection**: a repeat press of the cast already in flight is the reference's own
    ///    silent bail (`6e4d43`). Holding it would mean casting it twice.
    /// 3. **The class toggles**, read off the spell's own row.
    /// 4. **The channel**, which has a toggle *and* an interrupt arm of its own.
    /// 5. **The spell's own cooldown**, the one guard that is not about to end, and so the one
    ///    read as a threshold rather than a hold.
    ///
    /// `on_cooldown_allowed` is `NP_QueueSpellsOnCooldown`, passed in rather than read twice: it
    /// lives on `SpellQueue`, where the explicit queue already reads it, so "may a cold spell
    /// wait" has one answer and not two.
    pub(crate) fn admit(
        &self,
        spell_id: u32,
        spell: Option<&SpellDisplay>,
        cast_time_ms: u32,
        terrain_targeted: bool,
        guard: &PressGuard,
        on_cooldown_allowed: bool,
        now: Instant,
    ) -> Option<Press> {
        if !guard.any() {
            return None;
        }
        // The same spell, already in flight: the reference bails silently and so does this. With
        // the row off the press falls through to the class tests and may replace itself, which is
        // upstream's own behaviour for a player who turned spam protection off.
        if self.spam_protection && guard.cast.is_some_and(|(id, _)| id == spell_id) {
            return None;
        }
        let kind = Kind::of(spell);
        // The class gates, most specific first: an on-swing strike is on-swing whether or not it
        // also has a cast time, and a terrain spell is a terrain spell whatever its bar.
        let class_ok = if kind == Kind::OnSwing {
            self.queue_on_swing
        } else if terrain_targeted {
            self.queue_targeting
        } else if cast_time_ms > 0 {
            self.queue_cast_time
        } else {
            self.queue_instant
        };
        if !class_ok {
            return None;
        }
        if let Some(until) = guard.channel {
            // `NP_InterruptChannelsOutsideQueueWindow`: the one row whose name says the window is
            // a threshold on remaining time rather than a lifetime (see the module header).
            if self.interrupt_channels_outside_window
                && until.saturating_duration_since(now)
                    > Duration::from_millis(u64::from(self.window_channel_ms))
            {
                return Some(Press::InterruptChannel);
            }
            if !self.queue_channeling {
                return None;
            }
        }
        // The spell's **own** cooldown, which is the one guard that is not about to end.
        //
        // A cast, a channel and a global cooldown all finish in a second or two, so holding a
        // press through one is holding it for about as long as the player expected to wait. A
        // thirty-minute item cooldown is not like that at all: holding that press means either
        // firing it half an hour later or swallowing it with no error line, and a Hearthstone
        // pressed on cooldown has to still say "Item is not ready yet".
        //
        // So this arm is the one place a window reads as a threshold on **remaining** time, and
        // `NP_CooldownQueueWindowMs`' default of 250 ms is the evidence for it: a quarter of a
        // second is an allowance for pressing a touch early, not a queue. Inside it the press is
        // held; outside it the press goes to the ladder and the player reads the truth.
        // `NP_QueueSpellsOnCooldown` is the on/off for the whole arm — the same row that decides,
        // in `SpellQueue`, whether an already-held entry whose spell went cold is kept.
        if let Some(until) = guard.cooldown {
            let within = until.saturating_duration_since(now)
                <= Duration::from_millis(u64::from(self.window_cooldown_ms));
            if !on_cooldown_allowed || !within {
                return None;
            }
        }
        Some(Press::Queue {
            kind,
            window_ms: self.window_for(terrain_targeted, guard),
        })
    }

    /// Which of the four windows a held press gives up on.
    ///
    /// A terrain spell takes its own whatever guards it, because `NP_TargetingQueueWindowMs` has
    /// no other guard to be about. Otherwise the longest-running guard picks: the channel's, the
    /// spell's own cooldown's, or the general one, which covers both a cast in flight and a
    /// global cooldown — the two things `NP_SpellQueueWindowMs`' unqualified name can mean.
    fn window_for(&self, terrain_targeted: bool, guard: &PressGuard) -> u32 {
        if terrain_targeted {
            return self.window_targeting_ms;
        }
        let candidates = [
            (guard.channel, self.window_channel_ms),
            (guard.cooldown, self.window_cooldown_ms),
            (guard.cast.map(|(_, until)| until), self.window_spell_ms),
            (guard.gcd, self.window_spell_ms),
        ];
        candidates
            .into_iter()
            .filter_map(|(until, window)| until.map(|u| (u, window)))
            .max_by_key(|(until, _)| *until)
            .map_or(self.window_spell_ms, |(_, window)| window)
    }

    /// `NP_RetryServerRejectedSpells`: whether a server refusal with this `SpellCastResult` is one
    /// to send again.
    ///
    /// **Two codes, and deliberately only two.** `0x3c` not-ready and `0x61` another-action are
    /// what an early guard can cause: the client decided the previous cast was over a few
    /// milliseconds before the server agreed. Every other refusal — no power, out of range, no
    /// line of sight, immune — is the server telling the player something true, and re-sending it
    /// would be a packet a second that never succeeds. Upstream's own set is not published and
    /// its log line (" spell queued + ignored code ") suggests a wider one; a narrower set is the
    /// safe direction to be wrong in, and it is written down here rather than discovered later.
    pub(crate) fn retry_reason(&self, reason: u8) -> bool {
        self.retry_server_rejected && matches!(reason, 0x3c | 0x61)
    }

    /// When the queue stops treating a running channel as a guard:
    /// `NP_ChannelLatencyReductionPercentage` of the measured round trip, off the end the server
    /// named. `None` with no channel running, or when the trimmed end has already passed.
    ///
    /// **The arithmetic works out the same way the cast buffer's does, and it is worth writing
    /// down because "send early" sounds reckless.** The server starts the channel at `T` and ends
    /// it at `T + duration`; we learn of it half a trip later, so our own `ends_at` is
    /// `T + L/2 + duration` — half a trip *after* the server is already free. Trimming 75 % of `L`
    /// puts our end at `T + duration - L/4`, and a packet sent then reaches the server at
    /// `T + duration + L/4`: still after its own end, by a quarter of a trip. So the default is
    /// conservative rather than optimistic, and the round trip it removes was never real work.
    ///
    /// The named end and not the slack-inflated one ([`super::ActiveChannel::ends_at`]): two
    /// seconds of belt-and-braces for a lost `MSG_CHANNEL_UPDATE(0)` would make every channel look
    /// longer than it is, and a press held through one would fire a round trip late — the exact
    /// cost this row exists to remove.
    pub(crate) fn channel_guard_until(
        &self,
        channel: &super::ActiveChannel,
        latency_ms: Option<u32>,
        now: Instant,
    ) -> Option<Instant> {
        let ends_at = channel.ends_at(now)?;
        let trim = u64::from(latency_ms.unwrap_or(0))
            * u64::from(self.channel_latency_reduction_pct)
            / 100;
        let until = ends_at.checked_sub(Duration::from_millis(trim))?;
        (now < until).then_some(until)
    }

    /// How long a retried cast is held before it gives up: `NP_SpellQueueWindowMs`, the general
    /// window.
    ///
    /// Not one of the four by guard kind, because a retry has no guard — the cast it answers is
    /// already over, refused. The general window is the one whose name is unqualified, and it is
    /// the right size for the question "how late may this still fire".
    pub(crate) fn retry_window_ms(&self) -> u32 {
        self.window_spell_ms
    }

    /// `NP_ReplaceMatchingNonGcdCategory`: whether a non-GCD press may take the slot a held one
    /// occupies.
    ///
    /// Off (upstream's default) every press replaces, which is the plain "Replacing queued nonGcd
    /// spell X with Y". On, only a press sharing the held spell's `Spell.dbc` category does, so
    /// two unrelated off-cooldown abilities pressed together do not cancel each other.
    pub(crate) fn non_gcd_may_replace(
        &self,
        pressed: Option<&SpellDisplay>,
        held: Option<&SpellDisplay>,
    ) -> bool {
        if !self.replace_matching_non_gcd_category {
            return true;
        }
        match (pressed.map(|d| d.category), held.map(|d| d.category)) {
            // A category of 0 is "no shared cooldown", which matches nothing, not everything.
            (Some(a), Some(b)) => a != 0 && a == b,
            _ => false,
        }
    }

    /// `NP_PreventMountingWhenBuffCapped`: whether a mount press at the buff cap is refused.
    pub(crate) fn mount_refusal(
        &self,
        spell: Option<&SpellDisplay>,
        self_store: Option<&ObjectStore>,
    ) -> bool {
        self.prevent_mounting_buff_capped && mount_would_be_eaten(spell, self_store)
    }
}

/// Whether this press is a mount cast the server would accept and then drop on the floor.
///
/// **Why the client has to be the one to notice.** A mount spell's whole effect is its
/// `SPELL_AURA_MOUNTED` aura, and an aura needs a free slot in the positive half of
/// `UNIT_FIELD_AURA` — of which there are exactly
/// [`UNIT_AURA_POSITIVE_SLOTS`](benilla_protocol::messages::UNIT_AURA_POSITIVE_SLOTS). With all 32
/// taken, vmangos accepts the cast, runs the cooldown and the global cooldown, and applies
/// nothing: the player stands still having spent a press and a GCD, with no error line to read,
/// because from the server's point of view nothing failed.
///
/// So this refuses before the commit, which is the only place the GCD and the packet can still be
/// saved.
///
/// **The one deviation, and upstream names the bug itself.** nampower's own settings panel labels
/// this row "Preventing mounting due to buff cap (breaks dismount)" — in 1.12 you dismount by
/// casting the mount spell again, so a blanket block strands a buff-capped player on their mount.
/// The exemption below is that parenthetical: a press while
/// `UNIT_FIELD_MOUNTDISPLAYID` is live is a dismount and always allowed. It costs one descriptor
/// read and removes the only way this rule can make things worse.
fn mount_would_be_eaten(spell: Option<&SpellDisplay>, self_store: Option<&ObjectStore>) -> bool {
    let Some((d, store)) = spell.zip(self_store) else {
        // An uncatalogued spell, or no descriptor yet: nothing to be sure about, so nothing is
        // refused. Every rule in this module fails open.
        return false;
    };
    if !d.effect_apply_aura.contains(&SPELL_AURA_MOUNTED) {
        return false;
    }
    // The dismount exemption.
    if store.0.unit_mount_display_id() != 0 {
        return false;
    }
    free_buff_slots(store) == 0
}

/// How many of the player's 32 positive aura slots are empty.
fn free_buff_slots(store: &ObjectStore) -> usize {
    let occupied = store.0.unit_auras().filter(|a| a.is_helpful()).count();
    usize::from(benilla_protocol::messages::UNIT_AURA_POSITIVE_SLOTS).saturating_sub(occupied)
}

#[cfg(test)]
mod tests {
    use super::*;

    use benilla_protocol::messages::{UNIT_AURA_POSITIVE_SLOTS, UNIT_AURA_SLOTS};
    use benilla_protocol::ObjectFields;

    /// A mount spell: aura 78 on the effect nampower reads.
    fn mount() -> SpellDisplay {
        SpellDisplay {
            effect_apply_aura: [SPELL_AURA_MOUNTED, 0, 0],
            ..Default::default()
        }
    }

    /// A self store with `slots` occupied aura slots and `mount_display` as the mount.
    ///
    /// Packed as the wire does it: the spell id a dword per slot at `UNIT_FIELD_AURA` 47, and the
    /// `UNIT_FIELD_AURAFLAGS` effect-index nibble eight to a dword from 95 — without that nibble
    /// `unit_aura` reads the slot as empty whatever the id says, so an id-only fixture would
    /// count nothing and the cap test would pass vacuously.
    fn store_with(slots: impl Iterator<Item = u8>, mount_display: u32) -> ObjectStore {
        const F_AURA: u16 = 47;
        const F_AURAFLAGS: u16 = 95;
        let mut pairs = vec![(133u16, mount_display)];
        let mut flags = std::collections::BTreeMap::<u16, u32>::new();
        for slot in slots {
            pairs.push((F_AURA + u16::from(slot), 5916 + u32::from(slot)));
            // `0xb`: the three effect-index bits' low one plus cancelable, as every other aura
            // fixture in this crate writes it.
            *flags.entry(F_AURAFLAGS + u16::from(slot / 8)).or_default() |= 0xb << ((slot % 8) * 4);
        }
        pairs.extend(flags);
        ObjectStore(ObjectFields::from_pairs(&pairs))
    }

    /// The common case: `buffs` occupied slots from the bottom of the positive half.
    fn store(buffs: u8, mount_display: u32) -> ObjectStore {
        store_with(0..buffs, mount_display)
    }

    /// The rule's four inputs, each on its own.
    #[test]
    fn a_mount_press_is_refused_only_at_the_cap_and_only_on_the_ground() {
        let on = PressRules::default();
        // Explicitly, not `Default`: this row ships **on**, so "off" is a player's own
        // `/console NP_PreventMountingWhenBuffCapped 0` and has to be written down as one. Reading
        // it off `Default` is how this test used to pass while the registered value said otherwise.
        let off = PressRules::for_tests(false);

        let capped = store(UNIT_AURA_POSITIVE_SLOTS, 0);
        assert!(
            on.mount_refusal(Some(&mount()), Some(&capped)),
            "32 buffs, on the ground, the row on: the cast would be eaten"
        );
        assert!(
            !off.mount_refusal(Some(&mount()), Some(&capped)),
            "the row off refuses nothing, whatever the state"
        );

        // One free slot is enough for the aura to land.
        let room = store(UNIT_AURA_POSITIVE_SLOTS - 1, 0);
        assert!(!on.mount_refusal(Some(&mount()), Some(&room)));

        // The dismount exemption: upstream's own label calls a blanket block "(breaks dismount)".
        let capped_and_mounted = store(UNIT_AURA_POSITIVE_SLOTS, 4321);
        assert!(
            !on.mount_refusal(Some(&mount()), Some(&capped_and_mounted)),
            "a press while mounted is a dismount and is never refused"
        );

        // Anything that is not a mount spell is none of this rule's business.
        let frostbolt = SpellDisplay::default();
        assert!(!on.mount_refusal(Some(&frostbolt), Some(&capped)));

        // Fail open on either missing input.
        assert!(!on.mount_refusal(None, Some(&capped)));
        assert!(!on.mount_refusal(Some(&mount()), None));
    }

    /// Only the **positive** half counts: 32 debuffs do not fill the buff half, and the harmful
    /// slots a mount aura can never use must not be mistaken for a full one.
    #[test]
    fn the_cap_counts_the_positive_half_alone() {
        let on = PressRules::default();
        let s = store_with(UNIT_AURA_POSITIVE_SLOTS..UNIT_AURA_SLOTS, 0);
        assert_eq!(free_buff_slots(&s), usize::from(UNIT_AURA_POSITIVE_SLOTS));
        assert!(
            !on.mount_refusal(Some(&mount()), Some(&s)),
            "a full debuff half leaves every buff slot free"
        );
    }

    const FROSTBOLT: u32 = 116;
    const PYROBLAST: u32 = 11366;

    /// A guard with a cast of `spell_id` running until `ms` from `t0`.
    fn casting(t0: Instant, spell_id: u32, ms: u64) -> PressGuard {
        PressGuard {
            cast: Some((spell_id, t0 + Duration::from_millis(ms))),
            ..Default::default()
        }
    }

    /// An instant with a global cooldown: the ordinary rotation spell.
    fn instant() -> SpellDisplay {
        SpellDisplay {
            start_recovery_ms: 1_500,
            start_recovery_category: 133,
            ..Default::default()
        }
    }

    /// With nothing in the way the rules must answer "nothing" — the common case on every press
    /// of every key, and the one that has to cost nothing and change nothing.
    #[test]
    fn a_press_with_nothing_guarding_it_is_never_held() {
        let r = PressRules::default();
        assert_eq!(
            r.admit(
                FROSTBOLT,
                Some(&instant()),
                0,
                false,
                &PressGuard::default(),
                true,
                Instant::now()
            ),
            None
        );
    }

    /// The five class toggles, each refusing only its own class.
    #[test]
    fn each_class_toggle_governs_only_its_own_kind_of_press() {
        let t0 = Instant::now();
        let guard = casting(t0, PYROBLAST, 3_000);
        let held = |r: &PressRules, cast_time: u32, terrain: bool, spell: &SpellDisplay| {
            r.admit(FROSTBOLT, Some(spell), cast_time, terrain, &guard, true, t0)
                .is_some()
        };
        let all_on = PressRules::default();

        // The defaults hold a cast-time press, an instant and a terrain spell, and not a strike.
        assert!(held(&all_on, 1_500, false, &instant()), "a cast-time press");
        assert!(held(&all_on, 0, false, &instant()), "an instant");
        assert!(held(&all_on, 0, true, &instant()), "a terrain spell");
        let strike = SpellDisplay {
            attributes: 0x404,
            ..Default::default()
        };
        assert!(
            !held(&all_on, 0, false, &strike),
            "upstream's own default for on-swing is 0, so a strike is not held"
        );

        // And each row, alone, takes its own class out.
        let without = |f: fn(&mut PressRules)| {
            let mut r = PressRules::default();
            f(&mut r);
            r
        };
        assert!(!held(
            &without(|r| r.queue_cast_time = false),
            1_500,
            false,
            &instant()
        ));
        assert!(
            held(
                &without(|r| r.queue_cast_time = false),
                0,
                false,
                &instant()
            ),
            "turning the cast-time row off leaves instants alone"
        );
        assert!(!held(
            &without(|r| r.queue_instant = false),
            0,
            false,
            &instant()
        ));
        assert!(!held(
            &without(|r| r.queue_targeting = false),
            0,
            true,
            &instant()
        ));
        assert!(
            held(&without(|r| r.queue_on_swing = true), 0, false, &strike),
            "and switching the on-swing row on holds a strike"
        );
        assert!(
            held(
                &without(|r| r.queue_cast_time = false),
                1_500,
                true,
                &instant()
            ),
            "a terrain spell with a cast bar is governed by the terrain row, not the cast-time \
             one — the class tests are most-specific-first"
        );
    }

    /// `NP_SpamProtectionEnabled`: a repeat press of the cast already in flight is swallowed, not
    /// held. Holding it would mean casting the same spell twice off one extra keypress.
    #[test]
    fn spam_protection_swallows_a_repeat_of_the_cast_in_flight() {
        let t0 = Instant::now();
        let guard = casting(t0, FROSTBOLT, 1_500);
        let r = PressRules::default();
        assert_eq!(
            r.admit(FROSTBOLT, Some(&instant()), 1_500, false, &guard, true, t0),
            None,
            "the same spell again: the reference's own silent bail, and no slot"
        );
        assert!(
            r.admit(PYROBLAST, Some(&instant()), 1_500, false, &guard, true, t0)
                .is_some(),
            "a different spell is the press the queue exists for"
        );
        let off = PressRules {
            spam_protection: false,
            ..Default::default()
        };
        assert!(
            off.admit(FROSTBOLT, Some(&instant()), 1_500, false, &guard, true, t0)
                .is_some(),
            "off, the repeat falls through to the class tests, as upstream's own row says"
        );
    }

    /// Which of the four windows a held press gives up on: the longest-running guard picks,
    /// except a terrain spell, which takes its own whatever guards it.
    #[test]
    fn the_window_is_the_longest_guards_own() {
        let t0 = Instant::now();
        let r = PressRules::default();
        let at = |ms: u64| Some(t0 + Duration::from_millis(ms));

        assert_eq!(
            r.window_for(false, &casting(t0, PYROBLAST, 3_000)),
            500,
            "a cast in flight takes the general window"
        );
        assert_eq!(
            r.window_for(
                false,
                &PressGuard {
                    gcd: at(1_500),
                    ..Default::default()
                }
            ),
            500,
            "so does a global cooldown — `NP_SpellQueueWindowMs`' name is the unqualified one"
        );
        assert_eq!(
            r.window_for(
                false,
                &PressGuard {
                    channel: at(4_000),
                    gcd: at(1_500),
                    ..Default::default()
                }
            ),
            1_500,
            "the channel outlasts the global cooldown, so the channel's window applies"
        );
        assert_eq!(
            r.window_for(
                false,
                &PressGuard {
                    cooldown: at(2_000),
                    channel: at(1_000),
                    ..Default::default()
                }
            ),
            250,
            "the spell's own cooldown outlasts the channel, so its window applies"
        );
        assert_eq!(
            r.window_for(
                true,
                &PressGuard {
                    cooldown: at(200),
                    ..Default::default()
                }
            ),
            500,
            "a terrain spell takes `NP_TargetingQueueWindowMs` whatever guards it"
        );
        assert_eq!(
            r.window_for(false, &PressGuard::default()),
            500,
            "and with no guard at all the general window is the answer — `admit` never asks, but \
             a window of 0 would be a silent zero-length hold if it ever did"
        );
    }

    /// The channel's two rows. `NP_QueueChannelingSpells` decides whether a press is held;
    /// `NP_InterruptChannelsOutsideQueueWindow` reads the window as a threshold on **remaining**
    /// time, which is the one place that reading is right (see the module header).
    #[test]
    fn a_channel_is_held_or_broken_by_its_own_two_rows() {
        let t0 = Instant::now();
        let long = PressGuard {
            channel: Some(t0 + Duration::from_secs(4)),
            ..Default::default()
        };
        let nearly_done = PressGuard {
            channel: Some(t0 + Duration::from_millis(900)),
            ..Default::default()
        };
        let press = |r: &PressRules, g: &PressGuard| {
            r.admit(FROSTBOLT, Some(&instant()), 0, false, g, true, t0)
        };

        let r = PressRules::default();
        assert!(
            matches!(press(&r, &long), Some(Press::Queue { .. })),
            "the defaults hold the press and leave the channel running"
        );

        let interrupt = PressRules {
            interrupt_channels_outside_window: true,
            ..Default::default()
        };
        assert_eq!(
            press(&interrupt, &long),
            Some(Press::InterruptChannel),
            "4 s left is more than the 1.5 s channel window: outside it, so the channel breaks"
        );
        assert!(
            matches!(press(&interrupt, &nearly_done), Some(Press::Queue { .. })),
            "900 ms left is inside the window — nearly finished channels are worth finishing"
        );

        let no_channel_queue = PressRules {
            queue_channeling: false,
            ..Default::default()
        };
        assert_eq!(
            press(&no_channel_queue, &long),
            None,
            "the row off, a press mid-channel is left to the ladder"
        );
    }

    /// `NP_QueueSpellsOnCooldown`, which lives on `SpellQueue` so both halves of the queue read
    /// one answer: off, a press of a cold spell is left to the ladder's own "not ready" rather
    /// than held until the cooldown ends.
    /// The cooldown arm: a press just before the cooldown ends is held, one made while half an
    /// hour is left is not — it goes to the ladder so the player reads "not ready" instead of
    /// losing the press into a queue with no answer.
    #[test]
    fn a_press_of_a_cold_spell_is_held_only_inside_the_cooldown_window() {
        let t0 = Instant::now();
        let cold_for = |ms: u64| PressGuard {
            cooldown: Some(t0 + Duration::from_millis(ms)),
            ..Default::default()
        };
        let r = PressRules::default();
        let held = |g: &PressGuard, allowed: bool| {
            r.admit(FROSTBOLT, Some(&instant()), 0, false, g, allowed, t0)
                .is_some()
        };

        assert!(
            held(&cold_for(200), true),
            "200 ms left is inside the 250 ms window: pressed a touch early, so held"
        );
        assert!(
            !held(&cold_for(1_800_000), true),
            "a thirty-minute item cooldown is not a queue — the press goes to the ladder, which \
             tells the player it is not ready"
        );
        assert!(
            !held(&cold_for(200), false),
            "`NP_QueueSpellsOnCooldown` off switches the whole arm off"
        );
    }

    /// `NP_ChannelLatencyReductionPercentage`: the trim comes off the channel's **named** end,
    /// and a channel whose trimmed end has passed stops guarding at all.
    #[test]
    fn the_channel_guard_is_its_named_end_less_a_share_of_the_round_trip() {
        let t0 = Instant::now();
        let r = PressRules::default();
        let mut channel = super::super::ActiveChannel::default();
        channel.start(FROSTBOLT, 2_000, t0);

        assert_eq!(
            r.channel_guard_until(&channel, Some(100), t0),
            Some(t0 + Duration::from_millis(1_925)),
            "75 % of a 100 ms round trip is 75 ms off a 2 s channel"
        );
        assert_eq!(
            r.channel_guard_until(&channel, None, t0),
            Some(t0 + Duration::from_secs(2)),
            "no measurement yet: nothing is trimmed, which is the safe direction"
        );
        assert_eq!(
            r.channel_guard_until(&channel, Some(100), t0 + Duration::from_millis(1_950)),
            None,
            "past the trimmed end the channel no longer guards, so a held press pops"
        );
        assert_eq!(
            r.channel_guard_until(&super::super::ActiveChannel::default(), Some(100), t0),
            None,
            "and with no channel there is nothing to trim"
        );

        let off = PressRules {
            channel_latency_reduction_pct: 0,
            ..Default::default()
        };
        assert_eq!(
            off.channel_guard_until(&channel, Some(100), t0),
            Some(t0 + Duration::from_secs(2)),
            "0 % is the channel's own end, untouched"
        );
    }

    /// The retry set: two timing codes and nothing else, whatever the row says.
    #[test]
    fn the_retry_set_is_the_two_codes_an_early_guard_can_cause() {
        let r = PressRules::default();
        assert!(r.retry_reason(0x3c), "not ready");
        assert!(r.retry_reason(0x61), "another action is in progress");
        for refusal in [0x4d, 0x0a, 0x13, 0x2e, 0x39, 0x78, 0x17, 0x00] {
            assert!(
                !r.retry_reason(refusal),
                "{refusal:#x} is the server telling the player something true — re-sending it \
                 is a packet a second that never succeeds"
            );
        }
        let off = PressRules {
            retry_server_rejected: false,
            ..Default::default()
        };
        assert!(!off.retry_reason(0x3c));
    }

    /// `NP_ReplaceMatchingNonGcdCategory`: off, every press replaces; on, only a shared
    /// `Spell.dbc` category does — and a category of 0 matches nothing, not everything.
    #[test]
    fn a_non_gcd_press_replaces_by_category_only_when_asked() {
        let cat = |category: u32| SpellDisplay {
            category,
            ..Default::default()
        };
        let off = PressRules::default();
        assert!(off.non_gcd_may_replace(Some(&cat(1)), Some(&cat(2))));
        assert!(off.non_gcd_may_replace(None, None));

        let on = PressRules {
            replace_matching_non_gcd_category: true,
            ..Default::default()
        };
        assert!(on.non_gcd_may_replace(Some(&cat(7)), Some(&cat(7))));
        assert!(!on.non_gcd_may_replace(Some(&cat(7)), Some(&cat(8))));
        assert!(
            !on.non_gcd_may_replace(Some(&cat(0)), Some(&cat(0))),
            "category 0 is \"no shared cooldown\" — two of those are not a match"
        );
        assert!(
            !on.non_gcd_may_replace(None, Some(&cat(7))),
            "an uncatalogued press cannot be shown to match, so it does not displace"
        );
    }

    /// The buffer forks on the global cooldown, because a non-GCD spell has nothing else between
    /// two presses.
    #[test]
    fn the_buffer_forks_on_whether_the_spell_costs_a_global_cooldown() {
        let r = PressRules::default();
        assert_eq!(r.buffer_for(Some(&instant())), 55);
        assert_eq!(
            r.buffer_for(Some(&SpellDisplay::default())),
            100,
            "`start_recovery_ms == 0`: `NP_NonGcdBufferTimeMs`"
        );
        assert_eq!(
            r.buffer_for(None),
            55,
            "an uncatalogued spell takes the general buffer, not the wider one"
        );
    }

    /// A window or buffer a player typed into the settings panel cannot hold a press for an hour
    /// or stall every cast.
    #[test]
    fn a_window_typed_by_hand_is_clamped() {
        let mut app = App::new();
        app.init_resource::<PressRules>().add_observer(on_cvar);
        let set = |app: &mut App, name: &'static str, value: &'static str| {
            app.world_mut().trigger(crate::cvars::CvarChanged {
                name: name.to_string(),
                old: String::new(),
                new: value.to_string(),
            });
            app.world_mut().flush();
        };
        set(&mut app, CVAR_WINDOW_SPELL, "999999");
        set(&mut app, CVAR_BUFFER, "-40");
        let r = app.world().resource::<PressRules>();
        assert_eq!(r.window_spell_ms, MS_CEILING as u32);
        assert_eq!(
            r.buffer_ms, 0,
            "a negative buffer is no buffer, not a panic"
        );
    }

    /// Every field of [`PressRules::default`] is the value `cvars.rs` registers for its row.
    ///
    /// This is the gate on the defect that made the whole press queue inert in play: the registry
    /// announces a `CvarChanged` only when a value **moves**, and at boot only the rows
    /// `config.toml` overrides move — the file holds nothing else, by design ("CVar values that
    /// moved off their defaults"). So an untouched row never reaches [`on_cvar`] and `Default` is
    /// the live configuration. A `#[derive(Default)]` therefore shipped every toggle false and
    /// every window 0, and no test saw it, because each test world built the resource by hand.
    #[test]
    fn the_default_is_the_registry() {
        let d = PressRules::default();
        let registered = |name: &str| -> &'static str {
            crate::cvars::REGISTERED
                .iter()
                .find(|r| r.name.eq_ignore_ascii_case(name))
                .unwrap_or_else(|| panic!("{name} is not a registered CVar"))
                .default
        };
        let flag = |name: &str| registered(name) != "0";
        let num = |name: &str| {
            registered(name)
                .parse::<u32>()
                .unwrap_or_else(|e| panic!("{name}'s default is not a number: {e}"))
        };
        assert_eq!(d.prevent_mounting_buff_capped, flag(CVAR_PREVENT_MOUNTING));
        assert_eq!(d.queue_cast_time, flag(CVAR_QUEUE_CAST_TIME));
        assert_eq!(d.queue_instant, flag(CVAR_QUEUE_INSTANT));
        assert_eq!(d.queue_channeling, flag(CVAR_QUEUE_CHANNELING));
        assert_eq!(d.queue_targeting, flag(CVAR_QUEUE_TARGETING));
        assert_eq!(d.queue_on_swing, flag(CVAR_QUEUE_ON_SWING));
        assert_eq!(d.window_spell_ms, num(CVAR_WINDOW_SPELL));
        assert_eq!(d.window_channel_ms, num(CVAR_WINDOW_CHANNEL));
        assert_eq!(d.window_cooldown_ms, num(CVAR_WINDOW_COOLDOWN));
        assert_eq!(d.window_targeting_ms, num(CVAR_WINDOW_TARGETING));
        assert_eq!(d.buffer_ms, num(CVAR_BUFFER));
        assert_eq!(d.buffer_non_gcd_ms, num(CVAR_BUFFER_NON_GCD));
        assert_eq!(d.spam_protection, flag(CVAR_SPAM_PROTECTION));
        assert_eq!(
            d.interrupt_channels_outside_window,
            flag(CVAR_INTERRUPT_OUTSIDE_WINDOW)
        );
        assert_eq!(
            d.replace_matching_non_gcd_category,
            flag(CVAR_REPLACE_MATCHING_NON_GCD)
        );
        assert_eq!(d.retry_server_rejected, flag(CVAR_RETRY_REJECTED));
        assert_eq!(
            d.channel_latency_reduction_pct,
            num(CVAR_CHANNEL_LATENCY_REDUCTION)
        );
        // And the half a per-field list cannot state: the queue is **on** out of the box, which is
        // what upstream ships and what makes the rows above worth having.
        assert!(
            d.queue_instant && d.queue_cast_time && d.buffer_ms > 0 && d.window_spell_ms > 0,
            "a player who touched no CVar must get nampower's own queue, not an inert one"
        );
    }

    /// Against the real `Spell.dbc`: [`SPELL_AURA_MOUNTED`] is the number this realm's own mount
    /// spells carry, not one taken on trust. Skips without client data.
    ///
    /// A wrong constant here is invisible in play — the refusal would simply never fire — which is
    /// exactly the class of mistake a data-gated assertion is for.
    #[test]
    fn the_mount_aura_is_what_this_realms_mount_spells_actually_carry() {
        let data = benilla_formats::wow_data_or_skip!();
        let mut chain = benilla_formats::open_chain(&data).expect("open chain");
        let catalog = benilla_formats::load_spell_catalog(&mut chain).expect("Spell.dbc");

        // Three mounts from three sources: a vendor horse (Brown Horse 458), a paladin's summon
        // (Summon Warhorse 13819) and a warlock's (Summon Felsteed 5784). Any one of them alone
        // could be an oddity; all three agreeing is the aura id.
        for (spell_id, name) in [
            (458u32, "Brown Horse"),
            (13819, "Summon Warhorse"),
            (5784, "Summon Felsteed"),
        ] {
            let Some(d) = catalog.get(spell_id) else {
                panic!("{name} ({spell_id}) is missing from this realm's Spell.dbc");
            };
            assert!(
                d.effect_apply_aura.contains(&SPELL_AURA_MOUNTED),
                "{name} ({spell_id}) carries auras {:?}, not {SPELL_AURA_MOUNTED} — \
                 SPELL_AURA_MOUNTED is wrong and the mount refusal would never fire",
                d.effect_apply_aura
            );
        }

        // And the converse, so the constant is not merely *a* number these rows share: an
        // ordinary spell must not match. Frostbolt 116 applies a slow (aura 33), not a mount.
        if let Some(d) = catalog.get(116) {
            assert!(!d.effect_apply_aura.contains(&SPELL_AURA_MOUNTED));
        }
    }
}

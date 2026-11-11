//! The cast edges' own Lua events (`docs/ADDON_COMPAT.md`) — SuperWoW's `UNIT_CASTEVENT` and
//! ClassicAPI's `UNIT_SPELLCAST_*` family — fed from the engine sites that already produce the
//! underlying state and fired into FrameXML by one VM-holding system. Not 1.12 events: the
//! reference fires none of these (it has the bare `SPELLCAST_*`, which are the local player's and
//! carry no unit at all), and an addon that wants them feature-detects the mod that provides them
//! rather than registering blind.
//!
//! **Why the `ui_` name**: `tests/ui_script_wall.rs` gates how many *gameplay* files may name
//! `UiScript`, and classifies anything under `ui_*` as feed code instead — the one family
//! legitimately allowed to hold the VM. This file is nothing but a feed (a queue in, an event
//! out), so the wall's own prescribed remedy applies: it belongs under `ui_*`. It was briefly
//! `superwow_events.rs`, which put it in the gated family and overshot the ceiling by naming the
//! VM from what then looked like gameplay code.
//!
//! The pattern is `ui_mirror.rs`'s: a queue resource the producer pushes into, drained by a system
//! that holds `UiScript`. The producers (`spell::net`, `chat_bubble`) deliberately hold no VM —
//! `game_plugins.rs`'s `every_vm_holder_in_update_declares_its_side_of_the_tick` gates that — so a
//! queue is the only way across, not a convenience.
//!
//! Built here: [`UNIT_CASTEVENT`](CastEventFeed), the per-unit cast windows behind ClassicAPI's
//! [`C_Spell.UnitCastingInfo`/`UnitChannelInfo`](CastWindows), and ClassicAPI's
//! [`UNIT_SPELLCAST_*`](CastEdge::token_events) token events. All three come off **one** queue of
//! wire edges on purpose: an addon that hears an event and then asks `UnitCastingInfo` what the
//! cast is (pfUI's nameplate module does exactly that, `modules/nameplates.lua:83`, and its cast
//! bar does it on every edge, `modules/castbar.lua:148`) must not be able to get an answer that
//! contradicts the event it was woken by, and the only way to guarantee that is for all of them to
//! be folded from the same row by the same system in the same tick.
//! `CREATE_CHATBUBBLE` and the combat-log pair are tracked in `docs/ADDON_COMPAT.md`.

use bevy::prelude::*;

use benilla_ui::script::{ScriptValue, UiScript, UnitCastState};

use crate::ui_unit::UnitFeed;

/// One edge of a cast, off the wire. [`Self::Start`], [`Self::Cast`], [`Self::Fail`] and
/// [`Self::Channel`] are SuperWoW's `UNIT_CASTEVENT` `arg3` words — the wiki documents six, and
/// `MAINHAND`/`OFFHAND` are the melee-swing pair benilla does not produce here (the swing path
/// raises no cast edge). The other four have **no word at all** ([`Self::word`] answers `None`):
/// they are packets that move or end a live cast's window without being a `UNIT_CASTEVENT` edge.
/// They still raise `UNIT_SPELLCAST_*` where they have one ([`Self::token_events`]) — the two
/// families are independent hooks with independent vocabularies, and this is where the two
/// diverge.
///
/// All of it rides one queue rather than three because the alternative is three readers of the
/// same packets that can disagree — see this module's header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CastEdge {
    /// `SMSG_SPELL_START` with a real cast time.
    ///
    /// `window` is [`crate::spell::net::opens_cast_bar`]'s verdict — the *stock* cast bar's own
    /// gate, so pfUI's replacement bar and `CastingBarFrame` agree about which spells have a bar.
    /// A `UNIT_CASTEVENT` START fires either way, carrying the wire's own cast time as `arg5`,
    /// because that is the documented contract of the event and not a question about bars.
    Start { window: bool },
    /// `SMSG_SPELL_GO`: the cast completed (an instant's only edge).
    Cast,
    /// `SMSG_SPELL_FAILED_OTHER`: a cast was interrupted. The stock bar's own reading of this
    /// packet is `SPELLCAST_INTERRUPTED` (`spell::net`'s `spell_failed_other`), and the token event
    /// is the same word.
    Fail,
    /// A failing `SMSG_CAST_RESULT`, our own cast's reply. The stock bar's reading is
    /// `SPELLCAST_FAILED` (`spell::net`'s `cast_result`), so the token event is
    /// `UNIT_SPELLCAST_FAILED` — a *different* word from [`Self::Fail`], which is why this is a
    /// variant of its own and not a reuse.
    ///
    /// Raises no `UNIT_CASTEVENT`: the wiki documents FAIL and this file has always sourced it
    /// from `SMSG_SPELL_FAILED_OTHER` alone (`docs/ADDON_COMPAT.md`'s `UNIT_CASTEVENT` row). The
    /// two packets both reach us for one interrupted cast of our own, so sourcing FAIL from this
    /// one as well would double an event an addon counts, to answer a question — "does the real
    /// SuperWoW hook the reply too?" — that nothing in this tree settles. The *window* must close
    /// here regardless: without it a cast killed by the server's reply (a deselect mid-cast,
    /// vmangos `HandleSetSelectionOpcode` → `Spell::cancel` → `SendCastResult`) left a window open
    /// to its original end, which is a bar that starts and never ends.
    ResultFail,
    /// `MSG_CHANNEL_START`.
    Channel,
    /// `SMSG_SPELL_DELAYED`: pushback, `duration_ms` the delay. No word — the wiki's six do not
    /// include one, so this fires nothing; it slides the cast's end out and leaves its start put,
    /// which is what pfUI reads the real ClassicAPI as doing (`modules/castbar.lua:395-402`).
    Delay,
    /// `MSG_CHANNEL_UPDATE`: `duration_ms` is the time left, 0 ending the channel. No word, for
    /// the same reason. Without it an interrupted channel would keep reporting its original end —
    /// a bar counting down to a moment that has already passed.
    ChannelUpdate,
    /// The client's own cancel on a move, jump or Esc (`inflight.rs`'s `local_self_cancel`,
    /// `AbortCast 0x6e4940`). No word: the server answers the cancel with
    /// `SMSG_SPELL_FAILED_OTHER` about a round trip later, and that is what raises the FAIL edge;
    /// firing one here as well would double it. The *window* has to close now, though, because the
    /// stock bar's does (`CastBarEdge::Stop`/`Interrupted` are pushed in the same breath) and the
    /// two must not disagree about whether the player is still casting.
    Abort,
}

impl CastEdge {
    /// [`Self::word`] for a test in another module: `spell::inflight`'s local-cancel tests assert
    /// that the abort they queue raises no event, which is the half of that edge's contract its
    /// own call site is responsible for.
    #[cfg(test)]
    pub(crate) fn word_for_tests(self) -> Option<&'static str> {
        self.word()
    }

    /// The wiki's own spelling, which is the contract an addon's `if arg3 == "CAST"` tests, or
    /// `None` for a state-only edge that is not a `UNIT_CASTEVENT` at all.
    fn word(self) -> Option<&'static str> {
        Some(match self {
            Self::Start { .. } => "START",
            Self::Cast => "CAST",
            Self::Fail => "FAIL",
            Self::Channel => "CHANNEL",
            Self::Delay | Self::ChannelUpdate | Self::Abort | Self::ResultFail => return None,
        })
    }

    /// The ClassicAPI `UNIT_SPELLCAST_*` events this edge raises, in fire order, given whether the
    /// window fold actually changed anything ([`CastWindows::fold`]'s own return).
    ///
    /// **`folded` is the gate, for every edge.** The events and the windows are then one state
    /// machine rather than two: a `START` fires exactly when a window opened, a terminal fires
    /// exactly when one closed, `DELAYED` exactly when one moved. Three consequences fall out for
    /// free, each of which would otherwise need its own special case:
    ///
    /// - **No duplicated terminals.** A local Esc abort closes the window now, and the server's
    ///   `SMSG_SPELL_FAILED_OTHER` answer arrives a round trip later ([`Self::Abort`]'s note) —
    ///   the second one folds nothing and fires nothing. Same for the `SMSG_CAST_RESULT` /
    ///   `SMSG_SPELL_FAILED_OTHER` pair on one interrupted cast of our own.
    /// - **No bar for a spell the stock bar suppresses.** `Start { window: false }` folds nothing,
    ///   so it fires no `UNIT_SPELLCAST_START`. `window` is [`crate::spell::net::opens_cast_bar`]'s
    ///   verdict, the *same* body `spell_start` uses for `SPELLCAST_START`, so pfUI's replacement
    ///   bar and `CastingBarFrame` open and close on the same edges — the whole reason that
    ///   function was pulled out of `spell_start`.
    /// - **No terminal for a cast that never had a bar.** A pre-start rejection for some other
    ///   spell (out of range, no mana) names a spell with no window, folds nothing, and so cannot
    ///   reach in and clear the bar of the cast actually running — pfUI's `ClearBar` would have
    ///   wiped it, since the handler has no way to tell which spell the event is about.
    ///
    /// **The terminal order is `FAILED`/`INTERRUPTED` first, then `STOP`, and that order is read
    /// off the consumer.** Both have to fire: pfUI's cast bar wants the failing word (it flashes
    /// the bar red — the cancelled-cast indicator, `modules/castbar.lua:33-38`) while its
    /// *nameplate* module registers `UNIT_SPELLCAST_STOP` and nothing else (`:506-507`), and
    /// clears `castState[guid]` there, so without a `STOP` an interrupted mob keeps its plate's
    /// bar running to the cast's original end. Taking them in the other order loses the flash:
    /// `ClearBar(cb, failed)` reads `wasActive = cb.endTime ~= nil` (`:25`), and a plain `STOP`
    /// has already nil'd `endTime`, so the failing call then finds `wasActive` false and skips the
    /// red fill. Failing word first, `STOP` behind it, and `ClearBar`'s second pass leaves the red
    /// bar it just set fading out, which is exactly the intended picture.
    ///
    /// `SUCCEEDED` rides on every `SMSG_SPELL_GO`, instants included and window or not, because
    /// that is what the event means — "the spell went off" — and an instant's GO is its only edge.
    /// It is the one event here whose single consumer is inert in this client: pfUI counts
    /// tradeskill crafts with it (`:370-381`), and that arm is reached only through `isTradeskill`,
    /// which 1.12 has no column for and `C_Spell.UnitCastingInfo` answers nil for by design.
    /// Fired for the contract, not for an effect that can be shown here.
    fn token_events(self, folded: bool, duration_ms: u32) -> &'static [&'static str] {
        match self {
            Self::Start { .. } if folded => &["UNIT_SPELLCAST_START"],
            Self::Channel if folded => &["UNIT_SPELLCAST_CHANNEL_START"],
            // The GO: `SUCCEEDED` always, `STOP` only if it ended a bar.
            Self::Cast if folded => &["UNIT_SPELLCAST_SUCCEEDED", "UNIT_SPELLCAST_STOP"],
            Self::Cast => &["UNIT_SPELLCAST_SUCCEEDED"],
            // The stock bar's own words for these two packets, one for one.
            Self::Fail | Self::Abort if folded => {
                &["UNIT_SPELLCAST_INTERRUPTED", "UNIT_SPELLCAST_STOP"]
            }
            Self::ResultFail if folded => &["UNIT_SPELLCAST_FAILED", "UNIT_SPELLCAST_STOP"],
            Self::Delay if folded => &["UNIT_SPELLCAST_DELAYED"],
            // A channel's remaining time, re-quoted; 0 is its stop, natural or interrupted, and
            // vmangos ends every channel that way with nothing to tell the two apart. So the stop
            // is reported plainly rather than as an interrupt — pfUI's `CHANNEL_STOP` arm clears
            // the bar without the red flash (`modules/castbar.lua:382-386`), which is the honest
            // picture for an edge that does not say which it was.
            Self::ChannelUpdate if folded && duration_ms == 0 => &["UNIT_SPELLCAST_CHANNEL_STOP"],
            Self::ChannelUpdate if folded => &["UNIT_SPELLCAST_CHANNEL_UPDATE"],
            _ => &[],
        }
    }
}

/// nampower's own cast columns: the packet fields its `SPELL_START_*`/`SPELL_GO_*`/
/// `SPELL_FAILED_SELF` family reports and `UNIT_CASTEVENT` has no place for.
///
/// **On the same row, not a second queue.** This file's header gives the rule: an addon that hears
/// an event and then asks a getter must not be able to get an answer that contradicts it, and the
/// only guarantee of that is one row per packet, folded once. A parallel queue for nampower's
/// family would be a second reader of the same packets that can drift — the exact failure the one
/// queue exists to prevent. `Default` is "nothing extra", which is what the edges with no nampower
/// event of their own carry.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct NpCastColumns {
    /// `arg1` of `SPELL_START_*` and `SPELL_GO_*`: the entry of the item whose use cast this, 0
    /// for a spell. Read nowhere in grom's corpus — pfUI's libdebuff names it `itemId` and passes
    /// it straight to its hooks, none of which touch it (`libdebuff.lua:931,941`) — but it is
    /// `arg1`, so every later column's position depends on it being present.
    pub(crate) item_id: u32,
    /// `arg5`, the wire's own `castFlags`: always `0x2` on START and `0x100` on GO, plus
    /// `CAST_FLAG_AMMO` `0x20` for a ranged spell (vmangos `Spell.h:53`).
    pub(crate) cast_flags: u16,
    /// `arg8` of `SPELL_START_*`: `0` normal, `1` channel, `2` autorepeat — the spell's own kind,
    /// off `Spell.dbc`, since the wire says nothing about it.
    pub(crate) spell_type: u8,
    /// `arg7` of `SPELL_START_*`: a channel's length in ms, 0 otherwise.
    ///
    /// Not on the wire — `SMSG_SPELL_START` for a channeled spell carries `cast_time_ms` 0 and
    /// the duration arrives a round trip later in `MSG_CHANNEL_START`. The consumer knows: pfUI
    /// reads `arg6` first and falls back to this "only for true channels like Blizzard where
    /// arg6 is 0/nil" (`libdebuff.lua:913-916`), so this is the `SpellDuration.dbc` length, under
    /// exactly the conditions [`aura_duration_ms`] will answer one at all.
    pub(crate) channel_ms: u32,
    /// `arg6`/`arg7` of `SPELL_GO_*`: how many targets the launch hit and missed, off the
    /// packet's own two lists. pfUI gates its whole debuff bookkeeping on these
    /// (`if numMissed > 0 or numHit == 0 then return end`, `libdebuff.lua:947`), which is the one
    /// place in this family where a wrong number changes what a player sees.
    pub(crate) num_hit: u8,
    pub(crate) num_missed: u8,
    /// `arg2` of `SPELL_FAILED_SELF`: the `SpellCastResult` byte the server replied with.
    pub(crate) spell_result: u8,
}

/// One queued cast edge, in `UNIT_CASTEVENT`'s argument order where it has one.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CastEventRow {
    /// `arg1`, the caster's GUID; 0 is never queued.
    pub(crate) caster: u64,
    /// `arg2`, the target's GUID, 0 where the wire named none (the wiki sends it regardless).
    pub(crate) target: u64,
    pub(crate) edge: CastEdge,
    /// `arg4`. The window fold keys its removals on this ([`CastWindows::fold`]), so
    /// [`CastEdge::Abort`] carries the cancelled spell; [`CastEdge::Delay`] and
    /// [`CastEdge::ChannelUpdate`] name the caster's one live window instead and ride as 0.
    pub(crate) spell_id: u32,
    /// `arg5`, ms: the cast or channel length, 0 for an edge that has none. On [`CastEdge::Delay`]
    /// the pushback, on [`CastEdge::ChannelUpdate`] the time left.
    pub(crate) duration_ms: u32,
    /// What nampower's own family reports beyond this.
    pub(crate) np: NpCastColumns,
}

/// The producers' queue, drained once per tick by [`drain_cast_edges`].
#[derive(Resource, Default)]
pub(crate) struct CastEventFeed(pub(crate) Vec<CastEventRow>);

impl CastEventFeed {
    /// The windows this tick's queue already holds a resolution for, as
    /// `(caster, Some(spell) | None)` — `None` naming the caster's channel, since
    /// `MSG_CHANNEL_UPDATE` carries no spell id. [`CastWindows::prune`] spares these from the
    /// expiry sweep so their own row can close them and announce it.
    fn reprieve(&self) -> Vec<(u64, Option<u32>)> {
        self.0
            .iter()
            .filter_map(|r| match r.edge {
                CastEdge::Cast | CastEdge::Fail | CastEdge::ResultFail | CastEdge::Abort => {
                    Some((r.caster, Some(r.spell_id)))
                }
                CastEdge::ChannelUpdate if r.duration_ms == 0 => Some((r.caster, None)),
                _ => None,
            })
            .collect()
    }

    /// Queue an edge, skipping an unidentified caster: `arg1` is the one argument every consumer
    /// keys on, a 0 GUID names nothing it could match, and a window keyed on 0 could be read by
    /// any token whose snapshot has not resolved a GUID yet.
    pub(crate) fn push(
        &mut self,
        caster: u64,
        target: Option<u64>,
        edge: CastEdge,
        spell_id: u32,
        duration_ms: u32,
    ) {
        self.push_detailed(
            caster,
            target,
            edge,
            spell_id,
            duration_ms,
            NpCastColumns::default(),
        );
    }

    /// [`Self::push`] for the three edges that carry nampower's extra columns — `SMSG_SPELL_START`,
    /// `SMSG_SPELL_GO` and the failing `SMSG_CAST_RESULT`. Same queue, same row, same caster gate:
    /// the two entry points differ only in whether the caller has anything to put in
    /// [`NpCastColumns`].
    pub(crate) fn push_detailed(
        &mut self,
        caster: u64,
        target: Option<u64>,
        edge: CastEdge,
        spell_id: u32,
        duration_ms: u32,
        np: NpCastColumns,
    ) {
        if caster == 0 {
            return;
        }
        self.0.push(CastEventRow {
            caster,
            target: target.unwrap_or(0),
            edge,
            spell_id,
            duration_ms,
            np,
        });
    }
}

// ─── nampower v2's AURA_CAST_ON_SELF / AURA_CAST_ON_OTHER ────────────────────────────────────

/// The switch the event class rides behind, nampower's own spelling, documented `default 0`
/// (upstream `EVENTS.md`); registered in `cvars.rs`. pfUI's `libs/libdebuff.lua:56-88` sets it at
/// `PLAYER_LOGIN`, which is what turns this on in a real session.
pub(crate) const CVAR_AURA_CAST_EVENTS: &str = "NP_EnableAuraCastEvents";

/// One queued `AURA_CAST_ON_*`, in the event's own argument order (upstream `EVENTS.md`:
/// `int spellId, string casterGuid, string targetGuid, int effect, int effectAuraName,
/// int effectAmplitude, int effectMiscValue, int durationMs, int auraCapStatus` — nine, which is
/// also the `%d%s%s%d%d%d%d%d%d` signal format `strings nampower.dll` carries).
///
/// Fully resolved at push time, inside the net handler, so the drain needs no `Spell.dbc` access
/// of its own: one reader of the catalogue, and the row that reaches Lua is the row the packet
/// produced rather than a re-derivation a frame later.
#[derive(Debug, Clone, Copy)]
struct AuraCastRow {
    /// Which of the pair. **The split is by *target*, not caster**, read off the consumers:
    /// upstream says "'Self' covers casts that land on the active player", and
    /// `pfUI/modules/innervatecall.lua:44-47` says the same in its own words ("fires when a buff
    /// lands ON the player … on someone else") while still checking `casterGuid` itself, which
    /// only makes sense if the event name does not already encode the caster.
    on_self: bool,
    spell_id: u32,
    caster: u64,
    target: u64,
    /// `arg4`, `Effect[i]` — the id of the effect that applies the aura (6 `APPLY_AURA`, 27
    /// `PERSISTENT_AREA_AURA`, …), not the index.
    effect: u32,
    /// `arg5`, `EffectApplyAuraName[i]`: nonzero is what makes an effect qualify at all.
    aura_name: u32,
    /// `arg6`, `EffectAmplitude[i]`: a periodic effect's tick in ms, 0 for not periodic.
    amplitude: u32,
    /// `arg7`, `EffectMiscValue[i]`, signed.
    misc_value: i32,
    /// `arg8`, the aura's own length in ms; 0 where this client cannot say (see
    /// [`aura_duration_ms`]), which is the consumer's own documented fallback path.
    duration_ms: u32,
    /// `arg9`, nampower's bitfield: 1 the target's buff half is full, 2 its debuff half is, 3
    /// both.
    aura_cap: i64,
}

/// nampower's `durationMs` (`arg8`) off `SpellDuration.dbc`, or 0 for "this client cannot say".
///
/// Upstream describes it as "spell duration in milliseconds (includes client modifiers if you are
/// the caster)", i.e. the client-side computed length. Three cases answer 0 deliberately, because
/// the consumer treats 0 as *absent* and falls back (`libdebuff.lua:1152`), while a number it
/// trusts and draws as a timer — and a debuff bar counting down to the wrong moment is worse than
/// one that does not count down:
///
/// - **No `SpellDuration.dbc` row** (`DurationIndex` 0 or out of range): the aura has no length.
/// - **The permanent sentinel** (`Duration[0] == -1`, [`SpellDuration::is_permanent`]): there is
///   no moment to count to.
/// - **A row that scales** (`Duration[1] != 0`): the scaling *input* is not settled here. These
///   are the combo-point finishers and the level-scaled rows, where `Duration[0]` is only the
///   floor — reporting it would quote 8 s for an 18 s five-point Rupture. `docs/ADDON_COMPAT.md`
///   carries the `todo` row.
///
/// Talent duration modifiers (`SPELLMOD_DURATION`) are not folded in either: `spell/mods.rs`
/// stores the server's modifier cells but has no duration reader, so this is the unmodified DBC
/// length. Named here rather than silently, because upstream's parenthetical promises otherwise.
pub(crate) fn aura_duration_ms(row: Option<&benilla_formats::SpellDuration>) -> u32 {
    match row {
        Some(r) if !r.is_permanent() && r.per_level_ms == 0 && r.base_ms > 0 => {
            u32::try_from(r.base_ms).unwrap_or(0)
        }
        _ => 0,
    }
}

/// nampower's `auraCapStatus` (`arg9`) for one target: bit 0 its buff half is full, bit 1 its
/// debuff half is. Read off `UNIT_FIELD_AURA`'s own two halves (`UNIT_AURA_POSITIVE_SLOTS` of 48,
/// vmangos `SpellAuraDefines.h:25-26`), as the descriptor stands at the GO — which is *before*
/// this cast's own aura lands, the same moment the real mod answers from.
pub(crate) fn aura_cap_status(
    occupied: impl Iterator<Item = benilla_protocol::messages::UnitAuraSlot>,
) -> i64 {
    use benilla_protocol::messages::{UNIT_AURA_POSITIVE_SLOTS, UNIT_AURA_SLOTS};
    let (mut helpful, mut harmful) = (0u8, 0u8);
    for a in occupied {
        if a.slot < UNIT_AURA_POSITIVE_SLOTS {
            helpful += 1;
        } else {
            harmful += 1;
        }
    }
    i64::from(helpful >= UNIT_AURA_POSITIVE_SLOTS)
        | (i64::from(harmful >= UNIT_AURA_SLOTS - UNIT_AURA_POSITIVE_SLOTS) << 1)
}

/// The `AURA_CAST_ON_*` queue: nampower v2's aura-application event class, folded out of
/// `SMSG_SPELL_GO` plus the spell's own `Spell.dbc` aura effects, and drained by
/// [`drain_cast_edges`] beside the cast edges.
///
/// A second queue rather than a row on [`CastEventFeed`]: a GO names a whole *hit list* and every
/// hit raises its own event per aura effect, where a `CastEventRow` is `Copy` and carries one
/// target. It is drained by the same system for the same reason the three families above share
/// one — an addon woken by one of these and then asking the VM about the unit must not be able to
/// get an answer from a different tick.
#[derive(Resource, Default)]
pub(crate) struct AuraCastFeed {
    /// [`CVAR_AURA_CAST_EVENTS`]'s applied value, seeded by the boot-time `CvarChanged` observer
    /// as `vplates.rs`'s `VPlateMode` is. Off, [`Self::push_spell_go`] queues nothing at all, so
    /// the switch costs the packet path a bool test and not a catalogue walk. `pub(crate)` for
    /// `cvars.rs`'s end-to-end test, which drives the real registry rather than this field.
    pub(crate) enabled: bool,
    rows: Vec<AuraCastRow>,
}

/// Apply a change of the event switch. The registry fires this at boot with the registered
/// default, so `enabled` is never read before it has been seeded.
pub(crate) fn on_cvar(
    ev: On<crate::cvars::CvarChanged>,
    mut feed: ResMut<AuraCastFeed>,
    mut gates: ResMut<NpCastGates>,
) {
    if ev.is(CVAR_AURA_CAST_EVENTS) {
        feed.enabled = ev.flag();
    }
    if ev.is(CVAR_SPELL_START_EVENTS) {
        gates.start = ev.flag();
    }
    if ev.is(CVAR_SPELL_GO_EVENTS) {
        gates.go = ev.flag();
    }
}

impl AuraCastFeed {
    /// Queue one `SMSG_SPELL_GO`'s aura events: **one per hit target per aura-applying effect**,
    /// which is upstream's own rule ("Each event fires once per qualifying spell effect per
    /// target"). pfUI's libdebuff knows it and dedupes inside 100 ms
    /// (`libdebuff.lua:1123-1133`, naming Faerie Fire's three effects), so the fan-out is the
    /// contract and not noise.
    ///
    /// **Only the wire's hit list is a target.** A ground-targeted AoE's GO carries *no* hits
    /// (Blizzard, Flamestrike), and upstream's parenthetical about "the active player is the
    /// caster with no explicit target" cannot be told apart from that case off the wire — so
    /// inventing the caster as the target there would report Blizzard's persistent area aura as
    /// landing on the player. A unit-targeted self-buff is unaffected: vmangos writes the caster
    /// into the hit list for it (`Spell::WriteSpellGoTargets`), so it arrives as an ordinary hit.
    ///
    /// No catalogue, no events: without `Spell.dbc` there is no way to say *which* effects apply
    /// an aura, and firing with zeroed effect columns would claim one for a pure-damage spell.
    pub(crate) fn push_spell_go(
        &mut self,
        caster: u64,
        hits: &[u64],
        spell_id: u32,
        self_guid: Option<u64>,
        spells: Option<&crate::ui_action::Spells>,
        cap_status: impl Fn(u64) -> i64,
    ) {
        if !self.enabled || caster == 0 || hits.is_empty() {
            return;
        }
        let Some(spells) = spells else { return };
        let Some(display) = spells.catalog.get(spell_id) else {
            return;
        };
        // Which of the three effects apply an aura: `EffectApplyAuraName != 0` is the whole test,
        // and `Effect[i]` is then what `arg4` reports. A fixed array, not a `Vec`: there are three
        // effect slots and this runs on every `SMSG_SPELL_GO` the switch is on for.
        let mut qualifying = [0usize; 3];
        let mut n = 0;
        for i in 0..3 {
            if display.effect_apply_aura[i] != 0 {
                qualifying[n] = i;
                n += 1;
            }
        }
        if n == 0 {
            return; // a pure-damage or utility spell raises nothing here
        }
        let qualifying = &qualifying[..n];
        let duration_ms = aura_duration_ms(spells.durations.get(display.duration_index));
        for &target in hits {
            if target == 0 {
                continue; // `arg3` is what every consumer keys on; 0 names nothing
            }
            let aura_cap = cap_status(target);
            for &i in qualifying {
                self.rows.push(AuraCastRow {
                    on_self: Some(target) == self_guid,
                    spell_id,
                    caster,
                    target,
                    effect: display.effects[i],
                    aura_name: display.effect_apply_aura[i],
                    amplitude: display.effect_amplitude[i],
                    misc_value: display.effect_misc_value[i],
                    duration_ms,
                    aura_cap,
                });
            }
        }
    }
}

/// Every unit's live cast or channel window: the state behind ClassicAPI's
/// `C_Spell.UnitCastingInfo`, `UnitChannelInfo`, `CastingInfo` and `ChannelInfo`
/// (`benilla-ui`'s `compat/classic_api/spell.rs`, `docs/ADDON_COMPAT.md`).
///
/// Keyed by **caster GUID**, which is the whole reason this resource exists rather than a field on
/// the per-token `UnitState` the unit feed pushes: see [`UnitCastState`]'s own note. One window per
/// caster — a unit casts one thing at a time, and a new start replaces whatever it was doing.
///
/// Held app-side rather than only in the VM, and so it outlives a `/reload` or a relog — which is
/// right: rebuilding the UI does not stop the casts in the world. A run with no VM at all (a
/// capture, a headless test) clears it instead, since `GetTime()` is the VM's own clock and there
/// would be nothing to quote a window on.
#[derive(Resource, Default)]
pub(crate) struct CastWindows(Vec<UnitCastState>);

impl CastWindows {
    /// Fold one edge at `now` (`GetTime()` seconds, the clock every window is quoted on), and say
    /// whether the window set actually changed — the drain pushes only when it did.
    ///
    /// Removals are **keyed on the spell id**, exactly as [`crate::spell::PendingCast::clear_if`]
    /// is and for the same reason: a proc's own `SMSG_SPELL_GO` arriving mid-cast must not take
    /// down the bar of the cast it fired under.
    fn fold(&mut self, row: &CastEventRow, now: f64) -> bool {
        let CastEventRow {
            caster,
            edge,
            spell_id,
            duration_ms,
            ..
        } = *row;
        match edge {
            // A start replaces whatever this caster had, cast or channel: one unit, one cast.
            // An instant (`duration_ms == 0`) and a spell the stock bar suppresses open no window
            // and clear nothing — a hunter's Auto Shot START must not reap the Aimed Shot bar it
            // is firing under.
            CastEdge::Start { window } => {
                if window && duration_ms > 0 {
                    self.replace(caster, spell_id, now, duration_ms, false);
                    return true;
                }
            }
            CastEdge::Channel => {
                if duration_ms > 0 {
                    self.replace(caster, spell_id, now, duration_ms, true);
                    return true;
                }
            }
            CastEdge::Cast | CastEdge::Fail | CastEdge::ResultFail | CastEdge::Abort => {
                let before = self.0.len();
                self.0
                    .retain(|w| !(w.guid == caster && w.spell_id == spell_id && !w.channel));
                return self.0.len() != before;
            }
            // Pushback: the end slides out, the start stays, and the total is carried so
            // `UnitCastingInfo`'s 11th return can report it (pfUI's `+0.5` indicator).
            CastEdge::Delay => {
                if let Some(w) = self.0.iter_mut().find(|w| w.guid == caster && !w.channel) {
                    w.end += f64::from(duration_ms) / 1000.0;
                    w.delay_ms = w.delay_ms.saturating_add(duration_ms);
                    return true;
                }
            }
            // A channel's remaining time is re-quoted from now; 0 is its stop edge, natural or
            // interrupted (vmangos ends every channel that way).
            CastEdge::ChannelUpdate => {
                if duration_ms == 0 {
                    let before = self.0.len();
                    self.0.retain(|w| !(w.guid == caster && w.channel));
                    return self.0.len() != before;
                } else if let Some(w) = self.0.iter_mut().find(|w| w.guid == caster && w.channel) {
                    w.end = now + f64::from(duration_ms) / 1000.0;
                    return true;
                }
            }
        }
        false
    }

    fn replace(&mut self, caster: u64, spell_id: u32, now: f64, duration_ms: u32, channel: bool) {
        self.0.retain(|w| w.guid != caster);
        self.0.push(UnitCastState {
            guid: caster,
            spell_id,
            start: now,
            end: now + f64::from(duration_ms) / 1000.0,
            channel,
            delay_ms: 0,
        });
    }

    /// Drop every window whose end has passed **and whose resolution is not already in this
    /// tick's queue** ([`Self::reprieve`] builds that list).
    ///
    /// The resolution packet (`SMSG_SPELL_GO`, `SMSG_SPELL_FAILED_OTHER`) is what normally ends a
    /// window, and it arrives at the end; this is the floor under a resolution that never comes —
    /// the caster despawned, the packet was for a unit that left our streaming range. Without it a
    /// bar would hang full forever on a mob that walked away mid-cast. No grace period: past its
    /// end a window describes nothing, and a cast bar that keeps a stale window alive "just in
    /// case" is the wrong-timer failure, not a conservative one.
    ///
    /// **The reprieve is load-bearing, not a nicety.** A normally completed cast's `SMSG_SPELL_GO`
    /// arrives within a frame of its window's own end, either side of it: the end is stamped at
    /// the START's drain (`our START receipt + cast time`) and the GO is sent at the server's cast
    /// end (`server START + cast time`), so the two differ only by latency jitter and frame
    /// quantisation. Prune first and unconditionally, and the GO finds nothing to close about half
    /// the time — so `UNIT_SPELLCAST_STOP` would fire on a coin flip, which is worse than either
    /// always or never. Leaving an ended window to the row that is about to close it keeps the
    /// expiry sweep meaning exactly what it says: a resolution that never came.
    fn prune(&mut self, now: f64, reprieved: &[(u64, Option<u32>)]) {
        self.0.retain(|w| {
            w.end > now
                || reprieved.iter().any(|(guid, spell)| {
                    *guid == w.guid
                        && match spell {
                            // Keyed on the spell id like every removal here, so a proc's GO
                            // arriving mid-cast cannot reprieve (or reap) the cast it fired under.
                            Some(id) => !w.channel && *id == w.spell_id,
                            None => w.channel,
                        }
                })
        });
    }

    /// The push payload. Cloned, not moved: this resource stays the owner (see the type's note).
    fn snapshot(&self) -> Vec<UnitCastState> {
        self.0.clone()
    }

    /// The spell a caster's one live window is for, for the two edges whose packet names no spell
    /// at all ([`CastEdge::Delay`], [`CastEdge::ChannelUpdate`] — both carry a duration and
    /// nothing else). Unambiguous because a caster has at most one window: [`Self::replace`]
    /// drops whatever it had.
    fn spell_of(&self, caster: u64) -> Option<u32> {
        self.0.iter().find(|w| w.guid == caster).map(|w| w.spell_id)
    }
}

// ─── nampower's own cast-edge family ──────────────────────────────────────────────────────────

/// The two switches nampower's START and GO classes ride behind, its own spellings, both
/// documented `default 0` (upstream `EVENTS.md`) and registered in `cvars.rs`.
///
/// Both are written to `"1"` at login by the addons that want them — `NampowerAPI.lua:2894-2902`
/// and pfUI's `libs/libdebuff.lua:56-88` — so in a real session they are on, and the default
/// matters only for a client with neither addon.
pub(crate) const CVAR_SPELL_START_EVENTS: &str = "NP_EnableSpellStartEvents";
pub(crate) const CVAR_SPELL_GO_EVENTS: &str = "NP_EnableSpellGoEvents";

/// The applied values of the two switches above.
///
/// A resource of its own, not a field on [`CastEventFeed`]: the gate here can only sit at the
/// *fire*, because the START and GO rows are queued regardless — `UNIT_CASTEVENT` reads them and
/// the cast windows are folded from them. That is the difference from [`AuraCastFeed::enabled`],
/// which gates the *push* and so saves a whole catalogue walk when it is off.
///
/// The other five events in this family — `SPELL_FAILED_SELF`/`_OTHER`, `SPELL_DELAYED_SELF` and
/// the channel pair — have no switch at all in the DLL's own CVar table, so they fire
/// unconditionally, as they do upstream.
#[derive(Resource, Default)]
pub(crate) struct NpCastGates {
    /// `pub(crate)` for `cvars.rs`'s end-to-end test, which drives the real registry.
    pub(crate) start: bool,
    pub(crate) go: bool,
}

/// nampower's cast-edge events for one row, in upstream's own argument order (`EVENTS.md`, and
/// corroborated column by column from the consumer side by pfUI's `libs/libdebuff.lua:909-945`,
/// which destructures `arg2` as the spell id, `arg3` as the caster, `arg4` as the target, `arg6`
/// as the cast time and `arg7` as the channel duration).
///
/// **The `_SELF`/`_OTHER` split is by caster**, which is where this family differs from the aura
/// one next door — that one splits by *target* (see [`AuraCastRow::on_self`]) — and the two are
/// not a guess either way: upstream's own wording for the aura events is "casts that land on the
/// active player", while here pfUI handles `SPELL_START_SELF` and `SPELL_START_OTHER` in one arm
/// and then reads `arg3` to learn the caster, which only makes sense if the name already settled
/// it.
///
/// Four edges raise nothing here:
/// - [`CastEdge::Abort`], the client's own cancel: the server answers it with
///   `SMSG_SPELL_FAILED_OTHER` a round trip later, and that is what raises the FAIL — firing one
///   now would double an event an addon counts. Same reasoning as its `UNIT_CASTEVENT` row.
/// - An instant's START, which is never queued at all (`spell::net` skips `cast_time_ms == 0`).
/// - `SPELL_DELAYED_OTHER`, which upstream states never fires either, because the server sends
///   `SMSG_SPELL_DELAYED` only to the affected player.
/// - A client-side cast failure as `SPELL_FAILED_SELF` with `failedByServer == 0`. This client's
///   local refusals funnel through `CastErrors` (`ui_action/errors.rs`), which carries a spell id
///   and a reason byte and reaches no cast edge at all — the same absent half `SelfCastSend`
///   writes down for `SPELL_CAST_EVENT`'s `success == 0`, and for the same reason.
///
/// `corpseOwnerGuid`, the last argument of both START and GO, is never sent: a trailing nil in
/// Lua is indistinguishable from an absent return, and upstream sends nil for every cast without
/// a corpse target, which is all but a handful (resurrections and corpse-targeted hunter pets).
/// For those, the gap is real and bounded — `read_spell_cast_targets` reads the corpse guid and
/// drops it, and the *owner* is a further hop through that corpse object's own
/// `CORPSE_FIELD_OWNER`. Nothing in grom's corpus reads the column.
fn fire_np_cast(
    script: &mut UiScript,
    row: &CastEventRow,
    named: u32,
    me: u64,
    gates: &NpCastGates,
) {
    let caster = || ScriptValue::Str(benilla_ui::script::guid_token(row.caster));
    let target = || ScriptValue::Str(benilla_ui::script::guid_token(row.target));
    let int = |n: u32| ScriptValue::Int(i64::from(n));
    let is_self = row.caster != 0 && row.caster == me;
    match row.edge {
        CastEdge::Start { .. } if gates.start => {
            let args = vec![
                int(row.np.item_id),
                int(row.spell_id),
                caster(),
                target(),
                int(u32::from(row.np.cast_flags)),
                int(row.duration_ms),
                int(row.np.channel_ms),
                int(u32::from(row.np.spell_type)),
            ];
            // The names are LITERALS at each call so `reference_ui.rs`'s beyond-1.12 event gate
            // can see them: its walker reads the string argument here and cannot follow a name
            // through a variable. `ui_aura.rs`'s own fire sites carry the same note, which is the
            // house rule this file had previously broken for the aura pair below.
            if is_self {
                script.fire_event("SPELL_START_SELF", args);
            } else {
                script.fire_event("SPELL_START_OTHER", args);
            }
        }
        CastEdge::Cast if gates.go => {
            let args = vec![
                int(row.np.item_id),
                int(row.spell_id),
                caster(),
                target(),
                int(u32::from(row.np.cast_flags)),
                int(u32::from(row.np.num_hit)),
                int(u32::from(row.np.num_missed)),
            ];
            if is_self {
                script.fire_event("SPELL_GO_SELF", args);
            } else {
                script.fire_event("SPELL_GO_OTHER", args);
            }
        }
        // `SMSG_SPELL_FAILED_OTHER` is the "other" packet whatever it names, and it names us too
        // when the server kills our own cast — upstream hooks that one packet and this is the
        // event it raises, so the caster rides as `arg1` rather than the name deciding it.
        CastEdge::Fail => {
            script.fire_event("SPELL_FAILED_OTHER", vec![caster(), int(row.spell_id)]);
        }
        // A failing `SMSG_CAST_RESULT`, which is only ever our own cast's reply: `failedByServer`
        // is 1 because that is where this row comes from.
        CastEdge::ResultFail => {
            script.fire_event(
                "SPELL_FAILED_SELF",
                vec![
                    int(row.spell_id),
                    int(u32::from(row.np.spell_result)),
                    ScriptValue::Int(1),
                ],
            );
        }
        CastEdge::Delay => {
            script.fire_event("SPELL_DELAYED_SELF", vec![caster(), int(row.duration_ms)]);
        }
        // The channel pair is self-only on the wire (`MSG_CHANNEL_*` is sent to the caster alone),
        // which is why upstream marks both "self only" and neither has an `_OTHER` sibling.
        // `named` rather than `row.spell_id`: `MSG_CHANNEL_UPDATE` carries no spell id, so the
        // live window names it — the same substitution the token events make.
        CastEdge::Channel => {
            script.fire_event(
                "SPELL_CHANNEL_START",
                vec![int(named), target(), int(row.duration_ms)],
            );
        }
        CastEdge::ChannelUpdate => {
            script.fire_event(
                "SPELL_CHANNEL_UPDATE",
                vec![int(named), target(), int(row.duration_ms)],
            );
        }
        CastEdge::Start { .. } | CastEdge::Cast | CastEdge::Abort => {}
    }
}

/// Fold every queued edge into the cast windows and fire its events — SuperWoW's
/// `UNIT_CASTEVENT`, then ClassicAPI's `UNIT_SPELLCAST_*` family — in packet order, each row's
/// state reaching the VM before any of its own events do.
///
/// The two families are independent hooks in a real install, so nothing an addon can see fixes
/// their relative order; `UNIT_CASTEVENT` goes first because it already did.
///
/// GUIDs go out in the same 16-hex-digit spelling every other `compat/` GUID uses, so one addon can
/// compare an `arg1`/`arg2` against a `UnitExists` or `UnitGUID` return without converting.
///
/// The windows are quoted on `GetTime()` (`UiScript::now`), stamped here at the drain rather than
/// at the packet, which is exactly where the stock bar stamps its own: `CastingBarFrame.lua`'s
/// `OnEvent` reads `GetTime()` when `SPELLCAST_START` reaches it, and that event is fired by
/// `ui_cast.rs`'s drain in this same set, off the same frame's clock. The two bars therefore start
/// on the same millisecond instead of one packet-time apart.
pub(crate) fn drain_cast_edges(
    script: Option<NonSendMut<UiScript>>,
    mut feed: ResMut<CastEventFeed>,
    mut windows: ResMut<CastWindows>,
    mut auras: ResMut<AuraCastFeed>,
    gates: Res<NpCastGates>,
    self_guid: Res<crate::net::SelfGuid>,
) {
    let Some(mut script) = script else {
        // No VM (a capture or headless run): drop the rows so the queue stays bounded, as
        // `ui_mirror.rs`'s own drain does. The windows go with them — nothing can read one, and
        // `GetTime()` is the VM's own clock, so there is no clock to quote them on either.
        feed.0.clear();
        windows.0.clear();
        auras.rows.clear();
        return;
    };
    let now = script.now();
    // The expiries first, and pushed before a single handler can run: a window that ended while no
    // packet arrived has to be gone by the time this tick's first `OnEvent` or `OnUpdate` asks
    // about it, not a push behind.
    windows.prune(now, &feed.reprieve());
    script.set_unit_casts(windows.snapshot());
    for row in feed.0.drain(..) {
        // One packet at a time, state then event, which is the order the reference's own handlers
        // run in — and the order that makes the two agree. An addon's `UNIT_CASTEVENT` handler
        // polls `C_Spell` for the timing the event does not carry (pfUI,
        // `modules/nameplates.lua:648-656`), so the window this row opened has to be in the VM
        // before its own event fires. Pushing once at the end of the drain instead was a real bug,
        // caught by `the_event_and_the_window_agree_inside_the_handler_the_event_woke`.
        // `SMSG_SPELL_DELAYED` and `MSG_CHANNEL_UPDATE` name no spell — they carry a duration and
        // nothing else — so their row rides as 0 and the token event takes its `arg3`/`arg4` from
        // the window the edge is *about*. Read before the fold, because a channel's stop
        // (`UPDATE(0)`) removes that window and there would be nothing left to name.
        let named = match row.spell_id {
            0 => windows.spell_of(row.caster).unwrap_or(0),
            id => id,
        };
        let folded = windows.fold(&row, now);
        if folded {
            script.set_unit_casts(windows.snapshot());
        }
        // A START whose wire cast time is 0 raises no `UNIT_CASTEVENT` word. That is this
        // client's existing behaviour preserved rather than a new rule: such a row used not to be
        // queued at all (`spell::net` tested `cast_time_ms > 0`), and it is queued now only so
        // nampower's `SPELL_START_*` can fire for a **channel**, whose START really does carry 0.
        // An instant is the other case, and the wiki's own START/CAST split says its only edge is
        // the CAST.
        let np_only_start = matches!(row.edge, CastEdge::Start { .. }) && row.duration_ms == 0;
        if let (Some(word), false) = (row.edge.word(), np_only_start) {
            script.fire_event(
                "UNIT_CASTEVENT",
                vec![
                    ScriptValue::Str(benilla_ui::script::guid_token(row.caster)),
                    ScriptValue::Str(benilla_ui::script::guid_token(row.target)),
                    ScriptValue::Str(word.to_string()),
                    ScriptValue::Int(i64::from(row.spell_id)),
                    ScriptValue::Int(i64::from(row.duration_ms)),
                ],
            );
        }
        // nampower's own cast family, behind SuperWoW's one word and ahead of ClassicAPI's
        // tokens. The three are independent hooks in a real install, so no addon can observe an
        // order between them; this one is placed second because it is the second that existed.
        fire_np_cast(&mut script, &row, named, self_guid.0.unwrap_or(0), &gates);
        // ClassicAPI's token events, once per live token per event — the fan-out and the
        // `(arg1..arg5)` shape are `benilla-ui`'s `script/cast_events.rs`, which is where the
        // token set and `spell_display` both live. Event-major rather than token-major: when one
        // unit answers two of a consumer's tokens at once (self-targeted, so `"player"` and
        // `"target"` are the same unit, and pfUI's target bar handles *both* through its
        // `UnitIsUnit(unit, "player")` leg), the failing word has to reach that bar before any
        // `STOP` does, whichever token carries it.
        for event in row.edge.token_events(folded, row.duration_ms) {
            script.fire_unit_spellcast(event, row.caster, named);
        }
        // ClassicAPI's totem slots: a totem is known only by the player's own summon landing,
        // so each completed cast of theirs is offered and the VM keeps the ones that are totems.
        // Last, behind the cast events, as `PLAYER_TOTEM_UPDATE` follows the cast that caused it.
        if row.edge == CastEdge::Cast && row.spell_id != 0 && Some(row.caster) == self_guid.0 {
            script.note_player_cast(row.spell_id);
        }
    }
    // nampower's aura events last, behind the two cast families. The three are independent hooks
    // in a real install, so no addon can observe an order between them; what *is* observable is
    // that the cast edges fire exactly where they did before this queue existed.
    for row in auras.rows.drain(..) {
        let args = vec![
            ScriptValue::Int(i64::from(row.spell_id)),
            ScriptValue::Str(benilla_ui::script::guid_token(row.caster)),
            ScriptValue::Str(benilla_ui::script::guid_token(row.target)),
            ScriptValue::Int(i64::from(row.effect)),
            ScriptValue::Int(i64::from(row.aura_name)),
            ScriptValue::Int(i64::from(row.amplitude)),
            ScriptValue::Int(i64::from(row.misc_value)),
            ScriptValue::Int(i64::from(row.duration_ms)),
            ScriptValue::Int(row.aura_cap),
        ];
        // Both names written out as LITERALS, for the reason `ui_aura.rs`'s own fire sites give:
        // `reference_ui.rs`'s beyond-1.12 event gate reads the string argument at the call and
        // cannot follow a name through a variable. Routing these two through one `&str` compiled
        // fine and left that gate blind to the pair for as long as they have existed — the same
        // mistake, in the same shape, that the aura-edge fire in `ui_aura.rs` already carries a
        // warning about.
        if row.on_self {
            script.fire_event("AURA_CAST_ON_SELF", args);
        } else {
            script.fire_event("AURA_CAST_ON_OTHER", args);
        }
    }
}

pub(crate) struct SuperWowEventsPlugin;

impl Plugin for SuperWowEventsPlugin {
    fn build(&self, app: &mut App) {
        app.add_observer(on_cvar);
        app.init_resource::<CastEventFeed>()
            .init_resource::<CastWindows>()
            .init_resource::<AuraCastFeed>()
            .init_resource::<NpCastGates>()
            // In `UnitFeed`, like the mirror-timer drain: the edges are produced by the net
            // handlers earlier in the frame and must reach Lua before this tick's `OnUpdate`.
            // After the local cancel, whose `Abort` edge this drains the same frame — the same
            // order `ui_cast.rs`'s stock-bar drain declares, so the two close together.
            .add_systems(
                Update,
                drain_cast_edges
                    .in_set(UnitFeed)
                    .after(crate::spell::LocalCancel)
                    // Before the aura feed's own events, which is the one order inside this set
                    // that an addon *can* see: pfUI's libdebuff correlates a `DEBUFF_ADDED_OTHER`
                    // against the `AURA_CAST_ON_*` that preceded it to learn the caster
                    // (`libdebuff.lua:1391-1404`, the `allAuraCasts` fallback). The two normally
                    // arrive a round trip apart, but an instant's GO and the descriptor delta it
                    // causes can land in one drain — and then the undeclared order would decide
                    // whether a debuff gets a caster, about half the time.
                    .before(crate::ui_aura::AuraEvents),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    /// A window `start`..`end` on the `GetTime()` clock, as a reader would see it.
    fn window(w: &UnitCastState) -> (u32, f64, f64, bool, u32) {
        (w.spell_id, w.start, w.end, w.channel, w.delay_ms)
    }

    #[test]
    fn a_zero_caster_is_never_queued() {
        let mut feed = CastEventFeed::default();
        feed.push(0, Some(7), CastEdge::Start { window: true }, 133, 1500);
        assert!(
            feed.0.is_empty(),
            "arg1 is what every consumer keys on; a 0 GUID names nothing"
        );
        feed.push(10, None, CastEdge::Cast, 133, 0);
        assert_eq!(feed.0.len(), 1);
        assert_eq!(
            feed.0[0].target, 0,
            "an absent target rides as 0, not dropped"
        );
    }

    #[test]
    fn the_words_are_the_wikis_own_spelling_and_the_state_only_edges_have_none() {
        assert_eq!(CastEdge::Start { window: true }.word(), Some("START"));
        assert_eq!(CastEdge::Start { window: false }.word(), Some("START"));
        assert_eq!(CastEdge::Cast.word(), Some("CAST"));
        assert_eq!(CastEdge::Fail.word(), Some("FAIL"));
        assert_eq!(CastEdge::Channel.word(), Some("CHANNEL"));
        for silent in [
            CastEdge::Delay,
            CastEdge::ChannelUpdate,
            CastEdge::Abort,
            CastEdge::ResultFail,
        ] {
            assert_eq!(
                silent.word(),
                None,
                "the wiki lists six words and {silent:?} is not one — it must fire nothing"
            );
        }
    }

    #[test]
    fn the_drain_fires_each_row_in_order_with_guid_tokens() {
        let mut app = App::new();
        app.init_resource::<CastEventFeed>();
        app.init_resource::<CastWindows>();
        app.init_resource::<AuraCastFeed>();
        app.init_resource::<NpCastGates>();
        app.init_resource::<crate::net::SelfGuid>();
        app.insert_non_send_resource(UiScript::new().unwrap());
        // A frame that records every UNIT_CASTEVENT it hears, so the assertion reads the real
        // dispatch path rather than the queue.
        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .run(
                r#"
                seen = {}
                f = CreateFrame("Frame")
                f:RegisterEvent("UNIT_CASTEVENT")
                f:SetScript("OnEvent", function()
                    table.insert(seen, arg1 .. "/" .. arg2 .. "/" .. arg3 .. "/" .. arg4 .. "/" .. arg5)
                end)
                "#,
            )
            .unwrap();

        {
            let mut feed = app.world_mut().resource_mut::<CastEventFeed>();
            feed.push(
                0x2a,
                Some(0x63),
                CastEdge::Start { window: true },
                133,
                1500,
            );
            feed.push(0x2a, None, CastEdge::Fail, 133, 0);
        }
        app.world_mut().run_system_once(drain_cast_edges).unwrap();

        let seen: Vec<String> = app
            .world()
            .non_send_resource::<UiScript>()
            .eval("return seen")
            .unwrap();
        assert_eq!(
            seen,
            vec![
                "0x000000000000002A/0x0000000000000063/START/133/1500".to_string(),
                "0x000000000000002A/0x0000000000000000/FAIL/133/0".to_string(),
            ],
            "packet order, and `0x` + 16 uppercase digits as `guid_token` writes them"
        );
        assert!(
            app.world().resource::<CastEventFeed>().0.is_empty(),
            "the drain empties the queue"
        );
    }

    #[test]
    fn no_vm_drops_the_rows_instead_of_growing_the_queue() {
        let mut app = App::new();
        app.init_resource::<CastEventFeed>();
        app.init_resource::<CastWindows>();
        app.init_resource::<AuraCastFeed>();
        app.init_resource::<NpCastGates>();
        app.init_resource::<crate::net::SelfGuid>();
        app.world_mut()
            .resource_mut::<CastEventFeed>()
            .push(0x2a, None, CastEdge::Cast, 133, 0);
        app.world_mut().run_system_once(drain_cast_edges).unwrap();
        assert!(app.world().resource::<CastEventFeed>().0.is_empty());
        assert!(
            app.world().resource::<CastWindows>().0.is_empty(),
            "no VM means no GetTime() clock to quote a window on, so none is kept"
        );
    }

    /// The arithmetic, read straight off the fold: a 3 s cast begun at t=100 runs 100..103, and
    /// 1.2 s in it is 40% through — the brief's own worked case.
    #[test]
    fn a_start_opens_a_window_of_exactly_the_wires_cast_time() {
        let mut w = CastWindows::default();
        w.fold(
            &row(0x2a, CastEdge::Start { window: true }, 133, 3_000),
            100.0,
        );
        assert_eq!(
            window(&w.0[0]),
            (133, 100.0, 103.0, false, 0),
            "start = the drain's GetTime(), end = start + the wire's cast time"
        );
        // What pfUI's OnUpdate computes at t=101.2 (`cur = nowSec - startMs / 1000`).
        let (start, end) = (w.0[0].start, w.0[0].end);
        assert!(
            ((101.2 - start) / (end - start) - 0.4).abs() < 1e-9,
            "1.2 s into a 3 s cast is 40% of the bar"
        );
        w.prune(101.2, &[]);
        assert_eq!(w.0.len(), 1, "a live cast survives the prune");
        // Reprieved: this tick's queue already holds the GO that will close it, so the sweep
        // leaves it to that row. The reprieve is keyed on the spell id, so a *different* spell's
        // resolution does not save it.
        w.prune(103.5, &[(0x2a, Some(20_647))]);
        assert_eq!(w.0.len(), 0, "another spell's resolution is no reprieve");
        w.fold(
            &row(0x2a, CastEdge::Start { window: true }, 133, 3_000),
            100.0,
        );
        w.prune(103.5, &[(0x2a, Some(133))]);
        assert_eq!(
            w.0.len(),
            1,
            "its own resolution is queued: the row closes it and fires STOP, rather than the \
             sweep taking it silently"
        );
        w.prune(103.5, &[]);
        assert!(w.0.is_empty(), "past its end a window describes nothing");
    }

    /// Pushback must move the bar, and move only its end — that is the behaviour pfUI diffs
    /// (`modules/castbar.lua:395-402`: "`SpellDelayed_h` bumps `g_cast.endMs` ... while `startMs`
    /// stays put, so we diff endMs").
    #[test]
    fn pushback_slides_the_end_out_and_leaves_the_start_where_it_was() {
        let mut w = CastWindows::default();
        w.fold(
            &row(0x2a, CastEdge::Start { window: true }, 133, 3_000),
            100.0,
        );
        w.fold(&row(0x2a, CastEdge::Delay, 133, 500), 101.2);
        assert_eq!(
            window(&w.0[0]),
            (133, 100.0, 103.5, false, 500),
            "+500 ms of pushback: end 103 -> 103.5, start still 100, total carried for arg 11"
        );
        // The fraction the bar draws has to have gone *backwards* at the same instant.
        let (start, end) = (w.0[0].start, w.0[0].end);
        assert!(
            ((101.2 - start) / (end - start) - 0.342_857).abs() < 1e-5,
            "the same moment is now 34.3% of a longer bar, not 40% of the old one"
        );
        // A second hit accumulates rather than replacing.
        w.fold(&row(0x2a, CastEdge::Delay, 133, 300), 101.5);
        assert_eq!(window(&w.0[0]), (133, 100.0, 103.8, false, 800));
    }

    /// The three ends, each keyed on the spell id for the reason `PendingCast::clear_if` is.
    #[test]
    fn a_resolution_closes_only_its_own_spells_window() {
        for ending in [CastEdge::Cast, CastEdge::Fail, CastEdge::Abort] {
            let mut w = CastWindows::default();
            w.fold(
                &row(0x2a, CastEdge::Start { window: true }, 133, 3_000),
                100.0,
            );
            // A proc firing mid-cast resolves a different spell id; the bar must survive it.
            w.fold(&row(0x2a, ending, 20_647, 0), 101.0);
            assert_eq!(
                w.0.len(),
                1,
                "{ending:?} for another spell must not take down this cast's window"
            );
            w.fold(&row(0x2a, ending, 133, 0), 102.0);
            assert!(w.0.is_empty(), "{ending:?} for its own spell closes it");
        }
    }

    /// An instant and a spell the stock bar suppresses open no window — and, just as importantly,
    /// reap nothing: a hunter's Auto Shot START arrives mid-Aimed-Shot.
    #[test]
    fn an_instant_or_bar_less_start_neither_opens_a_window_nor_reaps_one() {
        let mut w = CastWindows::default();
        w.fold(
            &row(0x2a, CastEdge::Start { window: true }, 19_434, 3_000),
            100.0,
        );
        // Auto Shot (75): an instant `SpellCastTimes.dbc` row, so `opens_cast_bar` said false.
        w.fold(
            &row(0x2a, CastEdge::Start { window: false }, 75, 500),
            101.0,
        );
        // An instant with no cast time at all.
        w.fold(
            &row(0x2a, CastEdge::Start { window: true }, 2_098, 0),
            101.5,
        );
        assert_eq!(
            w.0.len(),
            1,
            "neither opened a window of its own, and neither touched the Aimed Shot one"
        );
        assert_eq!(window(&w.0[0]), (19_434, 100.0, 103.0, false, 0));
    }

    /// `MSG_CHANNEL_START` then `UPDATE`: a channel is its own kind of window, re-quoted from now
    /// on every update, and `UPDATE(0)` is its stop — natural end or interrupt.
    #[test]
    fn a_channel_is_a_separate_window_whose_update_requotes_its_end() {
        let mut w = CastWindows::default();
        w.fold(&row(0x2a, CastEdge::Channel, 5_143, 5_000), 100.0);
        assert_eq!(window(&w.0[0]), (5_143, 100.0, 105.0, true, 0));
        // Pushback on a channel shortens it, which arrives as a re-quoted remainder.
        w.fold(&row(0x2a, CastEdge::ChannelUpdate, 0, 3_500), 101.0);
        assert_eq!(
            window(&w.0[0]),
            (5_143, 100.0, 104.5, true, 0),
            "end = now + remaining; start stays, so pfUI's `endTime - endMs` diff reads -0.5"
        );
        w.fold(&row(0x2a, CastEdge::ChannelUpdate, 0, 0), 102.0);
        assert!(w.0.is_empty(), "UPDATE(0) is the channel's stop edge");
    }

    /// A cast and a channel are never both live for one unit, and a channel is not closed by the
    /// cast-side resolutions: `SMSG_SPELL_GO` arrives at a channel's *start*, before
    /// `MSG_CHANNEL_START`, so a GO that reaped channels would reap the one about to open.
    #[test]
    fn a_start_replaces_a_channel_and_a_resolution_never_reaps_one() {
        let mut w = CastWindows::default();
        w.fold(&row(0x2a, CastEdge::Channel, 5_143, 5_000), 100.0);
        w.fold(&row(0x2a, CastEdge::Cast, 5_143, 0), 100.5);
        assert_eq!(
            w.0.len(),
            1,
            "the GO of the channelled spell is not its end"
        );
        w.fold(
            &row(0x2a, CastEdge::Start { window: true }, 133, 3_000),
            101.0,
        );
        assert_eq!(w.0.len(), 1, "one unit casts one thing");
        assert_eq!(window(&w.0[0]), (133, 101.0, 104.0, false, 0));
    }

    /// Two casters at once, which is the nameplate case: each window answers for its own GUID and
    /// an edge for one never touches the other.
    #[test]
    fn windows_are_keyed_per_caster() {
        let mut w = CastWindows::default();
        w.fold(
            &row(0x2a, CastEdge::Start { window: true }, 133, 3_000),
            100.0,
        );
        w.fold(
            &row(0x63, CastEdge::Start { window: true }, 686, 2_000),
            100.0,
        );
        w.fold(&row(0x2a, CastEdge::Fail, 133, 0), 100.5);
        assert_eq!(w.0.len(), 1);
        assert_eq!(w.0[0].guid, 0x63, "only the failing caster's window closed");
    }

    /// The whole path in one tick: a `SMSG_SPELL_START`-shaped row in, and Lua reading the cast
    /// back off the unit token that names the caster. This is the join the two halves meet at —
    /// the fold's arithmetic is pinned above, the return shape in `benilla-ui`'s
    /// `script/tests/cast_info.rs`, and nothing but this proves the push actually lands.
    #[test]
    fn a_queued_start_is_readable_from_lua_as_the_tokens_cast_the_same_tick() {
        use benilla_ui::script::{SpellBookState, SpellSlotView, UnitState};

        let mut app = App::new();
        app.init_resource::<CastEventFeed>();
        app.init_resource::<CastWindows>();
        app.init_resource::<AuraCastFeed>();
        app.init_resource::<NpCastGates>();
        app.init_resource::<crate::net::SelfGuid>();
        let mut script = UiScript::new().unwrap();
        script.set_now(100.0);
        script.set_spellbook(SpellBookState {
            slots: vec![SpellSlotView {
                spell_id: 116,
                name: "Frostbolt".into(),
                texture: Some("Interface\\Icons\\Spell_Frost_FrostBolt02".into()),
                ..Default::default()
            }],
            ..Default::default()
        });
        script.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                has_object: true,
                guid: 0x63,
                name: Some("Kobold Geomancer".into()),
                ..Default::default()
            }),
        );
        app.insert_non_send_resource(script);

        app.world_mut().resource_mut::<CastEventFeed>().push(
            0x63,
            None,
            CastEdge::Start { window: true },
            116,
            3_000,
        );
        app.world_mut().run_system_once(drain_cast_edges).unwrap();

        let read = app
            .world()
            .non_send_resource::<UiScript>()
            .eval::<(String, f64, f64, u32)>(
                r#"local n, _, _, a, b, _, _, _, id = C_Spell.UnitCastingInfo("target")
                   return n, a, b, id"#,
            )
            .unwrap();
        assert_eq!(
            read,
            ("Frostbolt".to_string(), 100_000.0, 103_000.0, 116),
            "ms on the GetTime() clock the drain stamped from, named off the book"
        );
    }

    /// The module header's claim, made testable: an addon woken by `UNIT_CASTEVENT` and asking
    /// `UnitCastingInfo` in that same handler must not be told two different things. One queue,
    /// one fold, one tick — so the event's `arg4` and the window's `spellID` are the same number
    /// by construction, and this is the test that would catch them being split in two again.
    #[test]
    fn the_event_and_the_window_agree_inside_the_handler_the_event_woke() {
        use benilla_ui::script::{SpellBookState, SpellSlotView, UnitState};

        let mut app = App::new();
        app.init_resource::<CastEventFeed>();
        app.init_resource::<CastWindows>();
        app.init_resource::<AuraCastFeed>();
        app.init_resource::<NpCastGates>();
        app.init_resource::<crate::net::SelfGuid>();
        let mut script = UiScript::new().unwrap();
        script.set_now(100.0);
        script.set_spellbook(SpellBookState {
            slots: vec![SpellSlotView {
                spell_id: 116,
                name: "Frostbolt".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        script.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                has_object: true,
                guid: 0x63,
                name: Some("Kobold Geomancer".into()),
                ..Default::default()
            }),
        );
        app.insert_non_send_resource(script);
        // pfUI's own idiom (`modules/nameplates.lua:648-656`): the UNIT_CASTEVENT payload carries
        // no timing, so the handler polls `C_Spell` for the window behind it.
        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .run(
                r#"
                verdict = "handler never ran"
                f = CreateFrame("Frame")
                f:RegisterEvent("UNIT_CASTEVENT")
                f:SetScript("OnEvent", function()
                    if arg3 ~= "START" then return end
                    local name, _, _, startMs, endMs, _, _, _, spellID =
                        C_Spell.UnitCastingInfo("target")
                    if not name then
                        verdict = "the event fired but the window is not there yet"
                    elseif spellID ~= arg4 then
                        verdict = "event says " .. arg4 .. ", window says " .. spellID
                    elseif endMs - startMs ~= arg5 then
                        verdict = "event says " .. arg5 .. "ms, window says " ..
                            (endMs - startMs) .. "ms"
                    else
                        verdict = "agree"
                    end
                end)
                "#,
            )
            .unwrap();

        app.world_mut().resource_mut::<CastEventFeed>().push(
            0x63,
            None,
            CastEdge::Start { window: true },
            116,
            3_000,
        );
        app.world_mut().run_system_once(drain_cast_edges).unwrap();

        assert_eq!(
            app.world()
                .non_send_resource::<UiScript>()
                .eval::<String>("return verdict")
                .unwrap(),
            "agree",
            "the window has to be folded before the event fires, and off the same row"
        );
    }

    fn row(caster: u64, edge: CastEdge, spell_id: u32, duration_ms: u32) -> CastEventRow {
        CastEventRow {
            caster,
            target: 0,
            edge,
            spell_id,
            duration_ms,
            np: NpCastColumns::default(),
        }
    }

    // ── The `UNIT_SPELLCAST_*` token events ───────────────────────────────────────────────────
    //
    // The fan-out and the five arguments are pinned in `benilla-ui`'s `script/tests/cast_info.rs`
    // (that is where the token set and `spell_display` live). What is pinned here is the part only
    // this file decides: which events a wire edge raises, in what order, and whether the bar the
    // player watches ends up showing the truth. The method is the one `cast_info.rs` and
    // `nameplate_tokens.rs` use — run **pfUI's own handler bodies**, transcribed, against the real
    // fold, because an event's contract is only correct relative to the code that handles it.

    /// Frostbolt, and a cast long enough to watch: the ids are real so a reader can check them.
    const FROSTBOLT: u32 = 116;
    /// Arcane Missiles, the channel.
    const ARCANE_MISSILES: u32 = 5_143;
    /// Auto Shot: an instant `SpellCastTimes.dbc` row, so `opens_cast_bar` says no bar.
    const AUTO_SHOT: u32 = 75;

    /// The player's and the mob's GUIDs, as the feeds name them.
    const ME: u64 = 0x2a;

    /// A GUID as every `compat/` event writes it, so a test asserts the spelling once rather than
    /// repeating sixteen digits.
    fn tok(guid: u64) -> String {
        benilla_ui::script::guid_token(guid)
    }
    const MOB: u64 = 0x63;
    /// A second mob, for the multi-hit fan-out of nampower's aura events.
    const MOB2: u64 = 0x64;

    /// pfUI's cast-bar lifecycle, transcribed from `modules/castbar.lua`: `ClearBar` (`:24-39`),
    /// `StampBar`'s state and primed fill (`:89-144`), `RefreshBar` (`:148-175`), the per-frame
    /// `OnUpdate` (`:250-306`) and the whole `OnEvent` body (`:340-420`) — the last one verbatim,
    /// since it is the thing under test. Only the drawing is dropped: a bar's observable state is
    /// `startTime`/`endTime`/`isChannel`/`delay`/`value`/`max`, plus the `failcolor` flash
    /// `ClearBar(cb, true)` paints, which is how a cancelled cast is shown.
    const PFUI_CASTBAR: &str = r#"
-- `:24-39`. `failcolor`/`value`/`max` stand in for SetStatusBarColor/SetValue/SetMinMaxValues.
function ClearBar(cb, failed)
  local wasActive = cb.endTime ~= nil
  cb.startTime, cb.endTime, cb.isChannel = nil, nil, nil
  cb.activeName, cb.spellID = nil, nil
  cb.isTradeskill = nil
  cb.tradeskillTotal, cb.tradeskillCompleted, cb.tradeskillSpellID = nil, nil, nil
  cb.lastMax = nil
  cb.delay = 0
  if failed and wasActive then
    cb.failcolor = 1
    cb.max, cb.value = 1, 1
  end
  cb.fadeout = 1
end

-- `:89-144`, the state and the primed fill; the icon/lag/text rendering is dropped.
function StampBar(cb, name, tex, startMs, endMs, spellID, isChannel, delayMs, isTradeskill, rank)
  cb.startTime, cb.endTime, cb.isChannel = startMs, endMs, isChannel
  cb.spellID, cb.activeName, cb.isTradeskill = spellID, name, isTradeskill
  cb.delay = (delayMs or 0) / 1000
  cb.fadeout = nil
  cb.failcolor = nil
  -- `:102-107`: the event's rank wins; only the re-poll, with no event in hand, looks it up.
  if not rank and spellID then rank = C_Spell.GetSpellSubtext(spellID) or "" end
  rank = rank or ""
  cb.rank = rank
  cb.label = name .. (rank ~= "" and (" [" .. rank .. "]") or "")
  local duration = (endMs - startMs) / 1000
  local nowSec = GetTime()
  local cur = isChannel and (endMs / 1000 - nowSec) or (nowSec - startMs / 1000)
  if cur < 0 then cur = 0 elseif cur > duration then cur = duration end
  cb.max, cb.value = duration, cur
end

-- `:148-175`.
function RefreshBar(cb, rank)
  local query = cb.unitstr ~= "" and cb.unitstr or cb.unitname
  if not query or (cb.unitstr ~= "" and not UnitExists(cb.unitstr)) then
    ClearBar(cb)
    return
  end
  local name, _, tex, startMs, endMs, isTradeskill, _, _, spellID, _, delayMs = C_Spell.UnitCastingInfo(query)
  local isChan
  if not name then
    name, _, tex, startMs, endMs, _, _, spellID = C_Spell.UnitChannelInfo(query)
    isChan = true
  end
  if name and startMs and endMs then
    StampBar(cb, name, tex, startMs, endMs, spellID, isChan, delayMs, isTradeskill, rank)
  else
    ClearBar(cb)
  end
end

-- `:250-306`, the OnUpdate the player actually watches, minus the alpha fade and the spark.
function Tick(cb)
  if cb.fadeout then return "fading" end
  if not cb.endTime then return "blank" end
  if cb.unitstr ~= "" and cb.unitstr ~= "player" and not UnitExists(cb.unitstr) then
    ClearBar(cb)
    return "dropped: unit gone"
  end
  local now = GetTime()
  local endSec = cb.endTime / 1000
  if now >= endSec then
    ClearBar(cb)
    return "dropped: window over"
  end
  local startSec = cb.startTime / 1000
  local max = endSec - startSec
  local cur = cb.isChannel and (endSec - now) or (now - startSec)
  if cur > max then cur = max end
  if cur < 0 then cur = 0 end
  cb.value, cb.max = cur, max
  return "drawing"
end

-- `:467-478`'s hook would set this; nothing here does, so the merge must never engage.
function EnterTradeskillMerge(cb) cb.merged = 1 end
function StartTradeskillCraft(cb) cb.crafts = (cb.crafts or 0) + 1 end

bars = {}
function CreateCastbar(name, unitstr)
  local cb = CreateFrame("Frame", name, UIParent)
  cb.unitstr = unitstr
  cb.delay = 0
  bars[unitstr] = cb
  cb:RegisterEvent("UNIT_SPELLCAST_START")
  cb:RegisterEvent("UNIT_SPELLCAST_STOP")
  cb:RegisterEvent("UNIT_SPELLCAST_FAILED")
  cb:RegisterEvent("UNIT_SPELLCAST_INTERRUPTED")
  cb:RegisterEvent("UNIT_SPELLCAST_DELAYED")
  cb:RegisterEvent("UNIT_SPELLCAST_SUCCEEDED")
  cb:RegisterEvent("UNIT_SPELLCAST_CHANNEL_START")
  cb:RegisterEvent("UNIT_SPELLCAST_CHANNEL_STOP")
  cb:RegisterEvent("UNIT_SPELLCAST_CHANNEL_UPDATE")
  if unitstr == "target" then cb:RegisterEvent("PLAYER_TARGET_CHANGED") end
  -- `:340-420`, verbatim.
  cb:SetScript("OnEvent", function()
    local unit = this.unitstr
    if event == "PLAYER_TARGET_CHANGED" or event == "PLAYER_FOCUS_CHANGED" then
      RefreshBar(this)
      return
    end
    if arg1 ~= unit and not (arg1 == "player" and UnitIsUnit(unit, "player")) then
      return
    end
    if event == "UNIT_SPELLCAST_START" or event == "UNIT_SPELLCAST_CHANNEL_START" then
      if this.tradeskillTotal then
        StartTradeskillCraft(this)
      else
        RefreshBar(this, arg5)
        if this.isTradeskill and (this.pendingTradeskillCount or 0) > 1 then
          EnterTradeskillMerge(this, this.startTime, this.endTime, this.pendingTradeskillCount)
        end
        this.pendingTradeskillCount = nil
      end
    elseif event == "UNIT_SPELLCAST_SUCCEEDED" then
      if this.tradeskillTotal and arg3 == this.tradeskillSpellID then
        this.tradeskillCompleted = (this.tradeskillCompleted or 0) + 1
      end
    elseif event == "UNIT_SPELLCAST_CHANNEL_STOP" then
      if this.isChannel then ClearBar(this) end
    elseif event == "UNIT_SPELLCAST_STOP" then
      if not this.tradeskillTotal then ClearBar(this) end
    elseif event == "UNIT_SPELLCAST_FAILED" or event == "UNIT_SPELLCAST_INTERRUPTED" then
      ClearBar(this, true)
    elseif event == "UNIT_SPELLCAST_DELAYED" or event == "UNIT_SPELLCAST_CHANNEL_UPDATE" then
      if this.endTime and not this.tradeskillTotal then
        local query = this.unitstr ~= "" and this.unitstr or this.unitname
        local startMs, endMs
        if this.isChannel then
          local _, _, _, s, e = C_Spell.UnitChannelInfo(query)
          startMs, endMs = s, e
        else
          local _, _, _, s, e = C_Spell.UnitCastingInfo(query)
          startMs, endMs = s, e
        end
        if startMs and endMs then
          local shift = this.isChannel and (this.endTime - endMs) or (endMs - this.endTime)
          this.delay = (this.delay or 0) + shift / 1000
          this.startTime = startMs
          this.endTime = endMs
          this.max = (endMs - startMs) / 1000
        end
      end
    end
  end)
  return cb
end
CreateCastbar("pfPlayerCastbar", "player")
CreateCastbar("pfTargetCastbar", "target")

-- Every event benilla fires at a cast, in order, so a test can read the sequence as well as the
-- end state. The stock `SPELLCAST_*` go in the same list: that is the comparison that matters.
seen = {}
spy = CreateFrame("Frame")
for _, e in ipairs({ "UNIT_SPELLCAST_START", "UNIT_SPELLCAST_STOP", "UNIT_SPELLCAST_FAILED",
                     "UNIT_SPELLCAST_INTERRUPTED", "UNIT_SPELLCAST_DELAYED",
                     "UNIT_SPELLCAST_SUCCEEDED", "UNIT_SPELLCAST_CHANNEL_START",
                     "UNIT_SPELLCAST_CHANNEL_STOP", "UNIT_SPELLCAST_CHANNEL_UPDATE",
                     "UNIT_CASTEVENT",
                     "SPELLCAST_START", "SPELLCAST_STOP", "SPELLCAST_FAILED",
                     "SPELLCAST_INTERRUPTED", "SPELLCAST_DELAYED",
                     "SPELLCAST_CHANNEL_START", "SPELLCAST_CHANNEL_STOP",
                     "SPELLCAST_CHANNEL_UPDATE" }) do
  spy:RegisterEvent(e)
end
spy:SetScript("OnEvent", function()
  if event == "UNIT_CASTEVENT" then
    table.insert(seen, "UNIT_CASTEVENT/" .. arg3)
  elseif strsub(event, 1, 5) == "UNIT_" then
    table.insert(seen, event .. "/" .. arg1)
  else
    -- The stock bar's own events, stamped with the clock their handler would read.
    table.insert(seen, event .. "@" .. string.format("%.3f", GetTime()))
  end
end)
"#;

    /// An app holding **both** drains — the stock cast bar's (`ui_cast.rs`'s `feed_cast_bar`) and
    /// this file's — because the property under test is that they agree. They are both in
    /// `UnitFeed` in the real schedule and both stamp off the same frame's `GetTime()`, so a test
    /// that ran only one of them could not see them drift.
    fn castbar_app(now: f64) -> App {
        use benilla_ui::script::{SpellBookState, SpellSlotView, UnitState};

        let mut app = App::new();
        app.init_resource::<CastEventFeed>()
            .init_resource::<CastWindows>()
            .init_resource::<AuraCastFeed>()
            .init_resource::<NpCastGates>()
            .init_resource::<crate::ui_cast::CastBarFeed>()
            .init_resource::<crate::spell::PendingCast>()
            .init_resource::<crate::spell::QueuedMeleeSpell>()
            .init_resource::<crate::spell::AutoRepeatActive>()
            .init_resource::<crate::net::SelfGuid>()
            .init_resource::<crate::net::GuidIndex>();
        // The real 1.12 rows: Frostbolt rank 1 is a 1.5 s cast... but a 3 s one reads more
        // plainly in the arithmetic below, and the wire carries the number either way. Auto Shot
        // points at the instant sentinel row, which is what makes `opens_cast_bar` refuse it.
        let mut spells = crate::ui_action::Spells::empty_for_tests();
        spells.catalog = benilla_formats::SpellCatalog::from_displays(
            [
                (
                    FROSTBOLT,
                    benilla_formats::SpellDisplay {
                        name: "Frostbolt".into(),
                        casting_time_index: 5,
                        ..Default::default()
                    },
                ),
                (
                    ARCANE_MISSILES,
                    benilla_formats::SpellDisplay {
                        name: "Arcane Missiles".into(),
                        casting_time_index: 1,
                        ..Default::default()
                    },
                ),
                (
                    AUTO_SHOT,
                    benilla_formats::SpellDisplay {
                        name: "Auto Shot".into(),
                        casting_time_index: 1,
                        ..Default::default()
                    },
                ),
            ]
            .into_iter()
            .collect(),
        );
        spells.cast_times = benilla_formats::SpellCastTimeCatalog::from_rows([
            (
                1,
                benilla_formats::SpellCastTime {
                    base_ms: 0,
                    per_level_ms: 0,
                    minimum_ms: 0,
                },
            ),
            (
                5,
                benilla_formats::SpellCastTime {
                    base_ms: 3_000,
                    per_level_ms: 0,
                    minimum_ms: 3_000,
                },
            ),
        ]);
        app.insert_resource(spells);
        app.world_mut().resource_mut::<crate::net::SelfGuid>().0 = Some(ME);

        let mut script = UiScript::new().unwrap();
        script.set_now(now);
        script.set_spellbook(SpellBookState {
            slots: vec![
                SpellSlotView {
                    spell_id: FROSTBOLT,
                    name: "Frostbolt".into(),
                    rank: Some("Rank 1".into()),
                    texture: Some("Interface\\Icons\\Spell_Frost_FrostBolt02".into()),
                    ..Default::default()
                },
                SpellSlotView {
                    spell_id: ARCANE_MISSILES,
                    name: "Arcane Missiles".into(),
                    rank: Some("Rank 1".into()),
                    ..Default::default()
                },
                SpellSlotView {
                    spell_id: AUTO_SHOT,
                    name: "Auto Shot".into(),
                    rank: None,
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
        for (token, guid, name) in [
            ("player", ME, "Tester"),
            ("target", MOB, "Kobold Geomancer"),
        ] {
            script.set_unit(
                token,
                Some(UnitState {
                    exists: true,
                    has_object: true,
                    guid,
                    name: Some(name.into()),
                    ..Default::default()
                }),
            );
        }
        script.run(PFUI_CASTBAR).unwrap();
        app.insert_non_send_resource(script);
        app
    }

    /// Run the frame: the clock, then both drains, in the order the schedule declares.
    fn frame(app: &mut App, now: f64) {
        use bevy::ecs::system::RunSystemOnce;
        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .set_now(now);
        app.world_mut()
            .run_system_once(crate::ui_cast::feed_cast_bar)
            .unwrap();
        app.world_mut().run_system_once(drain_cast_edges).unwrap();
    }

    /// Every event the frame fired, in order, as the spy recorded it.
    fn seen(app: &App) -> Vec<String> {
        app.world()
            .non_send_resource::<UiScript>()
            .eval("return seen")
            .unwrap()
    }

    /// One bar's state, as pfUI left it.
    fn bar(app: &App, unit: &str, field: &str) -> String {
        app.world()
            .non_send_resource::<UiScript>()
            .eval(&format!("return tostring(bars[\"{unit}\"].{field})"))
            .unwrap()
    }

    /// The mapping, as a table: one wire packet per row, the stock `SPELLCAST_*` word
    /// `ui_cast.rs` gives it, and the `UNIT_SPELLCAST_*` this file gives it. The point of reading
    /// them side by side is that **they are the same word** — that is the whole reason pfUI's
    /// replacement bar and `CastingBarFrame` cannot tell two different stories about one cast.
    #[test]
    fn every_token_event_is_the_stock_bars_own_word_for_the_same_packet() {
        let cases: &[(&str, CastEdge, &str, &[&str])] = &[
            (
                "SMSG_SPELL_START (timed, bar)",
                CastEdge::Start { window: true },
                "SPELLCAST_START",
                &["UNIT_SPELLCAST_START"],
            ),
            (
                "SMSG_SPELL_GO",
                CastEdge::Cast,
                "SPELLCAST_STOP",
                &["UNIT_SPELLCAST_SUCCEEDED", "UNIT_SPELLCAST_STOP"],
            ),
            (
                "SMSG_SPELL_FAILED_OTHER",
                CastEdge::Fail,
                "SPELLCAST_INTERRUPTED",
                &["UNIT_SPELLCAST_INTERRUPTED", "UNIT_SPELLCAST_STOP"],
            ),
            (
                "SMSG_CAST_RESULT (failure)",
                CastEdge::ResultFail,
                "SPELLCAST_FAILED",
                &["UNIT_SPELLCAST_FAILED", "UNIT_SPELLCAST_STOP"],
            ),
            (
                "local Esc/move cancel",
                CastEdge::Abort,
                "SPELLCAST_STOP + SPELLCAST_INTERRUPTED",
                &["UNIT_SPELLCAST_INTERRUPTED", "UNIT_SPELLCAST_STOP"],
            ),
            (
                "SMSG_SPELL_DELAYED",
                CastEdge::Delay,
                "SPELLCAST_DELAYED",
                &["UNIT_SPELLCAST_DELAYED"],
            ),
            (
                "MSG_CHANNEL_START",
                CastEdge::Channel,
                "SPELLCAST_CHANNEL_START",
                &["UNIT_SPELLCAST_CHANNEL_START"],
            ),
        ];
        for (packet, edge, stock, want) in cases {
            assert_eq!(
                edge.token_events(true, 1),
                *want,
                "{packet}: the stock bar reads it as {stock}"
            );
            // Nothing folded means nothing happened to a bar, so nothing is announced about one —
            // except the GO, whose `SUCCEEDED` is about the spell going off, not about a bar.
            let unfolded = edge.token_events(false, 1);
            if matches!(edge, CastEdge::Cast) {
                assert_eq!(unfolded, ["UNIT_SPELLCAST_SUCCEEDED"]);
            } else {
                assert!(
                    unfolded.is_empty(),
                    "{packet} changed no window, so it must announce nothing"
                );
            }
        }
        // `MSG_CHANNEL_UPDATE` is two events in one packet, split on the remaining time, exactly
        // as `ui_cast.rs` splits `SPELLCAST_CHANNEL_UPDATE` from `SPELLCAST_CHANNEL_STOP`.
        assert_eq!(
            CastEdge::ChannelUpdate.token_events(true, 3_500),
            ["UNIT_SPELLCAST_CHANNEL_UPDATE"]
        );
        assert_eq!(
            CastEdge::ChannelUpdate.token_events(true, 0),
            ["UNIT_SPELLCAST_CHANNEL_STOP"]
        );
    }

    /// **The brief's timing case, end to end.** A cast starts, is pushed back, and completes; the
    /// bar has to walk the same sequence the stock `CastingBarFrame` walks, off the same clock.
    ///
    /// The millisecond claim is what the interleaved `seen` list proves: `SPELLCAST_START` is
    /// stamped with the `GetTime()` its own handler reads, and pfUI's `startTime` comes from the
    /// window — if the two drains stamped from different clocks, or one ran a frame behind, these
    /// two numbers would differ and the player would watch two bars at two offsets.
    #[test]
    fn the_players_bar_walks_start_pushback_and_stop_in_step_with_the_stock_bar() {
        let mut app = castbar_app(100.0);
        // One `SMSG_SPELL_START`, as the producer splits it: the stock bar edge and the window
        // edge, from the one packet read (`spell::net`'s `on_spell_start`).
        app.world_mut()
            .resource_mut::<crate::ui_cast::CastBarFeed>()
            .0
            .push(crate::ui_cast::CastBarEdge::Start {
                spell_id: FROSTBOLT,
                cast_time_ms: 3_000,
            });
        app.world_mut().resource_mut::<CastEventFeed>().push(
            ME,
            Some(MOB),
            CastEdge::Start { window: true },
            FROSTBOLT,
            3_000,
        );
        frame(&mut app, 100.0);
        assert_eq!(
            seen(&app),
            vec![
                "SPELLCAST_START@100.000".to_string(),
                "UNIT_CASTEVENT/START".to_string(),
                "UNIT_SPELLCAST_START/player".to_string(),
            ],
            "the stock bar's event and the token event come off one packet in one frame"
        );
        assert_eq!(
            bar(&app, "player", "startTime"),
            "100000",
            "ms on the same GetTime() the stock handler just read — not a packet-time apart"
        );
        assert_eq!(bar(&app, "player", "endTime"), "103000");
        assert_eq!(
            bar(&app, "player", "label"),
            "Frostbolt [Rank 1]",
            "arg5 carried the rank, so no second lookup could disagree with it"
        );
        assert_eq!(
            bar(&app, "player", "merged"),
            "nil",
            "isTradeskill is nil in this client, so the craft merge never engages"
        );

        // 1.2 s in: 40% of the bar, which is the fill the player is watching.
        let fill: f64 = app
            .world()
            .non_send_resource::<UiScript>()
            .eval("__benilla_now = 101.2 Tick(bars[\"player\"]) return bars[\"player\"].value / bars[\"player\"].max")
            .unwrap();
        assert!(
            (fill - 0.4).abs() < 1e-9,
            "1.2 s into 3 s is 40%, got {fill}"
        );

        // Pushback: +500 ms, both halves off the one packet again.
        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .run("seen = {}")
            .unwrap();
        app.world_mut()
            .resource_mut::<crate::ui_cast::CastBarFeed>()
            .0
            .push(crate::ui_cast::CastBarEdge::Delayed { delay_ms: 500 });
        app.world_mut()
            .resource_mut::<CastEventFeed>()
            .push(ME, None, CastEdge::Delay, 0, 500);
        frame(&mut app, 101.2);
        assert_eq!(
            seen(&app),
            vec![
                "SPELLCAST_DELAYED@101.200".to_string(),
                "UNIT_SPELLCAST_DELAYED/player".to_string(),
            ],
            "pushback raises no UNIT_CASTEVENT — the wiki has no word for it"
        );
        assert_eq!(bar(&app, "player", "endTime"), "103500");
        assert_eq!(
            bar(&app, "player", "startTime"),
            "100000",
            "the start stays put; pfUI diffs endMs and would double-count otherwise"
        );
        assert_eq!(
            bar(&app, "player", "delay"),
            "0.5",
            "the +0.5 indicator beside the bar"
        );
        let fill: f64 = app
            .world()
            .non_send_resource::<UiScript>()
            .eval("Tick(bars[\"player\"]) return bars[\"player\"].value / bars[\"player\"].max")
            .unwrap();
        assert!(
            (fill - 0.342_857).abs() < 1e-5,
            "the same instant is now 34.3% of a longer bar, got {fill}"
        );

        // The GO at the stretched end.
        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .run("seen = {}")
            .unwrap();
        app.world_mut()
            .resource_mut::<crate::ui_cast::CastBarFeed>()
            .0
            .push(crate::ui_cast::CastBarEdge::Stop);
        app.world_mut().resource_mut::<CastEventFeed>().push(
            ME,
            Some(MOB),
            CastEdge::Cast,
            FROSTBOLT,
            0,
        );
        frame(&mut app, 103.5);
        assert_eq!(
            seen(&app),
            vec![
                "SPELLCAST_STOP@103.500".to_string(),
                "UNIT_CASTEVENT/CAST".to_string(),
                "UNIT_SPELLCAST_SUCCEEDED/player".to_string(),
                "UNIT_SPELLCAST_STOP/player".to_string(),
            ],
            "SUCCEEDED then STOP, the same frame the stock bar stops"
        );
        assert_eq!(
            bar(&app, "player", "endTime"),
            "nil",
            "the bar is cleared, not left running"
        );
        assert_eq!(
            bar(&app, "player", "failcolor"),
            "nil",
            "a completed cast fades at its own fill; the red flash is for a failure"
        );
        assert!(
            app.world().resource::<CastWindows>().0.is_empty(),
            "and the window the bar reads is gone with it"
        );
    }

    /// **The ordering that the red flash depends on.** pfUI shows a cancelled cast by flashing the
    /// bar full red (`ClearBar(cb, failed)`, `:33-37`), and that branch is guarded by
    /// `wasActive = cb.endTime ~= nil` read at `:25`. So a plain `STOP` arriving *first* nils
    /// `endTime` and the failing event that follows finds `wasActive` false and paints nothing —
    /// the player's cast dies with no indication. Failing word first, `STOP` behind it.
    ///
    /// Both have to fire: pfUI's *nameplate* module registers `UNIT_SPELLCAST_STOP` and not the
    /// failing pair at all (`modules/nameplates.lua:506-507`), and that is where it clears
    /// `castState[guid]`.
    #[test]
    fn an_interrupt_flashes_the_bar_red_and_the_stop_behind_it_leaves_the_flash_alone() {
        let mut app = castbar_app(100.0);
        app.world_mut().resource_mut::<CastEventFeed>().push(
            ME,
            None,
            CastEdge::Start { window: true },
            FROSTBOLT,
            3_000,
        );
        frame(&mut app, 100.0);
        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .run("seen = {}")
            .unwrap();
        app.world_mut().resource_mut::<CastEventFeed>().push(
            ME,
            None,
            CastEdge::Fail,
            FROSTBOLT,
            0,
        );
        frame(&mut app, 101.0);
        assert_eq!(
            seen(&app),
            vec![
                "UNIT_CASTEVENT/FAIL".to_string(),
                "UNIT_SPELLCAST_INTERRUPTED/player".to_string(),
                "UNIT_SPELLCAST_STOP/player".to_string(),
            ],
            "the failing word first — reversed, the flash below never paints"
        );
        assert_eq!(
            bar(&app, "player", "failcolor"),
            "1",
            "the cancelled-cast indicator; nil here means the player saw nothing go wrong"
        );
        assert_eq!(bar(&app, "player", "endTime"), "nil");
        assert_eq!(
            bar(&app, "player", "value"),
            "1",
            "flashed full, then fading — `SetMinMaxValues(0, 1)`, `SetValue(1)`"
        );
    }

    /// **The headline fix.** Before this, a mob that began casting while *already* targeted drew
    /// no bar at all: `modules/castbar.lua`'s only other way in is its `PLAYER_TARGET_CHANGED`
    /// re-poll (`:343`), which had already run. So the bar appeared only if you retargeted the mob
    /// mid-cast — and the test reads both halves, to show the event is what added the missing one.
    #[test]
    fn a_mob_that_starts_casting_while_already_targeted_now_draws_its_bar() {
        let mut app = castbar_app(100.0);
        // The retarget path, which already worked: a window, then the re-poll.
        app.world_mut().resource_mut::<CastEventFeed>().push(
            MOB,
            None,
            CastEdge::Start { window: true },
            FROSTBOLT,
            3_000,
        );
        frame(&mut app, 100.0);
        assert_eq!(bar(&app, "target", "endTime"), "103000");

        // Now the case that did not: clear the bar as a detarget would, and start a *fresh* cast
        // with no target change behind it.
        let mut app = castbar_app(100.0);
        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .run("ClearBar(bars[\"target\"]) seen = {}")
            .unwrap();
        assert_eq!(bar(&app, "target", "endTime"), "nil");
        app.world_mut().resource_mut::<CastEventFeed>().push(
            MOB,
            None,
            CastEdge::Start { window: true },
            FROSTBOLT,
            3_000,
        );
        frame(&mut app, 100.0);
        assert_eq!(
            seen(&app),
            vec![
                "UNIT_CASTEVENT/START".to_string(),
                "UNIT_SPELLCAST_START/target".to_string(),
            ],
            "arg1 is the target token, not the caster's GUID"
        );
        assert_eq!(
            bar(&app, "target", "endTime"),
            "103000",
            "the target bar stamped with no PLAYER_TARGET_CHANGED anywhere"
        );
        assert_eq!(
            bar(&app, "player", "endTime"),
            "nil",
            "and the player's bar did not: the mob is not the player"
        );
    }

    /// pfUI's nameplate module, transcribed: it registers only the four cast events
    /// (`modules/nameplates.lua:504-507`), guards each on `strfind(arg1, "^nameplate")`, and polls
    /// `C_Spell` inside the handler for the timing the event does not carry (`:81-99`,
    /// `:646-671`). `UNIT_SPELLCAST_STOP` is its only way to clear a plate's bar, which is why the
    /// interrupt test above insists a `STOP` follows every failing word.
    #[test]
    fn a_nameplates_token_gets_the_cast_pair_its_module_registers_and_the_stop_that_clears_it() {
        use benilla_ui::script::UnitState;

        let mut app = castbar_app(100.0);
        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .set_unit(
                "nameplate1",
                Some(UnitState {
                    exists: true,
                    has_object: true,
                    guid: MOB,
                    name: Some("Kobold Geomancer".into()),
                    ..Default::default()
                }),
            );
        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .run(
                r#"
                -- `:81-99` PollCastInfo, `:68-75` the per-GUID cache, `:646-671` the two arms.
                castState = {}
                function PollCastInfo(unit)
                  if not unit then return nil end
                  local name, _, texture, startMs, endMs, _, _, _, spellID = C_Spell.UnitCastingInfo(unit)
                  local isChannel
                  if not name then
                    name, _, texture, startMs, endMs, _, _, spellID = C_Spell.UnitChannelInfo(unit)
                    isChannel = true
                  end
                  if not name or not startMs or not endMs then return nil end
                  return { spellName = name, spellID = spellID, icon = texture,
                           startTime = startMs / 1000, endTime = endMs / 1000,
                           duration = (endMs - startMs) / 1000, isChannel = isChannel }
                end
                plates = CreateFrame("Frame")
                plates:RegisterEvent("UNIT_SPELLCAST_START")
                plates:RegisterEvent("UNIT_SPELLCAST_CHANNEL_START")
                plates:RegisterEvent("UNIT_SPELLCAST_STOP")
                plates:RegisterEvent("UNIT_SPELLCAST_CHANNEL_STOP")
                plates:SetScript("OnEvent", function()
                  if event == "UNIT_SPELLCAST_START" or event == "UNIT_SPELLCAST_CHANNEL_START" then
                    if arg1 and strfind(arg1, "^nameplate") then
                      local guid = UnitGUID(arg1)
                      if guid then castState[guid] = PollCastInfo(arg1) end
                    end
                  elseif event == "UNIT_SPELLCAST_STOP" or event == "UNIT_SPELLCAST_CHANNEL_STOP" then
                    if arg1 and strfind(arg1, "^nameplate") then
                      local guid = UnitGUID(arg1)
                      if guid then castState[guid] = nil end
                    end
                  end
                end)
                function PlateCast()
                  local info = castState[UnitGUID("nameplate1")]
                  if not info then return "no bar" end
                  return info.spellName .. " " .. info.duration
                end
                "#,
            )
            .unwrap();
        app.world_mut().resource_mut::<CastEventFeed>().push(
            MOB,
            None,
            CastEdge::Start { window: true },
            FROSTBOLT,
            3_000,
        );
        frame(&mut app, 100.0);
        assert_eq!(
            seen(&app)
                .into_iter()
                .filter(|e| e.starts_with("UNIT_SPELLCAST"))
                .collect::<Vec<_>>(),
            vec![
                "UNIT_SPELLCAST_START/nameplate1".to_string(),
                "UNIT_SPELLCAST_START/target".to_string(),
            ],
            "one cast, two live tokens, two fires — the plate and the target bar both need theirs"
        );
        assert_eq!(
            app.world()
                .non_send_resource::<UiScript>()
                .eval::<String>("return PlateCast()")
                .unwrap(),
            "Frostbolt 3",
            "the handler's own C_Spell poll found the window the same event opened"
        );

        // An interrupt: the plate module hears only the STOP, and that has to be enough.
        app.world_mut().resource_mut::<CastEventFeed>().push(
            MOB,
            None,
            CastEdge::Fail,
            FROSTBOLT,
            0,
        );
        frame(&mut app, 101.0);
        assert_eq!(
            app.world()
                .non_send_resource::<UiScript>()
                .eval::<String>("return PlateCast()")
                .unwrap(),
            "no bar",
            "without the STOP behind the INTERRUPTED, the plate's bar would run to 103.0 — a bar \
             counting down to a moment that already passed"
        );
    }

    /// A spell the stock bar suppresses must raise no token `START` either, and that is the same
    /// `opens_cast_bar` verdict riding on the edge — one body, so the two bars cannot disagree
    /// about which spells have a bar. Auto Shot's `SMSG_SPELL_START` arrives mid-Frostbolt here,
    /// which is also the case that must not reap the bar already up.
    #[test]
    fn a_start_the_stock_bar_suppresses_raises_no_token_start_and_reaps_no_bar() {
        let mut app = castbar_app(100.0);
        app.world_mut().resource_mut::<CastEventFeed>().push(
            ME,
            None,
            CastEdge::Start { window: true },
            FROSTBOLT,
            3_000,
        );
        frame(&mut app, 100.0);
        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .run("seen = {}")
            .unwrap();
        // The producer's own gate: `opens_cast_bar` is false for Auto Shot's instant row, so
        // `window` rides false — the identical call `spell_start` makes for the stock bar.
        app.world_mut().resource_mut::<CastEventFeed>().push(
            ME,
            None,
            CastEdge::Start { window: false },
            AUTO_SHOT,
            500,
        );
        frame(&mut app, 101.0);
        assert_eq!(
            seen(&app),
            vec!["UNIT_CASTEVENT/START".to_string()],
            "UNIT_CASTEVENT still reports it — arg5 is the wire's cast time, not a bar's length — \
             but no UNIT_SPELLCAST_START, because no bar opened"
        );
        assert_eq!(
            bar(&app, "player", "label"),
            "Frostbolt [Rank 1]",
            "and the Frostbolt bar it arrived under is untouched"
        );
        assert_eq!(bar(&app, "player", "endTime"), "103000");
    }

    /// A failing `SMSG_CAST_RESULT` is the server killing our own cast — a deselect mid-cast
    /// reaches us this way (vmangos `HandleSetSelectionOpcode` → `Spell::cancel` →
    /// `SendCastResult(INTERRUPTED)`) and nothing else follows. Before this edge existed the
    /// window stayed open to its original end, which is precisely a bar that starts and never
    /// ends. It raises `UNIT_SPELLCAST_FAILED` — the stock bar's own word for this packet — and
    /// deliberately no `UNIT_CASTEVENT`.
    #[test]
    fn a_failing_cast_result_ends_the_window_rather_than_leaving_the_bar_to_run_out() {
        let mut app = castbar_app(100.0);
        app.world_mut().resource_mut::<CastEventFeed>().push(
            ME,
            None,
            CastEdge::Start { window: true },
            FROSTBOLT,
            3_000,
        );
        frame(&mut app, 100.0);
        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .run("seen = {}")
            .unwrap();
        app.world_mut().resource_mut::<CastEventFeed>().push(
            ME,
            None,
            CastEdge::ResultFail,
            FROSTBOLT,
            0,
        );
        frame(&mut app, 100.5);
        assert_eq!(
            seen(&app),
            vec![
                "UNIT_SPELLCAST_FAILED/player".to_string(),
                "UNIT_SPELLCAST_STOP/player".to_string(),
            ],
            "no UNIT_CASTEVENT word: the wiki's FAIL is sourced from SMSG_SPELL_FAILED_OTHER \
             alone, and doubling it would miscount"
        );
        assert!(app.world().resource::<CastWindows>().0.is_empty());
        assert_eq!(bar(&app, "player", "failcolor"), "1");

        // The server's `SMSG_SPELL_FAILED_OTHER` for the same cast lands a round trip later. The
        // window is already gone, so it folds nothing and must announce nothing — otherwise every
        // interrupted cast of our own would fire its terminal pair twice.
        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .run("seen = {}")
            .unwrap();
        app.world_mut().resource_mut::<CastEventFeed>().push(
            ME,
            None,
            CastEdge::Fail,
            FROSTBOLT,
            0,
        );
        frame(&mut app, 100.7);
        assert_eq!(
            seen(&app),
            vec!["UNIT_CASTEVENT/FAIL".to_string()],
            "the UNIT_CASTEVENT word is unconditional by its own contract; the token pair is not"
        );
    }

    /// A channel, through pfUI's channel arms: `CHANNEL_START` stamps a down-counting bar,
    /// `CHANNEL_UPDATE` re-times it (a *shortened* channel, so the indicator reads negative), and
    /// `CHANNEL_STOP` clears it — plainly, with no red flash, because `MSG_CHANNEL_UPDATE(0)` is
    /// how vmangos ends every channel and carries nothing to tell a finish from an interrupt.
    #[test]
    fn a_channel_drives_the_three_channel_arms_and_its_stop_is_reported_plainly() {
        let mut app = castbar_app(100.0);
        app.world_mut().resource_mut::<CastEventFeed>().push(
            ME,
            None,
            CastEdge::Channel,
            ARCANE_MISSILES,
            5_000,
        );
        frame(&mut app, 100.0);
        assert_eq!(
            seen(&app),
            vec![
                "UNIT_CASTEVENT/CHANNEL".to_string(),
                "UNIT_SPELLCAST_CHANNEL_START/player".to_string(),
            ]
        );
        assert_eq!(bar(&app, "player", "isChannel"), "true");
        assert_eq!(bar(&app, "player", "endTime"), "105000");

        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .run("seen = {}")
            .unwrap();
        // 3.5 s left, quoted from now: the channel has lost 0.5 s.
        app.world_mut().resource_mut::<CastEventFeed>().push(
            ME,
            None,
            CastEdge::ChannelUpdate,
            0,
            3_500,
        );
        frame(&mut app, 101.0);
        assert_eq!(
            seen(&app),
            vec!["UNIT_SPELLCAST_CHANNEL_UPDATE/player".to_string()]
        );
        assert_eq!(bar(&app, "player", "endTime"), "104500");
        assert_eq!(
            bar(&app, "player", "delay"),
            "0.5",
            "a positive magnitude; pfUI signs it `-` for a channel (`:308-309`)"
        );

        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .run("seen = {}")
            .unwrap();
        app.world_mut().resource_mut::<CastEventFeed>().push(
            ME,
            None,
            CastEdge::ChannelUpdate,
            0,
            0,
        );
        frame(&mut app, 102.0);
        assert_eq!(
            seen(&app),
            vec!["UNIT_SPELLCAST_CHANNEL_STOP/player".to_string()]
        );
        assert_eq!(bar(&app, "player", "endTime"), "nil");
        assert_eq!(
            bar(&app, "player", "failcolor"),
            "nil",
            "cleared plainly: nothing on this edge says whether the channel was interrupted"
        );
    }

    /// **Token loss mid-cast.** Retarget off a casting mob and onto another, and the first mob's
    /// cast still ends — but `"target"` no longer names it, so no event for that cast may reach
    /// the target bar. This is the payoff of resolving tokens per GUID at *fire* time rather than
    /// remembering which token a cast started under: the departing mob's `STOP` simply has no
    /// `"target"` to fire under, and the new target's bar, stamped by pfUI's own
    /// `PLAYER_TARGET_CHANGED` re-poll, is untouched by it.
    ///
    /// The re-poll is also why no event fires when a token is *acquired*: pfUI covers that case
    /// itself (`modules/castbar.lua:343`, `modules/nameplates.lua:602`), and a synthetic start on
    /// token acquisition would both duplicate it and be an event with no wire edge behind it.
    #[test]
    fn a_cast_that_loses_its_token_cannot_reach_the_bar_the_token_now_names() {
        use benilla_ui::script::UnitState;

        let mut app = castbar_app(100.0);
        const OTHER_MOB: u64 = 0x91;
        // Both mobs start casting; only the first is the target, so only its bar is stamped.
        app.world_mut().resource_mut::<CastEventFeed>().push(
            MOB,
            None,
            CastEdge::Start { window: true },
            FROSTBOLT,
            3_000,
        );
        app.world_mut().resource_mut::<CastEventFeed>().push(
            OTHER_MOB,
            None,
            CastEdge::Start { window: true },
            ARCANE_MISSILES,
            6_000,
        );
        frame(&mut app, 100.0);
        assert_eq!(bar(&app, "target", "label"), "Frostbolt [Rank 1]");

        // The retarget: `"target"` now names the second mob, and pfUI re-polls.
        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .set_unit(
                "target",
                Some(UnitState {
                    exists: true,
                    has_object: true,
                    guid: OTHER_MOB,
                    name: Some("Defias Magician".into()),
                    ..Default::default()
                }),
            );
        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .run("seen = {}")
            .unwrap();
        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .fire_event("PLAYER_TARGET_CHANGED", Vec::new());
        assert_eq!(
            bar(&app, "target", "label"),
            "Arcane Missiles [Rank 1]",
            "the re-poll found the new target's own cast — the retarget path, which already worked"
        );

        // The *first* mob's cast now ends. It must not touch the bar at all.
        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .run("seen = {}")
            .unwrap();
        app.world_mut().resource_mut::<CastEventFeed>().push(
            MOB,
            None,
            CastEdge::Cast,
            FROSTBOLT,
            0,
        );
        frame(&mut app, 101.0);
        assert_eq!(
            seen(&app),
            vec!["UNIT_CASTEVENT/CAST".to_string()],
            "UNIT_CASTEVENT is addressed by GUID and still reports it; no token event can, \
             because no token names that mob any more"
        );
        assert_eq!(
            bar(&app, "target", "label"),
            "Arcane Missiles [Rank 1]",
            "the new target's bar survives the old cast ending — the failure a cast bar must not \
             have, and the reason the fan-out resolves tokens at fire time"
        );
        assert_eq!(bar(&app, "target", "endTime"), "106000");
    }

    /// The two edges whose packet names no spell — `SMSG_SPELL_DELAYED` and `MSG_CHANNEL_UPDATE`
    /// carry a duration and nothing else — still have to name one in `arg3`/`arg4`, because that
    /// is the shape every other event in the family has. It comes off the window the edge is
    /// about, read before the fold so a channel's stop can still name what stopped.
    #[test]
    fn the_spell_less_edges_name_their_spell_from_the_window_they_are_about() {
        let mut app = castbar_app(100.0);
        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .run(
                r#"
                named = {}
                namer = CreateFrame("Frame")
                namer:RegisterEvent("UNIT_SPELLCAST_DELAYED")
                namer:RegisterEvent("UNIT_SPELLCAST_CHANNEL_STOP")
                namer:SetScript("OnEvent", function()
                  table.insert(named, event .. " " .. tostring(arg3) .. " " .. tostring(arg4))
                end)
                "#,
            )
            .unwrap();
        app.world_mut().resource_mut::<CastEventFeed>().push(
            ME,
            None,
            CastEdge::Start { window: true },
            FROSTBOLT,
            3_000,
        );
        app.world_mut()
            .resource_mut::<CastEventFeed>()
            .push(ME, None, CastEdge::Delay, 0, 500);
        frame(&mut app, 100.0);
        // Then a channel, and its stop.
        app.world_mut().resource_mut::<CastEventFeed>().push(
            ME,
            None,
            CastEdge::Channel,
            ARCANE_MISSILES,
            5_000,
        );
        app.world_mut().resource_mut::<CastEventFeed>().push(
            ME,
            None,
            CastEdge::ChannelUpdate,
            0,
            0,
        );
        frame(&mut app, 101.0);
        assert_eq!(
            app.world()
                .non_send_resource::<UiScript>()
                .eval::<Vec<String>>("return named")
                .unwrap(),
            vec![
                "UNIT_SPELLCAST_DELAYED 116 Frostbolt".to_string(),
                "UNIT_SPELLCAST_CHANNEL_STOP 5143 Arcane Missiles".to_string(),
            ],
            "0 in the row, the window's spell in the event"
        );
    }

    // ─── nampower v2's AURA_CAST_ON_SELF / AURA_CAST_ON_OTHER ────────────────────────────────

    /// pfUI's own handler head, transcribed from `pfUI/libs/libdebuff.lua:1104-1113` and
    /// `pfUI/modules/innervatecall.lua:58-67` — the two live consumers of this event in this
    /// install, both of which read it positionally.
    ///
    /// **This is the point of the test.** A positional shape got backwards here fails in silence:
    /// the handler binds `arg2` to `casterGuid` whatever `arg2` happens to be, and five earlier
    /// tasks shipped exactly that bug (`GetAuraSlots`, `UnitAuraBySlot`, a numeric-string
    /// coercion, `C_Map.GetMapOverlays`). So the assertion reads the consumer's own `local`
    /// bindings back out, not a list of nine values in the order this file happens to push them.
    const PFUI_AURA_CAST: &str = r#"
seen = {}
local f = CreateFrame("Frame")
f:RegisterEvent("AURA_CAST_ON_SELF")
f:RegisterEvent("AURA_CAST_ON_OTHER")
f:SetScript("OnEvent", function()
  -- libdebuff.lua:1105-1113, verbatim
  local spellId = arg1
  local casterGuid = arg2
  local targetGuid = arg3
  local effect = arg4
  local effectAuraName = arg5
  local effectAmplitude = arg6
  local effectMiscValue = arg7
  local durationMs = arg8
  local auraCapStatus = arg9

  if not spellId then return end
  if not targetGuid or targetGuid == "" or targetGuid == "0x0000000000000000" then return end

  -- libdebuff.lua:1142-1145: this is what a debuff timer is drawn from.
  local duration = durationMs and (durationMs / 1000) or 0
  -- libdebuff.lua:1143: unguarded, so GetPlayerGuid must exist.
  local myGuid = GetPlayerGuid()
  local isOurs = (myGuid and casterGuid == myGuid)
  -- innervatecall.lua:66: likewise unguarded.
  local fromMe = IsPlayerGuid(casterGuid)

  table.insert(seen, string.format(
    "%s|%d|%s|%s|%d|%d|%d|%d|%.1f|%d|%s|%s",
    event, spellId, casterGuid, targetGuid, effect, effectAuraName, effectAmplitude,
    effectMiscValue, duration, auraCapStatus, tostring(isOurs), tostring(fromMe)))
end)
"#;

    /// Corruption rank 1: one `APPLY_AURA` effect, `PERIODIC_DAMAGE`, ticking every 3 s for 18 s.
    const CORRUPTION: u32 = 172;
    /// Faerie Fire: the multi-aura-effect case libdebuff's own dedupe comment names.
    const FAERIE_FIRE: u32 = 770;
    /// Rupture: a `SpellDuration.dbc` row that scales, where this client reports no duration.
    const RUPTURE: u32 = 1943;
    /// Blizzard: a ground-targeted AoE whose `SMSG_SPELL_GO` names no hit at all.
    const BLIZZARD: u32 = 10;
    /// The 18 s fixed row, and the 8 s + 2 s-per-point scaling row.
    const DUR_FIXED: u32 = 18;
    const DUR_SCALING: u32 = 86;

    /// `SPELL_EFFECT_APPLY_AURA`, `Spell.dbc` `Effect[i]` 6.
    const EFFECT_APPLY_AURA: u32 = 6;
    /// `SPELL_EFFECT_PERSISTENT_AREA_AURA`, 27.
    const EFFECT_PERSISTENT_AREA_AURA: u32 = 27;

    fn aura_cast_spells() -> crate::ui_action::Spells {
        use benilla_formats::{SpellDisplay, SpellDuration};
        let mut spells = crate::ui_action::Spells::empty_for_tests();
        spells.catalog = benilla_formats::SpellCatalog::from_displays(
            [
                (
                    CORRUPTION,
                    SpellDisplay {
                        name: "Corruption".into(),
                        effects: [EFFECT_APPLY_AURA, 0, 0],
                        // 3 is `SPELL_AURA_PERIODIC_DAMAGE`.
                        effect_apply_aura: [3, 0, 0],
                        effect_amplitude: [3_000, 0, 0],
                        effect_misc_value: [0, 0, 0],
                        duration_index: DUR_FIXED,
                        ..Default::default()
                    },
                ),
                (
                    FAERIE_FIRE,
                    SpellDisplay {
                        name: "Faerie Fire".into(),
                        // Two aura effects and one that is not: 22 `MOD_RESISTANCE` with a
                        // negative misc value, 108 `MOD_MELEE_HASTE`, and a plain damage leg.
                        effects: [EFFECT_APPLY_AURA, EFFECT_APPLY_AURA, 2],
                        effect_apply_aura: [22, 108, 0],
                        effect_amplitude: [0, 0, 0],
                        effect_misc_value: [-175, 1, 0],
                        duration_index: DUR_FIXED,
                        ..Default::default()
                    },
                ),
                (
                    RUPTURE,
                    SpellDisplay {
                        name: "Rupture".into(),
                        effects: [EFFECT_APPLY_AURA, 0, 0],
                        effect_apply_aura: [3, 0, 0],
                        duration_index: DUR_SCALING,
                        ..Default::default()
                    },
                ),
                (
                    BLIZZARD,
                    SpellDisplay {
                        name: "Blizzard".into(),
                        effects: [EFFECT_PERSISTENT_AREA_AURA, 0, 0],
                        effect_apply_aura: [53, 0, 0],
                        duration_index: DUR_FIXED,
                        ..Default::default()
                    },
                ),
                (
                    FROSTBOLT,
                    SpellDisplay {
                        name: "Frostbolt".into(),
                        // A pure-damage leg plus a slow: real Frostbolt does apply an aura, so
                        // this row is deliberately the damage-only shape the test needs.
                        effects: [2, 0, 0],
                        effect_apply_aura: [0, 0, 0],
                        ..Default::default()
                    },
                ),
            ]
            .into_iter()
            .collect(),
        );
        spells.durations = benilla_formats::SpellDurationCatalog::from_rows([
            (
                DUR_FIXED,
                SpellDuration {
                    base_ms: 18_000,
                    per_level_ms: 0,
                    max_ms: 18_000,
                },
            ),
            (
                DUR_SCALING,
                SpellDuration {
                    base_ms: 8_000,
                    per_level_ms: 2_000,
                    max_ms: 16_000,
                },
            ),
        ]);
        spells
    }

    /// An app with the drain, the spy and the switch already on, as pfUI leaves it at login.
    fn aura_cast_app(enabled: bool) -> App {
        let mut app = App::new();
        app.init_resource::<CastEventFeed>()
            .init_resource::<CastWindows>()
            .init_resource::<AuraCastFeed>()
            .init_resource::<NpCastGates>()
            .init_resource::<crate::net::SelfGuid>();
        app.world_mut().resource_mut::<AuraCastFeed>().enabled = enabled;
        let mut script = UiScript::new().unwrap();
        script.set_unit(
            "player",
            Some(benilla_ui::script::UnitState {
                exists: true,
                guid: ME,
                ..Default::default()
            }),
        );
        script.run(PFUI_AURA_CAST).unwrap();
        app.insert_non_send_resource(script);
        app
    }

    /// Queue one `SMSG_SPELL_GO` the way `spell/net.rs`'s `on_spell_go` does, with a fixed
    /// aura-cap answer, then run the real drain and read the spy back.
    fn go(app: &mut App, caster: u64, hits: &[u64], spell_id: u32, cap: i64) -> Vec<String> {
        let spells = aura_cast_spells();
        app.world_mut()
            .resource_mut::<AuraCastFeed>()
            .push_spell_go(caster, hits, spell_id, Some(ME), Some(&spells), |_| cap);
        app.world_mut().run_system_once(drain_cast_edges).unwrap();
        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .eval::<Vec<String>>("local s = seen seen = {} return s")
            .unwrap()
    }

    #[test]
    fn an_aura_cast_lands_the_nine_arguments_where_libdebuffs_own_destructure_reads_them() {
        let mut app = aura_cast_app(true);
        // Our Corruption on a mob: ON_OTHER, our GUID as the caster, the mob as the target.
        assert_eq!(
            go(&mut app, ME, &[MOB], CORRUPTION, 0),
            vec![format!(
                "AURA_CAST_ON_OTHER|172|{me}|{mob}|6|3|3000|0|18.0|0|true|true",
                me = benilla_ui::script::guid_token(ME),
                mob = benilla_ui::script::guid_token(MOB),
            )],
            "arg1 spellId, arg2 caster, arg3 target, arg4 Effect, arg5 EffectApplyAuraName, \
             arg6 EffectAmplitude, arg7 EffectMiscValue, arg8 durationMs, arg9 auraCapStatus"
        );
    }

    /// The pair's split is by **target**: innervatecall announces a self-innervate off ON_SELF and
    /// an innervate on a party member off ON_OTHER, and checks the caster itself either way.
    #[test]
    fn the_self_other_split_is_by_target_and_not_by_caster() {
        let mut app = aura_cast_app(true);
        let me = benilla_ui::script::guid_token(ME);
        let mob = benilla_ui::script::guid_token(MOB);
        // Our own cast landing on us.
        assert!(go(&mut app, ME, &[ME], CORRUPTION, 0)[0]
            .starts_with(&format!("AURA_CAST_ON_SELF|172|{me}|{me}|")));
        // Somebody else's cast landing on us: still ON_SELF, and `IsPlayerGuid(casterGuid)` is
        // what tells innervatecall it was not theirs to announce.
        let theirs = go(&mut app, MOB, &[ME], CORRUPTION, 0);
        assert!(theirs[0].starts_with(&format!("AURA_CAST_ON_SELF|172|{mob}|{me}|")));
        assert!(
            theirs[0].ends_with("|false|false"),
            "isOurs and IsPlayerGuid(casterGuid) both false: {}",
            theirs[0]
        );
        // Our cast landing on someone else.
        assert!(go(&mut app, ME, &[MOB], CORRUPTION, 0)[0]
            .starts_with(&format!("AURA_CAST_ON_OTHER|172|{me}|{mob}|")));
    }

    /// Upstream: "Each event fires once per qualifying spell effect per target." Faerie Fire's two
    /// aura effects on two hits are four events, and pfUI's 100 ms dedupe exists because of it.
    #[test]
    fn one_aura_cast_fires_per_hit_target_per_aura_applying_effect() {
        let mut app = aura_cast_app(true);
        let seen = go(&mut app, ME, &[MOB, MOB2], FAERIE_FIRE, 0);
        let mob = benilla_ui::script::guid_token(MOB);
        let mob2 = benilla_ui::script::guid_token(MOB2);
        let me = benilla_ui::script::guid_token(ME);
        assert_eq!(
            seen,
            vec![
                format!("AURA_CAST_ON_OTHER|770|{me}|{mob}|6|22|0|-175|18.0|0|true|true"),
                format!("AURA_CAST_ON_OTHER|770|{me}|{mob}|6|108|0|1|18.0|0|true|true"),
                format!("AURA_CAST_ON_OTHER|770|{me}|{mob2}|6|22|0|-175|18.0|0|true|true"),
                format!("AURA_CAST_ON_OTHER|770|{me}|{mob2}|6|108|0|1|18.0|0|true|true"),
            ],
            "target-major, then effect index; the non-aura third effect raises nothing"
        );
    }

    #[test]
    fn a_spell_with_no_aura_applying_effect_raises_nothing() {
        let mut app = aura_cast_app(true);
        assert!(
            go(&mut app, ME, &[MOB], FROSTBOLT, 0).is_empty(),
            "`EffectApplyAuraName == 0` on every leg: there is no aura to report"
        );
    }

    /// A ground-targeted AoE's GO carries no hit list, and the caster is not its target. Reporting
    /// one would tell a debuff tracker that Blizzard's area aura had landed on the player.
    #[test]
    fn a_ground_targeted_aoe_with_no_hits_reports_no_aura_on_its_caster() {
        let mut app = aura_cast_app(true);
        assert!(go(&mut app, ME, &[], BLIZZARD, 0).is_empty());
        assert!(
            go(&mut app, ME, &[0], BLIZZARD, 0).is_empty(),
            "a 0 guid in the hit list names nothing either"
        );
    }

    /// The switch is nampower's own, documented `default 0`, and pfUI writes it at
    /// `PLAYER_LOGIN`. Off, nothing is queued at all — the packet path pays one bool test.
    #[test]
    fn the_event_class_stays_silent_until_its_cvar_turns_it_on() {
        let mut app = aura_cast_app(false);
        assert!(go(&mut app, ME, &[MOB], CORRUPTION, 0).is_empty());
        assert!(
            app.world().resource::<AuraCastFeed>().rows.is_empty(),
            "off is not 'queue and drop': the catalogue is never walked"
        );
        app.world_mut().resource_mut::<AuraCastFeed>().enabled = true;
        assert_eq!(go(&mut app, ME, &[MOB], CORRUPTION, 0).len(), 1);
    }

    /// `arg8` is the number a debuff bar counts down from, so a row this client cannot resolve
    /// answers 0 — which is the consumer's own "absent" path — rather than a plausible wrong one.
    #[test]
    fn the_reported_duration_is_the_fixed_dbc_row_and_zero_where_the_row_scales() {
        use benilla_formats::SpellDuration;
        let row = |base_ms, per_level_ms, max_ms| SpellDuration {
            base_ms,
            per_level_ms,
            max_ms,
        };
        assert_eq!(aura_duration_ms(Some(&row(18_000, 0, 18_000))), 18_000);
        assert_eq!(
            aura_duration_ms(Some(&row(8_000, 2_000, 16_000))),
            0,
            "a combo-point or level-scaled row: 8 s would be a wrong timer on a 5-point Rupture"
        );
        assert_eq!(
            aura_duration_ms(Some(&row(-1, 0, -1))),
            0,
            "the permanent sentinel has no moment to count to"
        );
        assert_eq!(aura_duration_ms(None), 0, "no SpellDuration.dbc row at all");

        // End to end, through the event: Rupture's scaling row reports 0 and Corruption's 18 s.
        let mut app = aura_cast_app(true);
        assert!(go(&mut app, ME, &[MOB], RUPTURE, 0)[0].contains("|0.0|"));
        assert!(go(&mut app, ME, &[MOB], CORRUPTION, 0)[0].contains("|18.0|"));
    }

    /// `arg9` is nampower's own bitfield, 1 buff half full, 2 debuff half full.
    #[test]
    fn the_aura_cap_status_reads_the_descriptors_two_halves_as_a_bitfield() {
        use benilla_protocol::messages::UnitAuraSlot;
        let slot = |slot| UnitAuraSlot {
            slot,
            spell_id: 1,
            flags: 0,
            level: 60,
            stacks: 1,
        };
        assert_eq!(aura_cap_status(std::iter::empty()), 0);
        assert_eq!(aura_cap_status((0..31).map(slot)), 0, "31 of 32 buffs");
        assert_eq!(
            aura_cap_status((0..32).map(slot)),
            1,
            "the buff half is full"
        );
        assert_eq!(
            aura_cap_status((32..48).map(slot)),
            2,
            "all sixteen debuff slots"
        );
        assert_eq!(aura_cap_status((0..48).map(slot)), 3, "both halves");

        // Through the event, where it is `arg9`.
        let mut app = aura_cast_app(true);
        assert!(go(&mut app, ME, &[MOB], CORRUPTION, 3)[0].ends_with("|18.0|3|true|true"));
    }

    /// No `Spell.dbc` (a headless run, a failed load): no events. The effect columns are the only
    /// thing that says *which* effects apply an aura, and zeroes there would claim one for a
    /// pure-damage spell.
    #[test]
    fn without_the_spell_catalogue_no_aura_cast_is_invented() {
        let mut app = aura_cast_app(true);
        app.world_mut()
            .resource_mut::<AuraCastFeed>()
            .push_spell_go(ME, &[MOB], CORRUPTION, Some(ME), None, |_| 0);
        app.world_mut().run_system_once(drain_cast_edges).unwrap();
        assert!(app
            .world_mut()
            .non_send_resource_mut::<UiScript>()
            .eval::<Vec<String>>("return seen")
            .unwrap()
            .is_empty());
    }

    // ── nampower's own cast-edge family ───────────────────────────────────────────────────────
    //
    // Same discipline as the aura-cast block above: the assertion reads **pfUI's own `local`
    // bindings** back out, not a list of values in the order this file happens to push them. A
    // positional shape got backwards here fails in silence — the handler binds `arg3` to
    // `casterGuid` whatever `arg3` happens to be — and the START/GO pair is where that would be
    // most expensive, because pfUI's swing timer resets off one and its debuff bookkeeping gates
    // on the other's two counts.

    /// `pfUI/libs/libdebuff.lua:909-945`, the START and GO arms transcribed, with its own comment
    /// about `arg6`/`arg7` kept because it states the rule the `channel_ms` column exists for.
    const PFUI_NP_CAST: &str = r#"
seen = {}
local f = CreateFrame("Frame")
for _, e in ipairs({"SPELL_START_SELF", "SPELL_START_OTHER", "SPELL_GO_SELF", "SPELL_GO_OTHER",
                    "SPELL_FAILED_SELF", "SPELL_FAILED_OTHER", "SPELL_DELAYED_SELF",
                    "SPELL_CHANNEL_START", "SPELL_CHANNEL_UPDATE"}) do
  f:RegisterEvent(e)
end
f:SetScript("OnEvent", function()
  if event == "SPELL_START_SELF" or event == "SPELL_START_OTHER" then
    local spellId = arg2
    local casterGuid = arg3
    -- arg6=castTime (ms), arg7=channel duration (ms). Prefer arg6 when set.
    local castTime = (arg6 and arg6 > 0) and arg6 or arg7
    if not casterGuid or not spellId then return end
    table.insert(seen, event .. "|item=" .. arg1 .. "|spell=" .. spellId
      .. "|caster=" .. casterGuid .. "|target=" .. arg4 .. "|flags=" .. arg5
      .. "|cast=" .. castTime .. "|type=" .. arg8)
  elseif event == "SPELL_GO_SELF" or event == "SPELL_GO_OTHER" then
    local itemId = arg1
    local spellId = arg2
    local casterGuid = arg3
    local targetGuid = arg4
    local numHit = arg6 or 0
    local numMissed = arg7 or 0
    table.insert(seen, event .. "|item=" .. itemId .. "|spell=" .. spellId
      .. "|caster=" .. casterGuid .. "|target=" .. targetGuid
      .. "|hit=" .. numHit .. "|missed=" .. numMissed)
  elseif event == "SPELL_FAILED_SELF" then
    table.insert(seen, event .. "|spell=" .. arg1 .. "|result=" .. arg2 .. "|byServer=" .. arg3)
  elseif event == "SPELL_FAILED_OTHER" then
    table.insert(seen, event .. "|caster=" .. arg1 .. "|spell=" .. arg2)
  elseif event == "SPELL_DELAYED_SELF" then
    table.insert(seen, event .. "|caster=" .. arg1 .. "|delay=" .. arg2)
  else
    table.insert(seen, event .. "|spell=" .. arg1 .. "|target=" .. arg2 .. "|ms=" .. arg3)
  end
end)
"#;

    /// An app with the drain, the spy, and both switches on as every addon that wants them leaves
    /// them at login.
    fn np_cast_app(start: bool, go: bool) -> App {
        let mut app = App::new();
        app.init_resource::<CastEventFeed>()
            .init_resource::<CastWindows>()
            .init_resource::<AuraCastFeed>()
            .init_resource::<NpCastGates>()
            .init_resource::<crate::net::SelfGuid>();
        app.world_mut().resource_mut::<NpCastGates>().start = start;
        app.world_mut().resource_mut::<NpCastGates>().go = go;
        app.world_mut().resource_mut::<crate::net::SelfGuid>().0 = Some(ME);
        let script = UiScript::new().unwrap();
        script.run(PFUI_NP_CAST).unwrap();
        app.insert_non_send_resource(script);
        app
    }

    fn np_seen(app: &App) -> Vec<String> {
        app.world()
            .non_send_resource::<UiScript>()
            .eval("return seen")
            .unwrap()
    }

    /// The START pair: every column in its documented place, the `_SELF`/`_OTHER` split by
    /// **caster**, and a channel's length in `arg7` where `arg6` is the cast time — which is the
    /// one pair pfUI's own reader picks between.
    #[test]
    fn the_start_pair_carries_every_column_and_splits_by_caster() {
        let mut app = np_cast_app(true, true);
        {
            let mut feed = app.world_mut().resource_mut::<CastEventFeed>();
            feed.push_detailed(
                ME,
                Some(0x63),
                CastEdge::Start { window: true },
                133,
                3_000,
                NpCastColumns {
                    item_id: 13_444,
                    cast_flags: 0x2,
                    spell_type: 0,
                    channel_ms: 0,
                    ..Default::default()
                },
            );
            // A channel: the wire's cast time is 0, which is why the row is queued at all and
            // why `arg7` is what the consumer falls back to.
            feed.push_detailed(
                0x63,
                Some(ME),
                CastEdge::Start { window: true },
                5_143,
                0,
                NpCastColumns {
                    spell_type: 1,
                    channel_ms: 8_000,
                    ..Default::default()
                },
            );
        }
        app.world_mut().run_system_once(drain_cast_edges).unwrap();
        assert_eq!(
            np_seen(&app),
            vec![
                format!(
                    "SPELL_START_SELF|item=13444|spell=133|caster={}|target={}|flags=2|cast=3000\
                     |type=0",
                    tok(ME),
                    tok(0x63)
                ),
                format!(
                    "SPELL_START_OTHER|item=0|spell=5143|caster={}|target={}|flags=0|cast=8000\
                     |type=1",
                    tok(0x63),
                    tok(ME)
                ),
            ],
            "the player's cast is SELF and the mob's is OTHER, and the channel's length reaches \
             the consumer through arg7 because arg6 is not a real cast time"
        );
    }

    /// The GO pair's two counts, which gate pfUI's whole debuff bookkeeping
    /// (`if numMissed > 0 or numHit == 0 then return end`).
    #[test]
    fn the_go_pair_reports_the_hit_and_miss_counts() {
        let mut app = np_cast_app(true, true);
        app.world_mut()
            .resource_mut::<CastEventFeed>()
            .push_detailed(
                ME,
                Some(0x63),
                CastEdge::Cast,
                133,
                0,
                NpCastColumns {
                    cast_flags: 0x100,
                    num_hit: 3,
                    num_missed: 1,
                    ..Default::default()
                },
            );
        app.world_mut().run_system_once(drain_cast_edges).unwrap();
        assert_eq!(
            np_seen(&app),
            vec![format!(
                "SPELL_GO_SELF|item=0|spell=133|caster={}|target={}|hit=3|missed=1",
                tok(ME),
                tok(0x63)
            )]
        );
    }

    /// The five ungated events: both failure shapes, pushback, and the channel pair whose spell
    /// id comes from the live window because `MSG_CHANNEL_UPDATE` carries nothing but a duration.
    #[test]
    fn the_failure_pushback_and_channel_events_carry_their_own_shapes() {
        let mut app = np_cast_app(false, false);
        {
            let mut feed = app.world_mut().resource_mut::<CastEventFeed>();
            feed.push(ME, None, CastEdge::Channel, 5_143, 8_000);
            feed.push(0x63, None, CastEdge::Fail, 116, 0);
            feed.push(ME, None, CastEdge::Delay, 0, 500);
            feed.push_detailed(
                ME,
                None,
                CastEdge::ResultFail,
                133,
                0,
                NpCastColumns {
                    spell_result: 0x23,
                    ..Default::default()
                },
            );
        }
        app.world_mut().run_system_once(drain_cast_edges).unwrap();
        assert_eq!(
            np_seen(&app),
            vec![
                format!("SPELL_CHANNEL_START|spell=5143|target={}|ms=8000", tok(0)),
                format!("SPELL_FAILED_OTHER|caster={}|spell=116", tok(0x63)),
                format!("SPELL_DELAYED_SELF|caster={}|delay=500", tok(ME)),
                "SPELL_FAILED_SELF|spell=133|result=35|byServer=1".to_string(),
            ],
            "packet order; the result byte is the server's own SpellCastResult (0x23 = 35), and \
             failedByServer is 1 because this row is the server's reply"
        );

        // The channel's own stop, which names its spell from the window it is about.
        app.world_mut().resource_mut::<CastEventFeed>().push(
            ME,
            None,
            CastEdge::ChannelUpdate,
            0,
            0,
        );
        app.world_mut().run_system_once(drain_cast_edges).unwrap();
        assert_eq!(
            np_seen(&app).last().map(String::as_str),
            Some(format!("SPELL_CHANNEL_UPDATE|spell=5143|target={}|ms=0", tok(0)).as_str()),
            "the packet names no spell, so the live window does"
        );
    }

    /// The two switches. Off, the START and GO pair is silent and the rest is not — which is the
    /// whole shape of upstream's own gating, where only those two classes have a CVar.
    #[test]
    fn the_two_switches_gate_only_the_start_and_go_pair() {
        let mut app = np_cast_app(false, false);
        {
            let mut feed = app.world_mut().resource_mut::<CastEventFeed>();
            feed.push(ME, Some(0x63), CastEdge::Start { window: true }, 133, 3_000);
            feed.push(ME, Some(0x63), CastEdge::Cast, 133, 0);
            feed.push(0x63, None, CastEdge::Fail, 116, 0);
        }
        app.world_mut().run_system_once(drain_cast_edges).unwrap();
        assert_eq!(
            np_seen(&app),
            vec![format!("SPELL_FAILED_OTHER|caster={}|spell=116", tok(0x63))],
            "both switches off: only the ungated event fires"
        );

        // One switch at a time, so neither is standing in for the other.
        app.world_mut().resource_mut::<NpCastGates>().go = true;
        app.world_mut().resource_mut::<CastEventFeed>().push(
            ME,
            Some(0x63),
            CastEdge::Cast,
            133,
            0,
        );
        app.world_mut().resource_mut::<CastEventFeed>().push(
            ME,
            Some(0x63),
            CastEdge::Start { window: true },
            133,
            3_000,
        );
        app.world_mut().run_system_once(drain_cast_edges).unwrap();
        assert_eq!(
            np_seen(&app).len(),
            2,
            "the GO fires, the START still does not"
        );
        assert!(np_seen(&app)[1].starts_with("SPELL_GO_SELF"));
    }

    /// A channel's START is queued although its wire cast time is 0, so nampower's
    /// `SPELL_START_*` can fire for Mind Flay and Blizzard — and `UNIT_CASTEVENT`'s own START is
    /// still suppressed for it, which is this client's behaviour before that row existed.
    ///
    /// The two halves are asserted together because the whole point is that adding one did not
    /// change the other: SuperWoW's word is what every cast-tracking addon on this realm already
    /// registers, and a START with `arg5 = 0` reaching one of those is a cast bar told to run for
    /// no time at all.
    #[test]
    fn a_channels_start_reaches_nampower_but_not_unit_castevent() {
        let mut app = np_cast_app(true, true);
        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .run(
                r#"
                words = {}
                local g = CreateFrame("Frame")
                g:RegisterEvent("UNIT_CASTEVENT")
                g:SetScript("OnEvent", function() table.insert(words, arg3 .. "/" .. arg5) end)
                "#,
            )
            .unwrap();
        {
            let mut feed = app.world_mut().resource_mut::<CastEventFeed>();
            // The channel's START (cast time 0), then a real 3 s cast's.
            feed.push_detailed(
                ME,
                None,
                CastEdge::Start { window: true },
                5_143,
                0,
                NpCastColumns {
                    spell_type: 1,
                    channel_ms: 8_000,
                    ..Default::default()
                },
            );
            feed.push(ME, None, CastEdge::Start { window: true }, 133, 3_000);
        }
        app.world_mut().run_system_once(drain_cast_edges).unwrap();

        assert_eq!(
            np_seen(&app).len(),
            2,
            "nampower hears both — the channel through arg7, the cast through arg6"
        );
        assert_eq!(
            app.world()
                .non_send_resource::<UiScript>()
                .eval::<Vec<String>>("return words")
                .unwrap(),
            vec!["START/3000".to_string()],
            "SuperWoW hears only the cast: a START with arg5 = 0 is not an edge this client has \
             ever raised"
        );
        // And the channel opened no window either, which is `MSG_CHANNEL_START`'s job.
        assert_eq!(
            app.world().resource::<CastWindows>().0.len(),
            1,
            "one window, the 3 s cast's"
        );
    }

    /// An abort raises nothing in this family, for the same reason it raises no `UNIT_CASTEVENT`:
    /// the server answers the cancel with `SMSG_SPELL_FAILED_OTHER` a round trip later, and
    /// firing one now would double an event an addon counts.
    #[test]
    fn a_local_abort_raises_no_nampower_event() {
        let mut app = np_cast_app(true, true);
        app.world_mut()
            .resource_mut::<CastEventFeed>()
            .push(ME, None, CastEdge::Abort, 133, 0);
        app.world_mut().run_system_once(drain_cast_edges).unwrap();
        assert!(np_seen(&app).is_empty());
    }

    /// The switch is a real `CvarChanged` observer, so pfUI's `SetCVar` reaches it.
    #[test]
    fn the_cvar_observer_moves_the_switch_both_ways() {
        let mut app = App::new();
        app.init_resource::<AuraCastFeed>()
            .init_resource::<NpCastGates>()
            .add_observer(on_cvar);
        let fire = |app: &mut App, new: &str| {
            app.world_mut().trigger(crate::cvars::CvarChanged {
                name: CVAR_AURA_CAST_EVENTS.to_string(),
                old: "0".into(),
                new: new.to_string(),
            });
        };
        fire(&mut app, "1");
        assert!(app.world().resource::<AuraCastFeed>().enabled);
        fire(&mut app, "0");
        assert!(!app.world().resource::<AuraCastFeed>().enabled);
        // Another row must not move it.
        app.world_mut().resource_mut::<AuraCastFeed>().enabled = true;
        app.world_mut().trigger(crate::cvars::CvarChanged {
            name: "NP_EnableSpellGoEvents".to_string(),
            old: "0".into(),
            new: "1".into(),
        });
        assert!(app.world().resource::<AuraCastFeed>().enabled);
    }
}

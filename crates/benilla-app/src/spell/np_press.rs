//! nampower's press side: the rules that sit at the top of the one cast path and decide what a
//! keypress does when the client would refuse it.
//!
//! This is the half of upstream's queue that `queue.rs` deliberately left out — the half that
//! intercepts **every ordinary press** rather than waiting for Lua to ask. It lives in its own
//! module because its inputs are not the queue's: a press is admitted or refused by the player's
//! own CVar set, and those rows are read nowhere else.
//!
//! Everything here is a pure function over its inputs, with the resource below as the only state,
//! so each rule can be tested without a cast path to run it through. The wiring is
//! `cast_send::send_spell_cast`, which is where the reference's own refusals live.

use benilla_formats::SpellDisplay;
use bevy::prelude::*;

use crate::net::ObjectStore;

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
/// The registry fires that observer at boot with each registered default, so no field is read
/// before it has been seeded.
#[derive(Resource, Default)]
pub(crate) struct PressRules {
    /// `NP_PreventMountingWhenBuffCapped`.
    prevent_mounting_buff_capped: bool,
}

/// `NP_PreventMountingWhenBuffCapped`.
pub(crate) const CVAR_PREVENT_MOUNTING: &str = "NP_PreventMountingWhenBuffCapped";

/// Apply a change of any press-side row.
pub(crate) fn on_cvar(ev: On<crate::cvars::CvarChanged>, mut rules: ResMut<PressRules>) {
    if ev.is(CVAR_PREVENT_MOUNTING) {
        rules.prevent_mounting_buff_capped = ev.flag();
    }
}

impl PressRules {
    /// The resource as the registry would have seeded it, for a test that runs the whole ladder
    /// rather than one rule. Test-only so [`on_cvar`] stays the only writer in the app.
    #[cfg(test)]
    pub(crate) fn for_tests(prevent_mounting_buff_capped: bool) -> Self {
        Self {
            prevent_mounting_buff_capped,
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
        let on = PressRules {
            prevent_mounting_buff_capped: true,
        };
        let off = PressRules::default();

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
        let on = PressRules {
            prevent_mounting_buff_capped: true,
        };
        let s = store_with(UNIT_AURA_POSITIVE_SLOTS..UNIT_AURA_SLOTS, 0);
        assert_eq!(free_buff_slots(&s), usize::from(UNIT_AURA_POSITIVE_SLOTS));
        assert!(
            !on.mount_refusal(Some(&mount()), Some(&s)),
            "a full debuff half leaves every buff slot free"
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

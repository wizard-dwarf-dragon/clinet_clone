//! The combat log's structured leg: each combat packet as the entry ClassicAPI's
//! `COMBAT_LOG_EVENT_UNFILTERED` carries. The chat leg ([`super::chat`]) words a sentence for a
//! chat frame; this one hands addons the same outcome as values, so a meter does not have to
//! parse the sentence back.
//!
//! An entry is built at the packet, while both units are streamed and classifiable, and parked on
//! the chat queue for its names, which the chat drain resolves. The argument layout is
//! `benilla_ui`'s; this module only decides the subevent and reads the packet's own fields.
//!
//! Unlike the chat leg, no display range and no chat-type selector applies: an entry is data, and
//! its consumer filters by flags. A spell the game hides from the log produces no entry, as it
//! produces no line.
//!
//! Not produced, for want of a packet field or a decoded packet: casts, auras, summons,
//! interrupts, deaths, extra attacks, durability, `RANGE_*` (a ranged shot arrives as a spell and
//! reads `SPELL_*`), and the two dispel subevents (the wire names the removed aura, not the
//! dispelling spell). A damage shield's spell is not named either: `spellId` is 0.

use std::time::{SystemTime, UNIX_EPOCH};

use bevy::prelude::*;

use benilla_formats::Reaction;
use benilla_protocol::messages::{
    AttackerState, DamageShield, EnvironmentalDamageLog, PartyKillLog, PeriodicAuraLog,
    PeriodicTick, SpellDamageLog, SpellEnergizeLog, SpellHealLog, SpellInstaKillLog, SpellLogMiss,
    SpellOutcomeLog,
};
use benilla_ui::script::{
    CombatLogDamage, CombatLogEntry, CombatLogPrefix, CombatLogSuffix, CombatLogUnit,
};

use super::chat::{self, ChatCtx};
use crate::net::ObjectStore;
use crate::ui_chat::combat::{Stores, UnitClass};
use crate::ui_chat::ChatLog;

// `COMBATLOG_OBJECT_*`: one bit of each of the four groups.
const MINE: u32 = 0x1;
const PARTY: u32 = 0x2;
const RAID: u32 = 0x4;
const OUTSIDER: u32 = 0x8;
const FRIENDLY: u32 = 0x10;
const NEUTRAL: u32 = 0x20;
const HOSTILE: u32 = 0x40;
const BY_PLAYER: u32 = 0x100;
const BY_NPC: u32 = 0x200;
const IS_PLAYER: u32 = 0x400;
const IS_NPC: u32 = 0x800;
const IS_PET: u32 = 0x1000;

/// The flags a classified endpoint carries. `raid` is whether the guid is in the group at all,
/// which tells a raid member in another subgroup from a stranger; `reaction` is the player's
/// reaction toward a creature, read only for that class.
pub(crate) fn object_flags(class: UnitClass, player_guid: bool, raid: bool, reaction: u8) -> u32 {
    match class {
        UnitClass::Me => MINE | FRIENDLY | BY_PLAYER | IS_PLAYER,
        UnitClass::MyPet => MINE | FRIENDLY | BY_PLAYER | IS_PET,
        UnitClass::Party => PARTY | FRIENDLY | BY_PLAYER | IS_PLAYER,
        UnitClass::PartyPet => PARTY | FRIENDLY | BY_PLAYER | IS_PET,
        UnitClass::FriendlyPlayer => {
            (if raid { RAID } else { OUTSIDER }) | FRIENDLY | BY_PLAYER | IS_PLAYER
        }
        UnitClass::FriendlyPet => OUTSIDER | FRIENDLY | BY_PLAYER | IS_PET,
        UnitClass::HostilePlayer => OUTSIDER | HOSTILE | BY_PLAYER | IS_PLAYER,
        UnitClass::HostilePet => OUTSIDER | HOSTILE | BY_PLAYER | IS_PET,
        UnitClass::Creature => {
            let reaction = if reaction == Reaction::Hostile as u8 {
                HOSTILE
            } else if reaction == Reaction::Neutral as u8 {
                NEUTRAL
            } else {
                FRIENDLY
            };
            OUTSIDER | reaction | BY_NPC | IS_NPC
        }
        // Not streamed, so nothing but the guid's own kind is known. The four groups are still
        // all named, so a mask can match it.
        UnitClass::Unknown if player_guid => OUTSIDER | NEUTRAL | BY_PLAYER | IS_PLAYER,
        UnitClass::Unknown => OUTSIDER | NEUTRAL | BY_NPC | IS_NPC,
    }
}

/// One endpoint, nameless until the drain. Guid 0 is no unit.
fn unit(guid: u64, ctx: &ChatCtx, stores: &Query<&mut ObjectStore>) -> Option<CombatLogUnit> {
    if guid == 0 {
        return None;
    }
    let class = ctx.classify(guid, stores);
    let store_of = |g: u64| ctx.index.0.get(&g).copied().and_then(|e| stores.store(e));
    let reaction = if class == UnitClass::Creature {
        crate::target::ring::reaction_from_player(
            ctx.factions,
            ctx.reputations,
            store_of(guid),
            ctx.self_guid.0.and_then(store_of),
        )
    } else {
        Reaction::Neutral as u8
    };
    let raid = ctx
        .group
        .is_some_and(|g| g.in_group && g.members.iter().any(|m| m.guid == guid));
    Some(CombatLogUnit {
        guid,
        name: None,
        flags: object_flags(
            class,
            benilla_protocol::guid::is_player(guid),
            raid,
            reaction,
        ),
    })
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// A wire school index as the bit mask the entry carries; an index past arcane reads physical.
fn school_mask(school: u32) -> u32 {
    if school < 7 {
        1 << school
    } else {
        1
    }
}

/// The spell prefix, or `None` for a spell the log hides. `school` is the packet's own when it
/// carries one, else the spell's.
fn spell_prefix(spell_id: u32, school: Option<u32>, ctx: &ChatCtx) -> Option<CombatLogPrefix> {
    let name = ctx.spell_name(spell_id)?;
    let school = school.or_else(|| {
        ctx.spells
            .and_then(|s| s.catalog.get(spell_id))
            .map(|d| d.school)
    });
    Some(CombatLogPrefix::Spell {
        id: spell_id,
        name: (!name.is_empty()).then_some(name),
        school: school_mask(school.unwrap_or(0)),
    })
}

fn missed(miss_type: &'static str, off_hand: bool, amount: Option<i64>) -> CombatLogSuffix {
    CombatLogSuffix::Missed {
        miss_type,
        off_hand,
        amount,
    }
}

#[allow(clippy::too_many_arguments)]
fn push(
    log: &mut ChatLog,
    ctx: &ChatCtx,
    stores: &Query<&mut ObjectStore>,
    subevent: &'static str,
    source: u64,
    dest: u64,
    prefix: CombatLogPrefix,
    suffix: CombatLogSuffix,
) {
    log.push_combat_record(CombatLogEntry {
        timestamp: now(),
        subevent,
        source: unit(source, ctx, stores),
        dest: unit(dest, ctx, stores),
        prefix,
        suffix,
    });
}

/// What a swing came to. The tests are the chat leg's (`combat::melee_family`), in its order;
/// the outcomes it words nothing for produce no entry either.
pub(crate) fn swing_outcome(s: &AttackerState) -> Option<(&'static str, CombatLogSuffix)> {
    // vmangos `HitInfo` (`Objects/UnitDefines.h:250-268`).
    const LEFT_SWING: u32 = 0x4;
    const MISS: u32 = 0x10;
    const ABSORB: u32 = 0x20;
    const RESIST: u32 = 0x40;
    const CRIT: u32 = 0x80;
    const GLANCING: u32 = 0x4000;
    const CRUSHING: u32 = 0x8000;
    let off_hand = s.hit_info & LEFT_SWING != 0;
    let miss = |kind, amount| Some(("SWING_MISSED", missed(kind, off_hand, amount)));
    if s.hit_info & MISS != 0 {
        return miss("MISS", None);
    }
    if s.victim_state == 5 && s.damage == 0 {
        return miss("BLOCK", Some(i64::from(s.blocked)));
    }
    if s.damage == 0 {
        if s.hit_info & ABSORB != 0 {
            return miss("ABSORB", Some(i64::from(s.absorb)));
        }
        if s.hit_info & RESIST != 0 {
            return miss("RESIST", Some(i64::from(s.resist.max(0))));
        }
    }
    if s.damage > 0 && matches!(s.victim_state, 1 | 5) {
        return Some((
            "SWING_DAMAGE",
            CombatLogSuffix::Damage(CombatLogDamage {
                amount: i64::from(s.damage),
                school: school_mask(u32::from(s.school)),
                resisted: i64::from(s.resist.max(0)),
                blocked: i64::from(s.blocked),
                absorbed: i64::from(s.absorb),
                critical: s.hit_info & CRIT != 0,
                glancing: s.hit_info & GLANCING != 0,
                crushing: s.hit_info & CRUSHING != 0,
                off_hand,
            }),
        ));
    }
    match s.victim_state {
        2 => miss("DODGE", None),
        3 => miss("PARRY", None),
        6 => miss("EVADE", None),
        7 => miss("IMMUNE", None),
        8 => miss("DEFLECT", None),
        _ => None,
    }
}

/// `SMSG_ATTACKERSTATEUPDATE`: `SWING_DAMAGE` or `SWING_MISSED`.
pub(super) fn attacker_state(
    s: &AttackerState,
    ctx: &ChatCtx,
    stores: &Query<&mut ObjectStore>,
    log: &mut ChatLog,
) {
    if !s.displayed() {
        return;
    }
    if let Some((subevent, suffix)) = swing_outcome(s) {
        push(
            log,
            ctx,
            stores,
            subevent,
            s.attacker,
            s.victim,
            CombatLogPrefix::None,
            suffix,
        );
    }
}

/// The subevent and suffix of a direct or periodic spell hit: a miss by the reason nothing got
/// through (absorb, block, then resist, the chat leg's order), else damage.
pub(crate) fn spell_damage_outcome(s: &SpellDamageLog) -> (&'static str, CombatLogSuffix) {
    // vmangos `SpellHitType` (`SpellDefines.h:179`).
    const CRIT: u32 = 0x2;
    const SPLIT: u32 = 0x8;
    let split = s.hit_info & SPLIT != 0;
    let names = if split {
        ("DAMAGE_SPLIT", "DAMAGE_SPLIT")
    } else if s.periodic {
        ("SPELL_PERIODIC_DAMAGE", "SPELL_PERIODIC_MISSED")
    } else {
        ("SPELL_DAMAGE", "SPELL_MISSED")
    };
    if s.damage == 0 && !split {
        let reason = if s.absorb > 0 {
            Some(("ABSORB", i64::from(s.absorb)))
        } else if s.blocked > 0 {
            Some(("BLOCK", i64::from(s.blocked)))
        } else if s.resist > 0 {
            Some(("RESIST", i64::from(s.resist)))
        } else {
            None
        };
        if let Some((kind, amount)) = reason {
            return (names.1, missed(kind, false, Some(amount)));
        }
    }
    (
        names.0,
        CombatLogSuffix::Damage(CombatLogDamage {
            amount: i64::from(s.damage),
            school: school_mask(u32::from(s.school)),
            resisted: i64::from(s.resist.max(0)),
            blocked: i64::from(s.blocked),
            absorbed: i64::from(s.absorb),
            critical: s.hit_info & CRIT != 0,
            ..Default::default()
        }),
    )
}

/// `SMSG_SPELLNONMELEEDAMAGELOG`.
pub(super) fn spell_damage_log(
    s: &SpellDamageLog,
    ctx: &ChatCtx,
    stores: &Query<&mut ObjectStore>,
    log: &mut ChatLog,
) {
    let Some(prefix) = spell_prefix(s.spell_id, Some(u32::from(s.school)), ctx) else {
        return;
    };
    let (subevent, suffix) = spell_damage_outcome(s);
    push(
        log, ctx, stores, subevent, s.attacker, s.target, prefix, suffix,
    );
}

/// `SMSG_PERIODICAURALOG`: one entry per tick.
pub(super) fn periodic_aura_log(
    s: &PeriodicAuraLog,
    ctx: &ChatCtx,
    stores: &Query<&mut ObjectStore>,
    log: &mut ChatLog,
) {
    for tick in &s.ticks {
        let (subevent, school, suffix) = match *tick {
            PeriodicTick::Damage {
                amount,
                school,
                absorb,
                resist,
            } => (
                "SPELL_PERIODIC_DAMAGE",
                Some(school),
                CombatLogSuffix::Damage(CombatLogDamage {
                    amount: i64::from(amount),
                    school: school_mask(school),
                    resisted: i64::from(resist.max(0)),
                    absorbed: i64::from(absorb),
                    ..Default::default()
                }),
            ),
            PeriodicTick::Heal { amount } => (
                "SPELL_PERIODIC_HEAL",
                None,
                CombatLogSuffix::Heal {
                    amount: i64::from(amount),
                    critical: false,
                },
            ),
            PeriodicTick::Energize { power, amount } => (
                "SPELL_PERIODIC_ENERGIZE",
                None,
                CombatLogSuffix::Energize {
                    amount: chat::power_gain(power, amount),
                    power,
                },
            ),
            PeriodicTick::ManaLeech {
                power,
                amount,
                multiplier,
            } => {
                let Some((drained, gained)) = chat::leech_figures(power, amount, multiplier) else {
                    continue;
                };
                let leech = chat::is_leech(multiplier);
                (
                    if leech {
                        "SPELL_PERIODIC_LEECH"
                    } else {
                        "SPELL_PERIODIC_DRAIN"
                    },
                    None,
                    CombatLogSuffix::Leech {
                        amount: drained,
                        power,
                        extra: if leech { gained } else { 0 },
                    },
                )
            }
        };
        let Some(prefix) = spell_prefix(s.spell_id, school, ctx) else {
            return;
        };
        push(
            log, ctx, stores, subevent, s.caster, s.target, prefix, suffix,
        );
    }
}

/// `SMSG_SPELLHEALLOG`.
pub(super) fn spell_heal_log(
    s: &SpellHealLog,
    ctx: &ChatCtx,
    stores: &Query<&mut ObjectStore>,
    log: &mut ChatLog,
) {
    let Some(prefix) = spell_prefix(s.spell_id, None, ctx) else {
        return;
    };
    push(
        log,
        ctx,
        stores,
        "SPELL_HEAL",
        s.healer,
        s.target,
        prefix,
        CombatLogSuffix::Heal {
            amount: i64::from(s.amount),
            critical: s.critical,
        },
    );
}

/// `SMSG_SPELLENERGIZELOG`. The amount is on the display scale, as the chat line's is.
pub(super) fn spell_energize_log(
    s: &SpellEnergizeLog,
    ctx: &ChatCtx,
    stores: &Query<&mut ObjectStore>,
    log: &mut ChatLog,
) {
    let Some(prefix) = spell_prefix(s.spell_id, None, ctx) else {
        return;
    };
    push(
        log,
        ctx,
        stores,
        "SPELL_ENERGIZE",
        s.caster,
        s.target,
        prefix,
        CombatLogSuffix::Energize {
            amount: chat::power_gain(s.power, s.amount),
            power: s.power,
        },
    );
}

/// `SMSG_SPELLDAMAGESHIELD`: the source is the packet's `victim`, who wears the shield, and the
/// destination its `attacker`, who struck it and takes the damage. The wire names no spell.
pub(super) fn damage_shield(
    s: &DamageShield,
    ctx: &ChatCtx,
    stores: &Query<&mut ObjectStore>,
    log: &mut ChatLog,
) {
    let school = school_mask(s.school);
    push(
        log,
        ctx,
        stores,
        "DAMAGE_SHIELD",
        s.victim,
        s.attacker,
        CombatLogPrefix::Spell {
            id: 0,
            name: None,
            school,
        },
        CombatLogSuffix::Damage(CombatLogDamage {
            amount: i64::from(s.damage),
            school,
            ..Default::default()
        }),
    );
}

/// vmangos `SpellMissInfo` as the `missType` word.
pub(crate) fn miss_type(miss_info: u8) -> &'static str {
    match miss_info {
        2 => "RESIST",
        3 => "DODGE",
        4 => "PARRY",
        5 => "BLOCK",
        6 => "EVADE",
        7 | 8 => "IMMUNE",
        9 => "DEFLECT",
        10 => "ABSORB",
        11 => "REFLECT",
        _ => "MISS",
    }
}

/// `SMSG_SPELLLOGMISS`: one `SPELL_MISSED` per missed target.
pub(super) fn spell_log_miss(
    s: &SpellLogMiss,
    ctx: &ChatCtx,
    stores: &Query<&mut ObjectStore>,
    log: &mut ChatLog,
) {
    for &(target, miss_info) in &s.misses {
        let Some(prefix) = spell_prefix(s.spell_id, None, ctx) else {
            return;
        };
        push(
            log,
            ctx,
            stores,
            "SPELL_MISSED",
            s.caster,
            target,
            prefix,
            missed(miss_type(miss_info), false, None),
        );
    }
}

/// `SMSG_PROCRESIST` and `SMSG_SPELLORDAMAGE_IMMUNE`: a `SPELL_MISSED` with that reason.
pub(super) fn spell_outcome_log(
    s: &SpellOutcomeLog,
    immune: bool,
    ctx: &ChatCtx,
    stores: &Query<&mut ObjectStore>,
    log: &mut ChatLog,
) {
    let Some(prefix) = spell_prefix(s.spell_id, None, ctx) else {
        return;
    };
    push(
        log,
        ctx,
        stores,
        "SPELL_MISSED",
        s.caster,
        s.target,
        prefix,
        missed(if immune { "IMMUNE" } else { "RESIST" }, false, None),
    );
}

/// `SMSG_PARTYKILLLOG`.
pub(super) fn party_kill_log(
    s: &PartyKillLog,
    ctx: &ChatCtx,
    stores: &Query<&mut ObjectStore>,
    log: &mut ChatLog,
) {
    push(
        log,
        ctx,
        stores,
        "PARTY_KILL",
        s.killer,
        s.victim,
        CombatLogPrefix::None,
        CombatLogSuffix::None,
    );
}

/// `SMSG_SPELLINSTAKILLLOG`. The wire names the victim and the spell, never the caster, so the
/// entry has no source.
pub(super) fn spell_insta_kill_log(
    s: &SpellInstaKillLog,
    ctx: &ChatCtx,
    stores: &Query<&mut ObjectStore>,
    log: &mut ChatLog,
) {
    let Some(prefix) = spell_prefix(s.spell_id, None, ctx) else {
        return;
    };
    push(
        log,
        ctx,
        stores,
        "SPELL_INSTAKILL",
        0,
        s.victim,
        prefix,
        CombatLogSuffix::None,
    );
}

/// The environmental type word and the school of its damage, by vmangos `EnviromentalDamage`.
pub(crate) fn environmental_type(damage_type: u8) -> Option<(&'static str, u32)> {
    Some(match damage_type {
        0 => ("FATIGUE", 1),
        1 => ("DROWNING", 1),
        2 => ("FALLING", 1),
        3 => ("LAVA", 4),
        4 => ("SLIME", 8),
        5 => ("FIRE", 4),
        _ => return None,
    })
}

/// `SMSG_ENVIRONMENTALDAMAGELOG`: no source.
pub(super) fn environmental_damage_log(
    e: &EnvironmentalDamageLog,
    ctx: &ChatCtx,
    stores: &Query<&mut ObjectStore>,
    log: &mut ChatLog,
) {
    let Some((kind, school)) = environmental_type(e.damage_type) else {
        return;
    };
    push(
        log,
        ctx,
        stores,
        "ENVIRONMENTAL_DAMAGE",
        0,
        e.victim,
        CombatLogPrefix::Environmental(kind),
        CombatLogSuffix::Damage(CombatLogDamage {
            amount: i64::from(e.damage),
            school,
            resisted: i64::from(e.resist.max(0)),
            absorbed: i64::from(e.absorb),
            ..Default::default()
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn swing(hit_info: u32, victim_state: u32, damage: u32) -> AttackerState {
        AttackerState {
            attacker: 1,
            victim: 2,
            hit_info,
            damage,
            victim_state,
            absorb: 0,
            resist: 0,
            blocked: 0,
            melee_spell_id: 0,
            sub_damage_count: 1,
            school: 0,
        }
    }

    /// Every flag word names one bit of each of the four groups, which is what makes it
    /// matchable by a `COMBATLOG_FILTER_*` mask.
    #[test]
    fn every_class_carries_one_bit_of_each_group() {
        for i in 0..10 {
            for (player, raid, reaction) in [(false, false, 1u8), (true, true, 3), (true, false, 4)]
            {
                let f = object_flags(UnitClass::from_index(i), player, raid, reaction);
                for group in [0xFu32, 0xF0, 0x300, 0xFC00] {
                    assert_eq!((f & group).count_ones(), 1, "class {i}: {f:#x}");
                }
            }
        }
        // The spec's own filter constants, against the classes they are named for.
        assert_eq!(object_flags(UnitClass::Me, true, false, 0), 0x511);
        assert_eq!(object_flags(UnitClass::MyPet, false, false, 0), 0x1111);
        assert_eq!(
            object_flags(UnitClass::Creature, false, false, Reaction::Hostile as u8),
            0xA48
        );
        assert_eq!(
            object_flags(UnitClass::Creature, false, false, Reaction::Neutral as u8),
            0xA28
        );
        assert_eq!(
            object_flags(UnitClass::FriendlyPlayer, true, true, 0),
            0x514
        );
    }

    #[test]
    fn a_swing_reads_as_damage_or_as_the_reason_it_missed() {
        let kind = |s: &AttackerState| swing_outcome(s).map(|(name, _)| name);
        assert_eq!(kind(&swing(0, 1, 30)), Some("SWING_DAMAGE"));
        assert_eq!(kind(&swing(0x10, 1, 0)), Some("SWING_MISSED"));
        // A plain state with no damage and no reason words nothing, and neither does this.
        assert_eq!(kind(&swing(0, 1, 0)), None);

        let Some((_, CombatLogSuffix::Damage(d))) = swing_outcome(&AttackerState {
            blocked: 7,
            absorb: 3,
            ..swing(0x80 | 0x4 | 0x8000, 5, 30)
        }) else {
            panic!("a partly blocked hit is damage");
        };
        assert_eq!((d.amount, d.blocked, d.absorbed, d.school), (30, 7, 3, 1));
        assert!(d.critical && d.crushing && d.off_hand && !d.glancing);

        let miss = |s: &AttackerState| match swing_outcome(s) {
            Some((
                "SWING_MISSED",
                CombatLogSuffix::Missed {
                    miss_type, amount, ..
                },
            )) => Some((miss_type, amount)),
            _ => None,
        };
        assert_eq!(miss(&swing(0, 2, 0)), Some(("DODGE", None)));
        assert_eq!(miss(&swing(0, 3, 0)), Some(("PARRY", None)));
        assert_eq!(
            miss(&AttackerState {
                blocked: 12,
                ..swing(0, 5, 0)
            }),
            Some(("BLOCK", Some(12)))
        );
        assert_eq!(
            miss(&AttackerState {
                absorb: 40,
                ..swing(0x20, 1, 0)
            }),
            Some(("ABSORB", Some(40)))
        );
    }

    #[test]
    fn a_spell_hit_is_named_by_its_periodic_and_split_bits() {
        let hit = SpellDamageLog {
            target: 2,
            attacker: 1,
            spell_id: 133,
            damage: 50,
            school: 2,
            absorb: 0,
            resist: 5,
            periodic: false,
            blocked: 0,
            hit_info: 0x2,
        };
        let (name, suffix) = spell_damage_outcome(&hit);
        let CombatLogSuffix::Damage(d) = suffix else {
            panic!("damage");
        };
        assert_eq!(name, "SPELL_DAMAGE");
        assert_eq!(
            (d.amount, d.school, d.resisted, d.critical),
            (50, 4, 5, true)
        );
        assert_eq!(
            spell_damage_outcome(&SpellDamageLog {
                periodic: true,
                ..hit
            })
            .0,
            "SPELL_PERIODIC_DAMAGE"
        );
        assert_eq!(
            spell_damage_outcome(&SpellDamageLog {
                hit_info: 0x8,
                ..hit
            })
            .0,
            "DAMAGE_SPLIT"
        );
        assert_eq!(
            spell_damage_outcome(&SpellDamageLog {
                damage: 0,
                absorb: 50,
                ..hit
            }),
            ("SPELL_MISSED", missed("ABSORB", false, Some(50)))
        );
        assert_eq!(miss_type(11), "REFLECT");
        assert_eq!(miss_type(0), "MISS");
        assert_eq!(environmental_type(2), Some(("FALLING", 1)));
        assert_eq!(environmental_type(9), None);
    }
}

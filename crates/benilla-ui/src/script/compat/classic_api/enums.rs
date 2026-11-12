//! ClassicAPI's `Enum` namespace: the modern client's named constants, backported so an addon can
//! write `Enum.PowerType.Mana` instead of a bare `0`.
//!
//! Pure data — no client state is read, so these are const tables built once at boot. The groups
//! built are the ones an addon indexes (`PowerType`, `ItemQuality`, `ItemClass`, `UIMapType`) and
//! the ones a function of this layer takes or returns (`SpellBookSpellBank`, `SpellBookItemType`,
//! `ScreenLocationType`); the modern `Enum` has well over a hundred groups, and the rest are
//! listed as unbuilt in `docs/ADDON_COMPAT.md` rather than guessed at — a constant with the wrong
//! number is the worst kind of wrong, because it fails silently at whatever call site consumes
//! it.
//!
//! **The values are the modern ones, deliberately**, because that is what ClassicAPI backports and
//! what an addon written against it compares against. For the three groups here that is mostly
//! free: the modern numbering *preserved* 1.12's, so `Enum.PowerType.Mana`/`Rage`/`Focus`/`Energy`
//! (0/1/2/3) compare correctly against this client's own `UnitPowerType` return, and
//! `Enum.ItemClass`/`ItemQuality` line up with 1.12's item classes and qualities for every value
//! 1.12 has.
//!
//! **One real collision, worth knowing about:** power type 4 is *Happiness* in 1.12 (hunter-pet
//! mood, `UNIT_FIELD_BYTES_0` byte 3 — see `UnitState::power_type`) and *ComboPoints* in the modern
//! enum. Both names are present and both map to 4, so `UnitPowerType("pet") ==
//! Enum.PowerType.ComboPoints` is true for a happy pet. Dropping `ComboPoints` would not fix that —
//! it would just turn the wrong comparison into a comparison against nil — and 1.12 has no combo
//! point *power type* at all (combo points are `GetComboPoints()`, not a bar), so there is no third
//! answer. The name is kept for ClassicAPI fidelity and `Happiness` is added alongside it so code
//! that means the 1.12 thing can say so.

use mlua::{Lua, Table};

/// `Enum.PowerType`. Modern values; 0–3 are also 1.12's, 4 is the documented collision above.
const POWER_TYPE: &[(&str, i64)] = &[
    ("HealthCost", -2),
    ("None", -1),
    ("Mana", 0),
    ("Rage", 1),
    ("Focus", 2),
    ("Energy", 3),
    ("ComboPoints", 4),
    // 1.12's own name for 4, so a caller can mean the pet-mood bar explicitly.
    ("Happiness", 4),
    ("Runes", 5),
    ("RunicPower", 6),
    ("SoulShards", 7),
    ("LunarPower", 8),
    ("HolyPower", 9),
    ("Alternate", 10),
    ("Maelstrom", 11),
    ("Chi", 12),
    ("Insanity", 13),
    ("Obsolete", 14),
    ("Obsolete2", 15),
    ("ArcaneCharges", 16),
    ("Fury", 17),
    ("Pain", 18),
    ("NumPowerTypes", 19),
];

/// `Enum.ItemQuality`. 0–6 exist in 1.12 (`GetItemQualityColor`'s whole domain); 7 and 8 are later
/// additions kept so a `>= Enum.ItemQuality.Epic` comparison has the same ceiling it does upstream.
const ITEM_QUALITY: &[(&str, i64)] = &[
    ("Poor", 0),
    ("Standard", 1),
    // The modern enum spells common quality `Standard`; every addon in the wild writes `Common`.
    ("Common", 1),
    ("Good", 2),
    ("Uncommon", 2),
    ("Rare", 3),
    ("Epic", 4),
    ("Legendary", 5),
    ("Artifact", 6),
    ("Heirloom", 7),
    ("WoWToken", 8),
];

/// `Enum.ItemClass`. 0–15 are 1.12's `Item.dbc` classes unchanged; 16+ are later additions, present
/// so a lookup keyed by one returns nothing rather than erroring.
const ITEM_CLASS: &[(&str, i64)] = &[
    ("Consumable", 0),
    ("Container", 1),
    ("Weapon", 2),
    ("Gem", 3),
    ("Armor", 4),
    ("Reagent", 5),
    ("Projectile", 6),
    ("Tradegoods", 7),
    ("ItemEnhancement", 8),
    ("Recipe", 9),
    ("CurrencyTokenObsolete", 10),
    ("Quiver", 11),
    ("Questitem", 12),
    ("Key", 13),
    ("PermanentObsolete", 14),
    ("Miscellaneous", 15),
    ("Glyph", 16),
    ("Battlepet", 17),
    ("WoWToken", 18),
    ("Profession", 19),
];

fn group(lua: &Lua, rows: &[(&str, i64)]) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    for (name, value) in rows {
        t.set(*name, *value)?;
    }
    Ok(t)
}

/// `Enum.UIMapType`, the kind of map a `uiMapID` names. The values are the modern client's own
/// and the names it uses; the three this client has no map for (`Cosmic`, `Micro`, `Orphan`) are
/// present because a caller's filter compares against the *name*, and a missing name compares as
/// nil against every map type there is — a filter that silently matches nothing.
///
/// The one consumer worth naming walks down the tree and stops when it leaves the land:
/// `if info.mapType ~= Enum.UIMapType.Continent and info.mapType ~= Enum.UIMapType.Zone then
/// break end` (OpenMapClassic, `Map/Stitch.lua:255`). Both of those are real here, which is why
/// [`crate::script::uimap`] files a continent as `Continent` and a zone as `Zone` rather than
/// flattening the two.
const UI_MAP_TYPE: &[(&str, i64)] = &[
    ("Cosmic", 0),
    ("World", 1),
    ("Continent", 2),
    ("Zone", 3),
    ("Dungeon", 4),
    ("Micro", 5),
    ("Orphan", 6),
];

/// `Enum.SpellBookSpellBank`: which book a `C_SpellBook` slot query reads.
const SPELL_BOOK_SPELL_BANK: &[(&str, i64)] = &[("Player", 0), ("Pet", 1)];

/// `Enum.SpellBookItemType`: what a book slot holds. `C_SpellBook.GetSpellBookItemInfo` answers
/// `Spell` or `PetAction`; the rest never occur in a 1.12 book and exist so a comparison against
/// them is a comparison against a number.
const SPELL_BOOK_ITEM_TYPE: &[(&str, i64)] = &[
    ("None", 0),
    ("Spell", 1),
    ("FutureSpell", 2),
    ("PetAction", 3),
    ("Flyout", 4),
];

/// `Enum.ScreenLocationType`: where a spell-activation alert sits around the character.
const SCREEN_LOCATION_TYPE: &[(&str, i64)] = &[
    ("Center", 0),
    ("Left", 1),
    ("Right", 2),
    ("Top", 3),
    ("Bottom", 4),
    ("TopLeft", 5),
    ("TopRight", 6),
    ("LeftOutside", 7),
    ("RightOutside", 8),
    ("LeftRight", 9),
    ("TopBottom", 10),
    ("LeftRightOutside", 11),
];

/// `Enum.PartyCategory`, the optional argument of `IsInGroup`/`IsInRaid`. 1.12 has only the home
/// group; `Instance` exists so passing it is passing a number.
const PARTY_CATEGORY: &[(&str, i64)] = &[("Home", 0), ("Instance", 1)];

/// `Enum.PlayerSwingType`: which weapon an auto-attack value is about.
const PLAYER_SWING_TYPE: &[(&str, i64)] = &[("MainHand", 0), ("OffHand", 1), ("Ranged", 2)];

/// `Enum.SelfResurrectOptionType`: whether a self-resurrection comes from a spell or an item.
const SELF_RESURRECT_OPTION_TYPE: &[(&str, i64)] = &[("Spell", 0), ("Item", 1)];

/// `Enum.AddOnSecurityStatus`, what `C_AddOns.GetAddOnSecurity` answers in.
const ADDON_SECURITY_STATUS: &[(&str, i64)] = &[
    ("Secure", 0),
    ("Insecure", 1),
    ("Banned", 2),
    ("NotAvailable", 3),
];

/// `Enum.QuestFrequency`. Every quest here is `Default`; the rest exist so a comparison against
/// them is a comparison against a number.
const QUEST_FREQUENCY: &[(&str, i64)] = &[
    ("Default", 0),
    ("Daily", 1),
    ("Weekly", 2),
    ("ResetByScheduler", 3),
];

/// `Enum.QuestClassification`. Every quest here is `Normal`.
const QUEST_CLASSIFICATION: &[(&str, i64)] = &[
    ("Important", 0),
    ("Legendary", 1),
    ("Campaign", 2),
    ("Calling", 3),
    ("Meta", 4),
    ("Recurring", 5),
    ("Questline", 6),
    ("Normal", 7),
    ("BonusObjective", 8),
    ("Threat", 9),
    ("WorldQuest", 10),
];

/// `Enum.ActionBarSet`, the slot sets `C_ActionBar.FindSpellActionButtons` searches. All 120
/// slots are in `Mkb`; none is in `Gamepad`.
const ACTION_BAR_SET: &[(&str, i64)] = &[("None", 0), ("Mkb", 1), ("Gamepad", 2), ("All", 3)];

/// `Enum.AutoCompleteEntryFlag`, the bits of a name `C_AutoComplete` knows.
const AUTO_COMPLETE_ENTRY_FLAG: &[(&str, i64)] = &[
    ("InGroup", 1),
    ("InGuild", 2),
    ("Friend", 4),
    ("Bnet", 8),
    ("InteractedWith", 16),
    ("Online", 32),
    ("InAOI", 64),
    ("AccountCharacter", 128),
    ("RecentPlayer", 256),
];

/// `Enum.AutoCompletePriority`, an entry's closest tie to the player.
const AUTO_COMPLETE_PRIORITY: &[(&str, i64)] = &[
    ("Other", 0),
    ("Interacted", 1),
    ("InGroup", 2),
    ("Guild", 3),
    ("Friend", 4),
    ("AccountCharacter", 5),
    ("AccountCharacterSameRealm", 6),
];

/// `Enum.InventoryType`: an item template's equip-slot kind under the modern client's key names.
/// 0..=28 are the values 1.12's own `InventoryType` column holds; 29..=34 name kinds no 1.12 item
/// carries and exist so a comparison against the name reads false instead of raising.
const INVENTORY_TYPE: &[(&str, i64)] = &[
    ("IndexNonEquipType", 0),
    ("IndexHeadType", 1),
    ("IndexNeckType", 2),
    ("IndexShoulderType", 3),
    ("IndexBodyType", 4),
    ("IndexChestType", 5),
    ("IndexWaistType", 6),
    ("IndexLegsType", 7),
    ("IndexFeetType", 8),
    ("IndexWristType", 9),
    ("IndexHandType", 10),
    ("IndexFingerType", 11),
    ("IndexTrinketType", 12),
    ("IndexWeaponType", 13),
    ("IndexShieldType", 14),
    ("IndexRangedType", 15),
    ("IndexCloakType", 16),
    ("Index2HweaponType", 17),
    ("IndexBagType", 18),
    ("IndexTabardType", 19),
    ("IndexRobeType", 20),
    ("IndexWeaponmainhandType", 21),
    ("IndexWeaponoffhandType", 22),
    ("IndexHoldableType", 23),
    ("IndexAmmoType", 24),
    ("IndexThrownType", 25),
    ("IndexRangedrightType", 26),
    ("IndexQuiverType", 27),
    ("IndexRelicType", 28),
    ("IndexProfessionToolType", 29),
    ("IndexProfessionGearType", 30),
    ("IndexEquipablespellOffensiveType", 31),
    ("IndexEquipablespellUtilityType", 32),
    ("IndexEquipablespellDefensiveType", 33),
    ("IndexEquipablespellWeaponType", 34),
];

/// `Enum.UICursorType`: what the cursor holds, on the modern client's scale. Only the first nine
/// can occur in 1.12; the rest are names for a caller's comparison.
const UI_CURSOR_TYPE: &[(&str, i64)] = &[
    ("Default", 0),
    ("Item", 1),
    ("Money", 2),
    ("Spell", 3),
    ("PetAction", 4),
    ("Merchant", 5),
    ("ActionBar", 6),
    ("Macro", 7),
    ("Ammo", 8),
    ("Pet", 9),
    ("GuildBank", 10),
    ("GuildBankMoney", 11),
    ("EquipmentSet", 12),
    ("Currency", 13),
    ("Flyout", 14),
    ("VoidItem", 15),
    ("BattlePet", 16),
    ("Mount", 17),
    ("Toy", 18),
    ("ConduitCollectionItem", 19),
    ("PerksProgramVendorItem", 20),
];

/// `Enum.ConsoleCategory`: the `category` field of a `ConsoleGetAllCommands` row.
pub(super) const CONSOLE_CATEGORY_DEFAULT: i64 = 5;
const CONSOLE_CATEGORY: &[(&str, i64)] = &[
    ("Debug", 0),
    ("Graphics", 1),
    ("Console", 2),
    ("Combat", 3),
    ("Game", 4),
    ("Default", CONSOLE_CATEGORY_DEFAULT),
    ("Net", 6),
    ("Sound", 7),
    ("Gm", 8),
    ("Reveal", 9),
    ("None", 10),
];

/// `Enum.ConsoleCommandType`: the `commandType` field of a `ConsoleGetAllCommands` row.
pub(super) const CONSOLE_COMMAND_TYPE_CVAR: i64 = 0;
pub(super) const CONSOLE_COMMAND_TYPE_COMMAND: i64 = 1;
const CONSOLE_COMMAND_TYPE: &[(&str, i64)] = &[
    ("Cvar", CONSOLE_COMMAND_TYPE_CVAR),
    ("Command", CONSOLE_COMMAND_TYPE_COMMAND),
    ("Macro", 2),
    ("Script", 3),
];

/// `Enum.Base64Variant`: the alphabet a Base64 call reads or writes.
const BASE64_VARIANT: &[(&str, i64)] = &[("Standard", 0), ("UrlSafe", 1)];

/// `Enum.CompressionMethod`: the container a compression call wraps its stream in.
const COMPRESSION_METHOD: &[(&str, i64)] = &[("Deflate", 0), ("Zlib", 1), ("Gzip", 2)];

/// `Enum.DurationTextBindingProperty`: which reading of a time span one component of a duration
/// text binding prints. `lua/duration.lua` indexes its readers by these numbers.
const DURATION_TEXT_BINDING_PROPERTY: &[(&str, i64)] = &[
    ("RemainingDuration", 0),
    ("RemainingPercent", 1),
    ("ElapsedDuration", 2),
    ("ElapsedPercent", 3),
    ("TotalDuration", 4),
    ("StartTime", 5),
    ("EndTime", 6),
];

/// `Enum.DurationTimeModifier`: whether a duration object answers in real seconds or in seconds
/// divided by its mod rate.
const DURATION_TIME_MODIFIER: &[(&str, i64)] = &[("RealTime", 0), ("BaseTime", 1)];

/// `Enum.FlightPathFaction`: who may use a flight master, as `C_TaxiMap` reports it.
const FLIGHT_PATH_FACTION: &[(&str, i64)] = &[("Neutral", 0), ("Horde", 1), ("Alliance", 2)];

/// `Enum.FlightPathState`: a flight node as seen from the open taxi map.
const FLIGHT_PATH_STATE: &[(&str, i64)] = &[("Current", 0), ("Reachable", 1), ("Unreachable", 2)];

/// `Enum.InputContext`: the device a binding or cursor state belongs to.
const INPUT_CONTEXT: &[(&str, i64)] = &[("None", 0), ("Keyboard", 1), ("Mouse", 2), ("GamePad", 3)];

/// `Enum.ItemSoundType`: the gesture `C_Sound.PlayItemSound` voices, in the order of the item
/// sound columns.
const ITEM_SOUND_TYPE: &[(&str, i64)] = &[("Pickup", 0), ("Drop", 1), ("Use", 2), ("Close", 3)];

/// `Enum.ItemTryOnReason`: what a dressing-room try-on answers.
const ITEM_TRY_ON_REASON: &[(&str, i64)] = &[
    ("Success", 0),
    ("WrongRace", 1),
    ("NotEquippable", 2),
    ("DataPending", 3),
];

/// `Enum.StatusBarFillStyle`: the direction a status bar fills in.
const STATUS_BAR_FILL_STYLE: &[(&str, i64)] = &[
    ("Standard", 0),
    ("StandardNoRangeFill", 1),
    ("Center", 2),
    ("Reverse", 3),
];

/// `Enum.StatusBarInterpolation`: how a status bar moves to a new value.
const STATUS_BAR_INTERPOLATION: &[(&str, i64)] = &[("Immediate", 0), ("ExponentialEaseOut", 1)];

/// `Enum.StatusBarTimerDirection`: whether a timed status bar shows time gone or time left.
const STATUS_BAR_TIMER_DIRECTION: &[(&str, i64)] = &[("ElapsedTime", 0), ("RemainingTime", 1)];

/// `Enum.Vocalerrorsounds`: the spoken error lines, numbered as `C_Sound.PlayVocalErrorSound`
/// takes them. The spelling of each name is the reference's.
const VOCALERRORSOUNDS: &[(&str, i64)] = &[
    ("Inventoryfull", 0),
    ("Outofammo", 1),
    ("NoequipLevel", 2),
    ("NoequipEver", 3),
    ("BoundNodrop", 4),
    ("Itemcooling", 5),
    ("Cantdrinkmore", 6),
    ("Canteatmore", 7),
    ("Cantinvite", 8),
    ("Inviteebusy", 9),
    ("Targettoofar", 10),
    ("Invalidtarget", 11),
    ("Spellcooling", 12),
    ("CantlearnLevel", 13),
    ("Locked", 14),
    ("Nomana", 15),
    ("Notwhiledead", 16),
    ("Cantloot", 17),
    ("Cantcreate", 18),
    ("Declinegroup", 19),
    ("Alreadyingroup", 20),
    ("Alreadyinguild", 21),
    ("Cantaffordbankslot", 22),
    ("Toomanybankslots", 23),
    ("CanteatMoving", 24),
    ("Notabag", 25),
    ("Cantputbag", 26),
    ("Wrongslot", 27),
    ("Ammoonlyinbag", 28),
    ("Bagfull", 29),
    ("Itemmaxcount", 30),
    ("CantlootDidntkill", 31),
    ("CantlootWrongfacing", 32),
    ("CantlootLocked", 33),
    ("CantlootNotstandingObsolete", 34),
    ("CantlootToofar", 35),
    ("Cantattackrongdirection", 36),
    ("CantattackNotstandingObsolete", 37),
    ("CantattackNotarget", 38),
    ("Notenoughgold", 39),
    ("Notenoughmoney", 40),
    ("Cantequip2HSkill", 41),
    ("Cantequip2Hequipped", 42),
    ("Cantequip2HNoskill", 43),
    ("Notequippable", 44),
    ("Genericnotarget", 45),
    ("CantcastOutofrange", 46),
    ("Potioncooling", 47),
    ("Proficiencyneeded", 48),
    ("Mustequippitem", 49),
    ("Abilitycooling", 50),
    ("Cantuseitem", 51),
    ("Chestinuse", 52),
    ("FoodcoolingObsolete", 53),
    ("CanttaxiNomoney", 54),
    ("Cantuselocked", 55),
    ("Noequipslotavailable", 56),
    ("Cantusetoofar", 57),
    ("Cantswap", 58),
    ("CanttradeSoulbound", 59),
    ("Cantflyhere", 60),
    ("Itemlocked", 61),
    ("Guildpermissions", 62),
    ("Norage", 63),
    ("Noenergy", 64),
    ("Noessence", 65),
    ("Invaliditemtarget", 66),
    ("ExhaustedObsolete", 67),
];

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("UIMapType", group(lua, UI_MAP_TYPE)?)?;
    t.set("PowerType", group(lua, POWER_TYPE)?)?;
    t.set("ItemQuality", group(lua, ITEM_QUALITY)?)?;
    t.set("ItemClass", group(lua, ITEM_CLASS)?)?;
    t.set("SpellBookSpellBank", group(lua, SPELL_BOOK_SPELL_BANK)?)?;
    t.set("SpellBookItemType", group(lua, SPELL_BOOK_ITEM_TYPE)?)?;
    t.set("ScreenLocationType", group(lua, SCREEN_LOCATION_TYPE)?)?;
    t.set("PartyCategory", group(lua, PARTY_CATEGORY)?)?;
    t.set("PlayerSwingType", group(lua, PLAYER_SWING_TYPE)?)?;
    t.set(
        "SelfResurrectOptionType",
        group(lua, SELF_RESURRECT_OPTION_TYPE)?,
    )?;
    t.set("AddOnSecurityStatus", group(lua, ADDON_SECURITY_STATUS)?)?;
    t.set("QuestFrequency", group(lua, QUEST_FREQUENCY)?)?;
    t.set("QuestClassification", group(lua, QUEST_CLASSIFICATION)?)?;
    t.set("ActionBarSet", group(lua, ACTION_BAR_SET)?)?;
    t.set(
        "AutoCompleteEntryFlag",
        group(lua, AUTO_COMPLETE_ENTRY_FLAG)?,
    )?;
    t.set("AutoCompletePriority", group(lua, AUTO_COMPLETE_PRIORITY)?)?;
    t.set("InventoryType", group(lua, INVENTORY_TYPE)?)?;
    t.set("UICursorType", group(lua, UI_CURSOR_TYPE)?)?;
    t.set("ConsoleCategory", group(lua, CONSOLE_CATEGORY)?)?;
    t.set("ConsoleCommandType", group(lua, CONSOLE_COMMAND_TYPE)?)?;
    t.set("Base64Variant", group(lua, BASE64_VARIANT)?)?;
    t.set("CompressionMethod", group(lua, COMPRESSION_METHOD)?)?;
    t.set(
        "DurationTextBindingProperty",
        group(lua, DURATION_TEXT_BINDING_PROPERTY)?,
    )?;
    t.set("DurationTimeModifier", group(lua, DURATION_TIME_MODIFIER)?)?;
    t.set("FlightPathFaction", group(lua, FLIGHT_PATH_FACTION)?)?;
    t.set("FlightPathState", group(lua, FLIGHT_PATH_STATE)?)?;
    t.set("InputContext", group(lua, INPUT_CONTEXT)?)?;
    t.set("ItemSoundType", group(lua, ITEM_SOUND_TYPE)?)?;
    t.set("ItemTryOnReason", group(lua, ITEM_TRY_ON_REASON)?)?;
    t.set("StatusBarFillStyle", group(lua, STATUS_BAR_FILL_STYLE)?)?;
    t.set(
        "StatusBarInterpolation",
        group(lua, STATUS_BAR_INTERPOLATION)?,
    )?;
    t.set(
        "StatusBarTimerDirection",
        group(lua, STATUS_BAR_TIMER_DIRECTION)?,
    )?;
    t.set("Vocalerrorsounds", group(lua, VOCALERRORSOUNDS)?)?;
    Ok(t)
}

#[cfg(test)]
mod tests {
    use crate::script::{UiScript, UnitState};

    /// The point of the whole module: the constant has to equal what this client's own getter
    /// returns, or the addon's comparison is quietly always-false.
    #[test]
    fn power_types_agree_with_this_clients_unit_power_type() {
        let mut s = UiScript::new().unwrap();
        for (power_type, name) in [(0u8, "Mana"), (1, "Rage"), (2, "Focus"), (3, "Energy")] {
            s.set_unit(
                "target",
                Some(UnitState {
                    exists: true,
                    power_type,
                    ..Default::default()
                }),
            );
            assert!(
                s.eval::<bool>(&format!(
                    r#"return UnitPowerType("target") == Enum.PowerType.{name}"#
                ))
                .unwrap(),
                "Enum.PowerType.{name} must equal the {power_type} UnitPowerType answers"
            );
        }
    }

    /// 4 is happiness here and ComboPoints upstream. Both names resolve to it; the module comment
    /// explains why that is the least-wrong answer, and this pins it so it cannot drift silently.
    #[test]
    fn four_is_both_happiness_and_combo_points() {
        let s = UiScript::new().unwrap();
        assert_eq!(s.eval::<i64>("return Enum.PowerType.Happiness").unwrap(), 4);
        assert_eq!(
            s.eval::<i64>("return Enum.PowerType.ComboPoints").unwrap(),
            4
        );
    }

    #[test]
    fn item_quality_and_class_cover_the_1_12_domain_with_both_spellings() {
        let s = UiScript::new().unwrap();
        // The quality ramp 1.12 itself draws, in order.
        assert_eq!(
            s.eval::<Vec<i64>>(
                "local q = Enum.ItemQuality \
                 return {q.Poor, q.Common, q.Uncommon, q.Rare, q.Epic, q.Legendary, q.Artifact}"
            )
            .unwrap(),
            vec![0, 1, 2, 3, 4, 5, 6]
        );
        // `Standard`/`Good` are the modern enum's own spellings for 1 and 2.
        assert!(s
            .eval::<bool>(
                "return Enum.ItemQuality.Standard == Enum.ItemQuality.Common \
                 and Enum.ItemQuality.Good == Enum.ItemQuality.Uncommon"
            )
            .unwrap());
        assert_eq!(s.eval::<i64>("return Enum.ItemClass.Weapon").unwrap(), 2);
        assert_eq!(s.eval::<i64>("return Enum.ItemClass.Armor").unwrap(), 4);
        assert_eq!(
            s.eval::<i64>("return Enum.ItemClass.Miscellaneous")
                .unwrap(),
            15
        );
    }

    /// An unbuilt group must index to nil, not raise — `Enum.Foo` being nil is a shape addons
    /// guard on, `Enum` itself being nil is what stopped a load.
    #[test]
    fn an_unbuilt_group_is_nil_rather_than_an_error() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<Option<i64>>("return Enum.ItemBind and 1").unwrap(),
            None
        );
    }

    #[test]
    fn the_spell_book_and_overlay_groups_carry_their_documented_numbers() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<Vec<i64>>(
                "local b, t, l = Enum.SpellBookSpellBank, Enum.SpellBookItemType, \
                                 Enum.ScreenLocationType \
                 return {b.Player, b.Pet, t.None, t.Spell, t.FutureSpell, t.PetAction, t.Flyout, \
                         l.Center, l.Bottom, l.TopRight, l.LeftRightOutside}"
            )
            .unwrap(),
            vec![0, 1, 0, 1, 2, 3, 4, 0, 4, 6, 11]
        );
    }

    #[test]
    fn inventory_cursor_and_console_groups_carry_the_documented_values() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<Vec<i64>>(
                "return { Enum.InventoryType.IndexNonEquipType, Enum.InventoryType.IndexCloakType,
                          Enum.InventoryType.Index2HweaponType, Enum.InventoryType.IndexRelicType,
                          Enum.InventoryType.IndexEquipablespellWeaponType,
                          Enum.UICursorType.Default, Enum.UICursorType.Macro,
                          Enum.UICursorType.PerksProgramVendorItem,
                          Enum.ConsoleCategory.Debug, Enum.ConsoleCategory.Default,
                          Enum.ConsoleCategory.None, Enum.ConsoleCommandType.Cvar,
                          Enum.ConsoleCommandType.Command, Enum.ConsoleCommandType.Script }"
            )
            .unwrap(),
            vec![0, 16, 17, 28, 34, 0, 7, 20, 0, 5, 10, 0, 1, 3]
        );
    }
}

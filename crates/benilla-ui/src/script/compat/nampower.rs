//! pepo's nampower v2 compatibility (`docs/ADDON_COMPAT.md`). The original research for this
//! project targeted **namreeb/nampower**, which has no Lua surface at all — its whole effect is one
//! cast-timing rule, already ported in `benilla-app`'s `spell/inflight.rs`. The OctoWoW bundle
//! actually ships **pepo's v2 fork**, which does have a Lua-facing API: a block of `NP_*` CVars
//! (registered in `benilla-app`'s `cvars.rs`) and the version getter here.
//!
//! Upstream moved: `pepopo978/nampower` now 404s, and `brues-code/nampower` — same author as the
//! ClassicAPI this bundle uses — is its live continuation and the source of every documented
//! default in the CVar block.

use mlua::Lua;

/// What `GetNampowerVersion()` reports, as `(major, minor, patch)`.
///
/// **What this number claims, and why it is this number** (the same reasoning
/// `classic_api/mod.rs`'s `CLASSIC_API_VERSION` comment sets out): it is not a version of
/// benilla's code, it is a claim about which nampower *surface* is present, and the installed
/// `NampowerSettings` addon branches on it.
///
/// That addon has exactly one version gate, `Nampower:HasMinimumVersion(2, 8, 6)`, and it guards
/// exactly one setting: `NP_NameplateDistance` (`settings.lua`, the `order = 110` range row).
/// `NP_NameplateDistance` is also the single nampower CVar wired to real behaviour here — every
/// other `NP_*` row is stored-only, because benilla has no spell-queueing system for them to tune.
///
/// **Set to `4.0.0` at the maintainer's explicit request.** The reasoning that previously argued
/// for `2.8.6` is kept below, because it is still the honest technical picture and whoever reads
/// this next should see the trade rather than just the number.
///
/// What the change does and does not do, measured against the installed `NampowerSettings`: that
/// addon has exactly **two** version gates and both are `HasMinimumVersion(2, 8, 6)`
/// (`settings.lua:39` and `:677`) — there is no gate above it. So `4.0.0` unlocks **no additional
/// panel rows** and hides none; the only behavioural difference from `2.8.6` is that the
/// "Pepo Nampower update available" chat notice at `settings.lua:40` stays silent either way,
/// since both satisfy the gate.
///
/// The cost is a claim, not a malfunction: `4.0.0` asserts the spell-queue and buffer machinery of
/// nampower's 4.x line, which this client does **not** implement — benilla has no spell-queueing
/// system, and every `NP_*` CVar except `NP_NameplateDistance` is stored-only for that reason (see
/// `docs/ADDON_COMPAT.md`). An addon that branches on `GetNampowerVersion() >= 4` expecting a queue
/// to tune will find its settings accepted and ignored. Nothing installed does that today.
///
/// The earlier reasoning, preserved: `2.8.6` was the lowest version that still showed the one
/// setting that genuinely works, and no higher — reporting less would hide the only live knob,
/// reporting more would claim machinery that is absent.
///
/// Re-read `HasMinimumVersion`'s call sites before changing this again: the number's whole job is
/// deciding which of that panel's rows a player can see.
const NAMPOWER_VERSION: (i64, i64, i64) = (4, 1, 3);

/// The player's book then the pet's, each numbered 1-based **within its own book**, which is how
/// `GetSpellName(index, bookType)` numbers them and therefore how a slot answered here can be
/// handed back to it. The order is the book's, so the last match on a name is its highest rank.
fn book_slots(
    model: &crate::script::Model,
) -> impl DoubleEndedIterator<
    Item = (
        usize,
        &'static str,
        &crate::script::spellbook::SpellSlotView,
    ),
> {
    let player = model
        .spellbook
        .slots
        .iter()
        .enumerate()
        .map(|(i, s)| (i + 1, "spell", s));
    let pet = model
        .pet_book
        .slots
        .iter()
        .enumerate()
        .map(|(i, s)| (i + 1, "pet", s));
    player.chain(pet)
}

/// nampower's `spellIdentifier`: a spell id, or a name resolved through the player's own book at
/// its highest known rank (the same rule [`GetSpellIdForName`] follows).
fn spell_ident(model: &crate::script::Model, v: Option<&mlua::Value>) -> Option<u32> {
    match v? {
        mlua::Value::Integer(i) => u32::try_from(*i).ok(),
        mlua::Value::Number(n) => {
            let n = *n;
            (n >= 0.0 && n.fract() == 0.0).then_some(n as u32)
        }
        mlua::Value::String(s) => {
            let name = s.to_str().ok()?.to_string();
            // A numeric string is an id, as every other 1.12 getter reads one.
            if let Ok(id) = name.parse::<u32>() {
                return Some(id);
            }
            book_slots(model)
                .filter(|(_, _, slot)| slot.name == name)
                .map(|(_, _, slot)| slot.spell_id)
                .next_back()
        }
        _ => None,
    }
}

pub(in crate::script) fn install(lua: &Lua) -> mlua::Result<()> {
    // GetNampowerVersion() → major, minor, patch. Three numbers, which is what
    // `NampowerSettings`' `HasMinimumVersion` destructures and compares component-wise.
    lua.globals().set(
        "GetNampowerVersion",
        lua.create_function(|_, ()| Ok(NAMPOWER_VERSION))?,
    )?;

    // GetUnitGUID(unit) → the guid as a string, or nil. nampower v3's spelling of the same
    // question ClassicAPI's `UnitGUID` answers, and deliberately the *same body* rather than a
    // second implementation: two verbs naming one fact must never disagree about it, and a GUID
    // from either has to round-trip through `UnitTokenFromGUID` and through SuperWoW's raw-GUID
    // unit tokens, which this plumbing already does.
    //
    // The consumer states the contract: SuperCleveRoidMacros' `CleveRoids.GetGUID`
    // (`Utility.lua:78-83`) comments it "via Nampower GetUnitGUID (v3.0+)" and documents
    // "Returns: normalized GUID string, or nil". Its absence was 11 raises in one session — that
    // helper is on the macro-resolution path, so every affected macro press raised.
    // GetUnitField(unit, field) → a table keyed by **1-based aura slot**. nampower v3+'s window
    // onto the raw `UNIT_FIELD_AURA` block, and the reason it exists is that those slots are
    // STABLE: a 1.12 getter walks the compacted, filtered list, so every index shifts the moment
    // an earlier aura falls off, and a caller cannot key anything on it across frames. pfUI's
    // `libs/libdebuff.lua` is titled "GetUnitField Edition" for exactly that, and gates on
    // `if not GetUnitField then` with a manual-shifting fallback — so its absence was not a raise
    // there, it was silently the worse algorithm. DoiteAuras has no fallback and raised
    // (`Modules/DoitePlayerAuras.lua:97`).
    //
    // Two fields, which is what the two consumers read:
    //   "aura"             → slot → spell id
    //   "auraApplications" → slot → stacks MINUS ONE, the wire's own encoding
    //
    // The minus-one is not a quirk to paper over: the wire byte is `stacks - 1` (an occupied slot
    // always has at least one application), and pfUI reads it back as
    // `(auraApps[auraSlot] or 0) + 1` (`libdebuff.lua:378`). Returning `stacks` here would make
    // every debuff show one stack too many.
    //
    // **Slots are 1-based**, so debuffs are 33..48 — both consumers loop that range literally.
    // benilla's own `AuraState::slot` is the 0-based wire index, so this adds one.
    //
    // The unit is any token `Model::unit` resolves, a raw GUID string included, because pfUI calls
    // it with a guid (`GetDebuffSlotMap(guid)`) and DoiteAuras with `"player"`.
    //
    // **Fidelity note**: this reads the same per-unit aura list every other getter does, which has
    // already dropped auras flagged hidden-from-the-aura-bar and tracking auras
    // (`ui_aura.rs`'s `shown_in_aura_ui`). Those are precisely the ones a debuff tracker does not
    // want, and the slot keying is unaffected — a dropped aura reads nil at its slot rather than
    // shifting its neighbours, which is the property the verb is for.
    lua.globals().set(
        "GetUnitField",
        lua.create_function(|lua, (token, field): (Option<String>, Option<String>)| {
            let Some(field) = field else {
                return Ok(mlua::Value::Nil);
            };
            let applications = match field.as_str() {
                "aura" => false,
                "auraApplications" => true,
                // Any other field: nothing, rather than an empty table that would read as
                // "this unit has no auras" to a caller that checked the wrong name.
                _ => return Ok(mlua::Value::Nil),
            };
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            let Some(token) = token else {
                return Ok(mlua::Value::Nil);
            };
            // The aura map is keyed by token, so a raw GUID — which pfUI passes
            // (`GetDebuffSlotMap(guid)`) — is folded back to whichever token names that unit now.
            // Tried as a token FIRST, so the everyday `"player"`/`"target"` call costs no walk.
            let list = model.auras.get(&token).or_else(|| {
                model
                    .unit(&token)
                    .filter(|u| u.guid != 0)
                    .and_then(|u| model.token_for_guid(u.guid))
                    .and_then(|t| model.auras.get(t))
            });
            // **A unit this client knows always answers a TABLE**, empty when it carries no
            // auras — nil is reserved for a unit it does not know. The reference reads a
            // descriptor block that exists for every streamed unit and is simply full of zeros,
            // so "no auras" is an empty answer, not a missing one. The consumers depend on the
            // distinction in opposite directions: pfUI guards (`if not auras then return nil end`)
            // but DoiteAuras indexes straight into it (`auraSpellIds[i]`, and `auraStacks[i] + 1`
            // right after), so a nil for a buff-less player raised there — which it did, at
            // `DoitePlayerAuras.lua:109`, the moment the player stood with nothing on them.
            if list.is_none() && model.unit(&token).is_none() {
                return Ok(mlua::Value::Nil);
            }
            let out = lua.create_table()?;
            for a in list.map(Vec::as_slice).unwrap_or(&[]) {
                let slot = i64::from(a.slot) + 1;
                let value = if applications {
                    i64::from(a.count.saturating_sub(1))
                } else {
                    i64::from(a.spell_id)
                };
                out.set(slot, value)?;
            }
            Ok(mlua::Value::Table(out))
        })?,
    )?;

    // GetSpellRecField(spellID, field) → one column of nampower's `SpellRec`, its view of a
    // `Spell.dbc` row. **Partial by construction**, and the partiality is the honest part: this
    // client reaches a spell's name, rank and icon path and nothing else of that row, so the
    // columns it cannot answer are **nil rather than a plausible number**. DoiteAuras reads four —
    // `name`, `stackAmount`, `manaCost`, `spellIconID` — and guards the three that are not names
    // (`manaCost and manaCost > 0`; `maxStacks == 0`, which nil simply fails), so a nil there
    // costs it its max-stack display and nothing more. Inventing a 0 would be worse: `manaCost`
    // 0 reads as "free", and its Clearcasting rule turns on exactly that test.
    //
    // `spellIconID` is answered: `SpellDisplay::icon_id` carries the raw column beside the path
    // it resolves to, and `GetSpellIconTexture` below resolves it back.
    lua.globals().set(
        "GetSpellRecField",
        lua.create_function(|lua, (spell_id, field): (Option<u32>, Option<String>)| {
            let (Some(spell_id), Some(field)) = (spell_id, field) else {
                return Ok(mlua::Value::Nil);
            };
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            let Some(d) = crate::script::spellbook::spell_display(&model, spell_id) else {
                return Ok(mlua::Value::Nil);
            };
            let text = |v: Option<String>| -> mlua::Result<mlua::Value> {
                Ok(v.and_then(|t| lua.create_string(&t).ok())
                    .map_or(mlua::Value::Nil, mlua::Value::String))
            };
            match field.as_str() {
                "name" => text(Some(d.name)),
                // The rank subtext, under both spellings upstream uses for it.
                "rank" | "nameSubtext" => text(Some(d.rank.unwrap_or_default())),
                // The `SpellIcon.dbc` row id, which the caller hands straight to
                // `GetSpellIconTexture`. 0 means the spell has no icon row, and the caller's own
                // `iconId > 0` gate reads that correctly, so it is answered rather than withheld.
                "spellIconID" => Ok(model
                    .spell_mechanic_probe
                    .as_ref()
                    .and_then(|probe| probe(spell_id))
                    .map_or(mlua::Value::Nil, |e| {
                        mlua::Value::Integer(i64::from(e.icon_id))
                    })),
                _ => Ok(mlua::Value::Nil),
            }
        })?,
    )?;

    // `GetSpellNameAndRankForId(spellID)` -> name, rank. DoiteAuras' hardest-leaned-on nampower
    // call (18 sites): every aura it tracks by id resolves its label through this before falling
    // back to a 200-slot spellbook scan. Both values come off the same `Spell.dbc` display row
    // `GetSpellRecField` reads, so the two can never disagree. An id with no row answers nothing,
    // not an empty string, so the caller's `if name then` fallback still fires.
    lua.globals().set(
        "GetSpellNameAndRankForId",
        lua.create_function(|lua, spell_id: Option<u32>| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            let found = spell_id.and_then(|id| crate::script::spellbook::spell_display(&model, id));
            Ok(match found {
                Some(d) => (Some(d.name), Some(d.rank.unwrap_or_default())),
                None => (None, None),
            })
        })?,
    )?;

    // `GetSpellIdForName(name)` -> spellID, and `GetSpellSlotTypeIdForName(name)` -> slot,
    // bookType. The player's own book is the only name->id source this client has: `Spell.dbc` is
    // keyed by id, and a sweep of the whole table would answer with whichever rank happened to
    // sort first, for a spell the player may not even know. Both answer the **highest** rank
    // known, which is what naming a spell means everywhere else in this API — `CastSpellByName`
    // included.
    lua.globals().set(
        "GetSpellIdForName",
        lua.create_function(|lua, name: Option<String>| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            Ok(name.and_then(|name| {
                book_slots(&model)
                    .filter(|(_, _, s)| s.name == name)
                    .map(|(_, _, s)| s.spell_id)
                    .next_back()
            }))
        })?,
    )?;

    lua.globals().set(
        "GetSpellSlotTypeIdForName",
        lua.create_function(|lua, name: Option<String>| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            let hit = name.and_then(|name| {
                book_slots(&model)
                    .filter(|(_, _, s)| s.name == name)
                    .map(|(i, book, _)| (i, book))
                    .next_back()
            });
            // The caller's gate is `slot > 0 and (bookType == "spell" or bookType == "pet")`, so
            // a miss has to answer nothing rather than slot 0 in a named book.
            Ok(match hit {
                Some((i, book)) => (Some(i), Some(book)),
                None => (None, None),
            })
        })?,
    )?;

    // `IsPassiveSpell(index, bookType)` -> 1 or nil, indexed the way `GetSpellName` is rather
    // than by id (DoiteAuras passes the pair straight through from its book walk, and notes in
    // its own comment that it is unsure of the signature — this is the one it calls with). 1.12
    // has no such global of its own; the passive bit is `SPELL_ATTR_PASSIVE`, already carried on
    // every book slot for the grayed name the spellbook draws.
    lua.globals().set(
        "IsPassiveSpell",
        lua.create_function(|lua, (index, book): (Option<usize>, Option<String>)| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            let want = book.unwrap_or_else(|| "spell".to_string());
            let passive = index.is_some_and(|index| {
                book_slots(&model)
                    .any(|(i, b, s)| i == index && b.eq_ignore_ascii_case(&want) && s.passive)
            });
            Ok(passive.then_some(1u32))
        })?,
    )?;

    // `GetSpellDuration(spellID[, ignoreModifiers])` -> ms. Upstream: the channel length for a
    // channelled spell, the first aura effect's length otherwise; 0 for a spell with no duration,
    // nil for an id that is not a spell. The number is `SpellDuration.dbc`'s, through the same
    // reader that answers nampower's `SPELL_START_*` `arg7` ([`ui_cast_events::aura_duration_ms`]),
    // so the event and the query can never disagree.
    //
    // `ignoreModifiers` is accepted and ignored, which costs nothing here: it asks for the *base*
    // duration, and the base is all this client has — `spell/mods.rs` stores the server's
    // `SPELLMOD_DURATION` cells but has no reader for them, so neither arm folds a talent in.
    lua.globals().set(
        "GetSpellDuration",
        lua.create_function(
            |lua, (spell_id, _ignore_modifiers): (Option<u32>, Option<mlua::Value>)| {
                let model = lua
                    .app_data_ref::<crate::script::Model>()
                    .expect("model app_data");
                let Some(id) = spell_id else {
                    return Ok(None);
                };
                // `None` only for an id no spell owns, as upstream spells it: a real spell whose
                // length this client cannot state answers 0, which the caller reads as "no duration"
                // and falls back on. Collapsing the two would make every unknown id look permanent.
                Ok(model
                    .spell_mechanic_probe
                    .as_ref()
                    .and_then(|probe| probe(id))
                    .map(|d| d.duration_ms))
            },
        )?,
    )?;

    // `GetPlayerAuraDuration(auraSlot)` -> spellID, durationMs, expirationTimeMs.
    //
    // The slot is the **raw 0-based** one (0..31 buffs, 32..47 debuffs), as upstream documents it
    // and as `SuperCleveRoidMacros/NampowerAPI.lua:3327-3333` reads it. That is deliberately not
    // `GetUnitField`'s numbering, which is 1-based: the two are different APIs with different
    // conventions, and matching them to each other would break both callers.
    //
    // Milliseconds on both numbers, and the expiration is on `GetTime()`'s clock — the same pair
    // `UnitBuff`'s duration path carries, scaled.
    lua.globals().set(
        "GetPlayerAuraDuration",
        lua.create_function(|lua, slot: Option<u32>| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            let Some(slot) = slot else {
                return Ok((None, None, None));
            };
            // An empty slot answers nothing at all: the consumer counts occupied slots by walking
            // 0..47 and testing `spellId and spellId > 0`.
            let ms = |secs: f64| (secs * 1000.0).max(0.0) as u32;
            // `AuraState::slot` is stored 1-based, the numbering `GetUnitField` reports; this
            // verb's argument is the raw 0-based one, so the two differ by exactly this step.
            let found = slot.checked_add(1).and_then(|want| {
                model
                    .auras
                    .get("player")
                    .and_then(|list| list.iter().find(|a| u32::from(a.slot) == want))
            });
            Ok(match found {
                Some(a) => (
                    Some(a.spell_id),
                    Some(ms(a.duration)),
                    Some(ms(a.expiration_time)),
                ),
                None => (None, None, None),
            })
        })?,
    )?;

    // `IsSpellUsable(spellID|name)` -> usable, oom and `IsSpellInRange(spellID|name[, unit])`.
    //
    // Both read the live map `ui_action::state`'s feed pushes, which is the reference's own usable
    // walk (`0x6e3d60`) and range verdict (`0x4e56f0`) — the same computation the action bar greys
    // its buttons with, so a spell on a bar and the same spell asked for here cannot disagree.
    //
    // **Only the player's own book answers**, which is upstream's stated contract ("nil on error
    // (spell not in spellbook)"). A name resolves through the book as `GetSpellIdForName` does,
    // highest rank first.
    //
    // Why these two matter more than a missing-global warning: DoiteAuras' `_SafeSpellUsable`
    // returns `1, 0` — usable, not out of power — when `IsSpellUsable` is absent, so every
    // usability condition passed and an aura gated on one showed **always**.
    lua.globals().set(
        "IsSpellUsable",
        lua.create_function(|lua, ident: Option<mlua::Value>| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            let Some(found) = spell_ident(&model, ident.as_ref()).and_then(|id| {
                model
                    .spell_usable
                    .get(&id)
                    .copied()
                    .map(|u| (u.usable, u.out_of_power))
            }) else {
                return Ok((None, None));
            };
            // 1/nil, never a boolean: `_SafeSpellUsable` hands the pair straight back to callers
            // that test it numerically.
            Ok((found.0.then_some(1u32), Some(u32::from(found.1))))
        })?,
    )?;

    lua.globals().set(
        "IsSpellInRange",
        lua.create_function(
            |lua, (ident, unit): (Option<mlua::Value>, Option<String>)| {
                let model = lua
                    .app_data_ref::<crate::script::Model>()
                    .expect("model app_data");
                // The feed measures against the **current target**, as the action bar's own range
                // light does. A caller naming any other unit gets nil rather than the target's
                // answer wearing another unit's name — upstream defaults the argument to "target",
                // and that default is the case this can answer honestly.
                let asked = unit.unwrap_or_else(|| "target".to_string());
                if !model
                    .unit(&asked)
                    .zip(model.unit("target"))
                    .is_some_and(|(a, b)| a.guid != 0 && a.guid == b.guid)
                {
                    return Ok(None);
                }
                Ok(spell_ident(&model, ident.as_ref())
                    .and_then(|id| model.spell_usable.get(&id))
                    .and_then(|u| u.in_range)
                    .map(u32::from))
            },
        )?,
    )?;

    // `GetAmmo()` -> ammoItemID, totalCount. The equipped ammo slot is the doll's slot 0, whose
    // `count` the app already sums across the bags (quivers included) for the low-ammo alert, so
    // this is the same total the reference's own counter shows. Empty answers nothing, not 0 —
    // upstream's wrapper documents "(or nil, nil if unavailable)".
    lua.globals().set(
        "GetAmmo",
        lua.create_function(|lua, ()| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            Ok(match model.inventory_slots[0].as_ref() {
                Some(a) if a.item_id != 0 => (Some(a.item_id), Some(a.count)),
                _ => (None, None),
            })
        })?,
    )?;

    // `GetItemSpell(itemID)` -> spellName, spellRank: the item's **Use:** spell, which is what the
    // caller is really asking ("does this item do something when clicked"). Triggers 0 and 5 are
    // the two "Use:" spellings in the wire data; an equip or proc spell (1, 2) is deliberately not
    // answered, or DoiteAuras would read every stat trinket as an activatable.
    lua.globals().set(
        "GetItemSpell",
        lua.create_function(|lua, item_id: Option<u32>| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            let found = item_id
                .and_then(|id| model.item_templates.get(&id))
                .and_then(|v| {
                    v.spell_triggers
                        .iter()
                        .find(|&&(trigger, spell, _)| matches!(trigger, 0 | 5) && spell != 0)
                })
                .and_then(|&(_, spell, _)| crate::script::spellbook::spell_display(&model, spell));
            Ok(match found {
                Some(d) => (Some(d.name), Some(d.rank.unwrap_or_default())),
                None => (None, None),
            })
        })?,
    )?;

    // `GetSpellIconTexture(spellIconID)` -> the icon's MPQ path. The pair's other half: a caller
    // reads `GetSpellRecField(id, "spellIconID")` and resolves it here, which is how an addon
    // draws an icon for a spell the player does not know (and so has no spellbook slot to read a
    // texture from). The argument is a `SpellIcon.dbc` row id, **not** a spell id.
    lua.globals().set(
        "GetSpellIconTexture",
        lua.create_function(|lua, icon_id: Option<u32>| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            Ok(icon_id
                .filter(|&id| id != 0)
                .and_then(|id| model.spell_icon_probe.as_ref().and_then(|probe| probe(id))))
        })?,
    )?;

    lua.globals().set(
        "GetUnitGUID",
        lua.create_function(|lua, token: Option<String>| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            Ok(token
                .as_deref()
                .and_then(|t| model.unit(t))
                .filter(|u| u.guid != 0)
                .map(|u| crate::script::unit::guid_token(u.guid)))
        })?,
    )
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// The length comes off the same reader `SPELL_START_*`'s `arg7` uses, and keeps upstream's
    /// three-way answer: nil for an id that is not a spell, 0 for a spell this client cannot
    /// state a length for, the milliseconds otherwise. Collapsing the first two would make every
    /// unknown id look permanent to a tracker.
    #[test]
    fn spell_duration_tells_no_duration_apart_from_no_such_spell() {
        let mut s = UiScript::new().unwrap();
        let extras = |duration_ms: u32| crate::script::SpellDbcExtras {
            mechanic: 0,
            mechanic_name: None,
            effect_mechanics: [0; 3],
            mana_cost: 0,
            power_type: 0,
            duration_ms,
            icon_id: 0,
        };
        s.set_spell_mechanic_probe(Box::new(move |id| match id {
            // Battle Shout: two minutes.
            6673 => Some(extras(120_000)),
            // A real spell whose length this client will not state (permanent, or level-scaled).
            2457 => Some(extras(0)),
            _ => None,
        }));
        assert_eq!(
            s.eval::<u32>("return GetSpellDuration(6673)").unwrap(),
            120_000
        );
        assert_eq!(s.eval::<u32>("return GetSpellDuration(2457)").unwrap(), 0);
        assert!(s
            .eval::<bool>("return GetSpellDuration(999999) == nil")
            .unwrap());
        // The second argument asks for the base duration, which is all this client holds; it is
        // accepted rather than refused so the caller's two-arg form does not raise.
        assert_eq!(
            s.eval::<u32>("return GetSpellDuration(6673, 1)").unwrap(),
            120_000
        );
    }

    /// The raw 0-based slot, which is **not** `GetUnitField`'s 1-based numbering: upstream
    /// documents 0..31 as buffs and 32..47 as debuffs, and the consumer walks exactly those
    /// ranges counting slots where the first return is a spell id.
    #[test]
    fn player_aura_duration_reads_the_raw_zero_based_slot() {
        let mut s = UiScript::new().unwrap();
        let aura = |spell_id: u32, slot: u8, duration: f64, expiration_time: f64| {
            crate::script::AuraState {
                spell_id,
                slot,
                duration,
                expiration_time,
                helpful: slot <= 32,
                count: 1,
                ..Default::default()
            }
        };
        // 1-based slot 1 is raw 0; 1-based 33 is raw 32, the first debuff.
        s.set_auras(
            "player",
            Some(vec![
                aura(6673, 1, 120.0, 1_500.0),
                aura(589, 33, 18.0, 1_400.0),
            ]),
        );

        let buff: String = s
            .eval(
                "local id, dur, exp = GetPlayerAuraDuration(0) \
                 return id .. \"|\" .. dur .. \"|\" .. exp",
            )
            .unwrap();
        assert_eq!(buff, "6673|120000|1500000", "milliseconds on both numbers");

        let debuff: u32 = s.eval("return GetPlayerAuraDuration(32)").unwrap();
        assert_eq!(debuff, 589, "raw 32 is the first debuff, 1-based 33");

        // An empty slot answers nothing, which is how the consumer counts occupied ones.
        assert!(s
            .eval::<bool>("return GetPlayerAuraDuration(5) == nil")
            .unwrap());
        assert!(s
            .eval::<bool>("return GetPlayerAuraDuration(47) == nil")
            .unwrap());
    }

    /// `IsSpellUsable` answers the feed's pair as 1/nil and 1/0, never booleans: DoiteAuras'
    /// `_SafeSpellUsable` hands both straight back to callers that test them numerically. A spell
    /// outside the player's own book answers nothing at all, which is upstream's stated contract
    /// and the signal the caller's fallback waits for.
    #[test]
    fn spell_usable_answers_the_live_pair_and_nil_outside_the_book() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book());
        let u = |usable, out_of_power| crate::script::SpellUsable {
            usable,
            out_of_power,
            in_range: None,
        };
        s.set_spell_usable(
            [(6673, u(true, false)), (20252, u(false, true))]
                .into_iter()
                .collect(),
        );

        assert_eq!(s.eval::<u32>("return IsSpellUsable(6673)").unwrap(), 1);
        let oom: String = s
            .eval("local a, b = IsSpellUsable(20252) return tostring(a) .. \"|\" .. tostring(b)")
            .unwrap();
        assert_eq!(oom, "nil|1", "unusable, and the power gate is why");
        // A name resolves through the book, highest rank first — rank 2 of Battle Shout.
        assert!(s
            .eval::<bool>("return IsSpellUsable(\"Battle Shout\") == nil")
            .unwrap());
        // ...and an id the feed has never seen is nil on both returns.
        assert!(s
            .eval::<bool>("local a, b = IsSpellUsable(999999) return a == nil and b == nil")
            .unwrap());
    }

    /// The range feed measures against the current target, so naming any other unit answers nil
    /// rather than quoting the target's distance under someone else's name.
    #[test]
    fn spell_in_range_answers_only_for_the_unit_it_measured() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book());
        s.set_spell_usable(
            [(
                20252,
                crate::script::SpellUsable {
                    usable: true,
                    out_of_power: false,
                    in_range: Some(true),
                },
            )]
            .into_iter()
            .collect(),
        );
        let unit = |guid: u64| crate::script::UnitState {
            guid,
            ..Default::default()
        };
        s.set_unit("target", Some(unit(0x1234)));
        s.set_unit("focus", Some(unit(0x9999)));

        assert_eq!(
            s.eval::<u32>("return IsSpellInRange(20252, \"target\")")
                .unwrap(),
            1
        );
        // The default argument is "target", as upstream's wrapper defaults it.
        assert_eq!(s.eval::<u32>("return IsSpellInRange(20252)").unwrap(), 1);
        assert!(
            s.eval::<bool>("return IsSpellInRange(20252, \"focus\") == nil")
                .unwrap(),
            "a unit the feed did not measure is nil, not the target's answer"
        );
    }

    /// A two-rank book with a pet spell beside it, the shape the index helpers are asked about.
    fn book() -> crate::script::spellbook::SpellBookState {
        use crate::script::spellbook::{SpellBookState, SpellSlotView};
        let slot = |spell_id: u32, name: &str, rank: &str, passive: bool| SpellSlotView {
            spell_id,
            name: name.into(),
            rank: Some(rank.into()),
            passive,
            ..Default::default()
        };
        SpellBookState {
            tabs: Vec::new(),
            slots: vec![
                slot(6673, "Battle Shout", "Rank 1", false),
                slot(5242, "Battle Shout", "Rank 2", false),
                slot(20252, "Intercept", "Rank 1", false),
                slot(2457, "Battle Stance", "Passive", true),
            ],
        }
    }

    /// Name and rank off one id, the pair DoiteAuras labels every tracked aura with.
    #[test]
    fn a_spell_id_answers_its_name_and_rank_together() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book());
        let got: String = s
            .eval(
                "local n, r = GetSpellNameAndRankForId(5242) return tostring(n) .. \"|\" .. tostring(r)",
            )
            .unwrap();
        assert_eq!(got, "Battle Shout|Rank 2");
        // An id the player has no row for answers nothing, so the caller's fallback still runs.
        let miss: bool = s
            .eval("return GetSpellNameAndRankForId(999999) == nil")
            .unwrap();
        assert!(miss, "no row is nil, not an empty string");
    }

    /// Naming a spell means its highest known rank, as it does for `CastSpellByName`.
    #[test]
    fn a_name_resolves_to_the_highest_rank_the_player_knows() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book());
        assert_eq!(
            s.eval::<u32>("return GetSpellIdForName(\"Battle Shout\")")
                .unwrap(),
            5242,
            "rank 2, not the rank 1 that sits earlier in the book"
        );
        let slot: String = s
            .eval(
                "local i, b = GetSpellSlotTypeIdForName(\"Battle Shout\") \
                 return tostring(i) .. \"|\" .. tostring(b)",
            )
            .unwrap();
        assert_eq!(slot, "2|spell", "1-based within its own book, and named");
    }

    /// The caller's gate is `slot and slot > 0 and (bookType == "spell" or bookType == "pet")`,
    /// so an unknown name has to answer nothing rather than slot 0 in a named book.
    #[test]
    fn an_unknown_name_answers_nothing_rather_than_a_zero_slot() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book());
        let both_nil: bool = s
            .eval(
                "local i, b = GetSpellSlotTypeIdForName(\"Not A Spell\") \
                 return i == nil and b == nil",
            )
            .unwrap();
        assert!(both_nil);
        assert!(s
            .eval::<bool>("return GetSpellIdForName(\"Not A Spell\") == nil")
            .unwrap());
    }

    /// `IsPassiveSpell` is indexed like `GetSpellName`, not by id, and answers 1 or nil.
    #[test]
    fn passive_is_answered_by_book_index_not_by_id() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book());
        assert_eq!(
            s.eval::<u32>("return IsPassiveSpell(4, \"spell\")")
                .unwrap(),
            1
        );
        assert!(s
            .eval::<bool>("return IsPassiveSpell(1, \"spell\") == nil")
            .unwrap());
        // The book name is part of the key: slot 4 of the pet book is not slot 4 of the player's.
        assert!(s
            .eval::<bool>("return IsPassiveSpell(4, \"pet\") == nil")
            .unwrap());
        // Out of range is nil, never a panic on the index.
        assert!(s
            .eval::<bool>("return IsPassiveSpell(99, \"spell\") == nil")
            .unwrap());
    }

    /// `GetUnitField`, in the shape its two consumers read. pfUI's `GetDebuffSlotMap`
    /// (`libs/libdebuff.lua:353-380`) is transcribed here, because a slot-keyed table is only
    /// correct relative to the loop that walks it: debuffs at **1-based 33..48**, and the stack
    /// count recovered as `(auraApplications[slot] or 0) + 1`.
    #[test]
    fn get_unit_field_answers_stable_one_based_slots_in_the_consumers_shape() {
        let mut s = UiScript::new().unwrap();
        let aura = |spell_id: u32, slot: u8, count: u8| crate::script::AuraState {
            spell_id,
            name: Some(format!("Spell{spell_id}")),
            count,
            helpful: slot < 32,
            slot,
            ..Default::default()
        };
        // Two debuffs with a GAP between them, which is the property the verb exists for: slot 35
        // staying 35 when slot 34 is empty is what a 1.12 compacted getter cannot express.
        s.set_auras(
            "target",
            Some(vec![
                aura(1715, 32, 1),  // -> 1-based 33
                aura(11198, 34, 3), // -> 1-based 35, three stacks
                aura(1126, 0, 1),   // a buff, 1-based slot 1
            ]),
        );
        s.set_unit(
            "target",
            crate::script::UnitState {
                exists: true,
                guid: 0x0000_0000_dead_beef,
                ..Default::default()
            }
            .into(),
        );

        // pfUI's own loop.
        s.run(
            r#"
            function SlotMap(unit)
                local auras = GetUnitField(unit, "aura")
                if not auras then return "NO TABLE" end
                local apps = GetUnitField(unit, "auraApplications")
                local out = {}
                for slot = 33, 48 do
                    local spellId = auras[slot]
                    if spellId and spellId > 0 then
                        local stacks = (apps and apps[slot] or 0) + 1
                        table.insert(out, slot .. ":" .. spellId .. "x" .. stacks)
                    end
                end
                return table.concat(out, " ")
            end
        "#,
        )
        .unwrap();

        assert_eq!(
            s.eval::<String>(r#"return SlotMap("target")"#).unwrap(),
            "33:1715x1 35:11198x3",
            "1-based slots, the gap preserved, and stacks recovered through the +1"
        );
        // The buff half lives below 33 and is untouched by that loop.
        assert_eq!(
            s.eval::<i64>(r#"return GetUnitField("target", "aura")[1]"#)
                .unwrap(),
            1126
        );
        // pfUI passes a raw GUID, DoiteAuras passes "player": both must resolve.
        assert_eq!(
            s.eval::<String>(r#"return SlotMap(UnitGUID("target"))"#)
                .unwrap(),
            "33:1715x1 35:11198x3",
            "a raw guid folds back to the token the aura map is keyed by"
        );
        // An unknown field answers nothing, never an empty table — which a caller would read as
        // "this unit has no auras".
        assert!(s
            .eval::<Option<mlua::Table>>(r#"return GetUnitField("target", "nope")"#)
            .unwrap()
            .is_none());
        assert!(s
            .eval::<Option<mlua::Table>>(r#"return GetUnitField("focus", "aura")"#)
            .unwrap()
            .is_none());
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    /// A unit with **no auras at all** answers an empty table, never nil. DoiteAuras indexes the
    /// result straight away — `auraSpellIds[i]`, then `auraStacks[i] + 1` — with no guard
    /// (`Modules/DoitePlayerAuras.lua:96-110`), so a nil raised the instant the player stood with
    /// nothing on them. Its own loop is transcribed here, because that is the code the shape has
    /// to satisfy.
    #[test]
    fn a_unit_with_no_auras_answers_an_empty_table_not_nil() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "player",
            crate::script::UnitState {
                exists: true,
                guid: 0x0000_0000_0000_0001,
                ..Default::default()
            }
            .into(),
        );
        // Known unit, no auras pushed at all.
        s.run(
            r#"
            function Sweep()
                local ids = GetUnitField("player", "aura")
                local apps = GetUnitField("player", "auraApplications")
                local n = 0
                for i = 1, 32 do
                    local spellId = ids[i]
                    if spellId and spellId ~= 0 then n = n + apps[i] + 1 end
                end
                return n
            end
        "#,
        )
        .unwrap();
        assert_eq!(
            s.eval::<i64>("return Sweep()").unwrap(),
            0,
            "the consumer's own loop must survive a buff-less player"
        );

        // An empty list pushed explicitly is the same answer.
        s.set_auras("player", Some(vec![]));
        assert_eq!(s.eval::<i64>("return Sweep()").unwrap(), 0);

        // Still nil for a unit this client does not know — pfUI's `if not auras` leg.
        assert!(s
            .eval::<Option<mlua::Table>>(r#"return GetUnitField("party3", "aura")"#)
            .unwrap()
            .is_none());
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    /// `GetSpellRecField`: the columns this client has, and **nil for the ones it does not** —
    /// asserted, because a plausible zero is worse than nothing here (DoiteAuras' Clearcasting
    /// rule turns on `manaCost > 0`, so a fabricated 0 would silently disable it).
    #[test]
    fn get_spell_rec_field_answers_what_it_has_and_nil_for_what_it_does_not() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(crate::script::SpellBookState {
            slots: vec![crate::script::SpellSlotView {
                spell_id: 133,
                name: "Fireball".into(),
                rank: Some("Rank 1".into()),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert_eq!(
            s.eval::<String>(r#"return GetSpellRecField(133, "name")"#)
                .unwrap(),
            "Fireball"
        );
        assert_eq!(
            s.eval::<String>(r#"return GetSpellRecField(133, "rank")"#)
                .unwrap(),
            "Rank 1"
        );
        for absent in ["stackAmount", "manaCost", "spellIconID", "whatever"] {
            assert!(
                s.eval::<Option<i64>>(&format!(r#"return GetSpellRecField(133, "{absent}")"#))
                    .unwrap()
                    .is_none(),
                "{absent} must be nil, not a fabricated number"
            );
        }
        // DoiteAuras' own guards, run against the verb: both must survive the nil.
        assert_eq!(
            s.eval::<String>(
                r#"local m = GetSpellRecField(133, "manaCost")
                   if m and m > 0 then return "spent" else return "guarded" end"#
            )
            .unwrap(),
            "guarded"
        );
        assert!(s
            .eval::<Option<i64>>(r#"return GetSpellRecField(999999, "name")"#)
            .unwrap()
            .is_none());
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    /// `GetUnitGUID` must answer exactly what `UnitGUID` does: they name one fact, and a GUID from
    /// either has to round-trip through `UnitTokenFromGUID`. Asserted as equality between the two
    /// rather than against a literal, so the pair cannot drift if the token format ever changes.
    #[test]
    fn get_unit_guid_is_the_same_answer_unit_guid_gives() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "target",
            crate::script::UnitState {
                exists: true,
                name: Some("Small Crag Boar".into()),
                guid: 0x0000_0000_dead_f00d,
                ..Default::default()
            }
            .into(),
        );
        assert_eq!(
            s.eval::<String>(r#"return GetUnitGUID("target")"#).unwrap(),
            s.eval::<String>(r#"return UnitGUID("target")"#).unwrap(),
            "two spellings, one fact"
        );
        assert_eq!(
            s.eval::<String>(r#"return UnitTokenFromGUID(GetUnitGUID("target"))"#)
                .unwrap(),
            "target",
            "and it round-trips, which is what callers key tables on"
        );
        // A token naming nothing is nil, not an error: the consumer does `if guid then`.
        assert!(s
            .eval::<Option<String>>(r#"return GetUnitGUID("focus")"#)
            .unwrap()
            .is_none());
        assert!(s
            .eval::<Option<String>>("return GetUnitGUID()")
            .unwrap()
            .is_none());
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    #[test]
    fn get_nampower_version_returns_three_numbers() {
        let s = UiScript::new().unwrap();
        // Asserted against the constant, not a literal: the *value* is a maintainer decision that
        // has changed once already (2.8.6 → 4.0.0) and may change again, so pinning the digits here
        // would make the test a second place to edit rather than a check on anything. What is worth
        // pinning is the shape — three numbers — and the floor below, which is the only thing the
        // installed addon's gate actually depends on.
        assert_eq!(
            s.eval::<(i64, i64, i64)>("return GetNampowerVersion()")
                .unwrap(),
            super::NAMPOWER_VERSION
        );
        assert_eq!(
            s.arity("GetNampowerVersion()").unwrap(),
            3,
            "HasMinimumVersion destructures exactly three"
        );
        // The floor that matters, independent of the chosen number: `NampowerSettings`' only gate
        // is `HasMinimumVersion(2, 8, 6)`, and dropping below it would hide
        // `NP_NameplateDistance` — the one nampower CVar wired to real behaviour here.
        assert!(
            super::NAMPOWER_VERSION >= (2, 8, 6),
            "whatever version is claimed, it must still clear the addon's 2.8.6 gate"
        );
    }

    /// The installed addon's own gate, reproduced: `HasMinimumVersion(2, 8, 6)` must pass, because
    /// it is what reveals `NP_NameplateDistance` — the one nampower CVar wired to real behaviour.
    #[test]
    fn the_addons_own_version_gate_passes_for_the_one_live_setting() {
        let s = UiScript::new().unwrap();
        let gate = r#"
            local function HasMinimumVersion(major, minor, patch)
                if GetNampowerVersion then
                    local iMajor, iMinor, iPatch = GetNampowerVersion()
                    if iMajor > major then return true
                    elseif iMajor == major and iMinor > minor then return true
                    elseif iMajor == major and iMinor == minor and iPatch >= patch then return true
                    end
                end
                return false
            end
            return HasMinimumVersion(2, 8, 6)
        "#;
        assert!(
            s.eval::<bool>(gate).unwrap(),
            "the NP_NameplateDistance gate must open — it is the only live nampower knob"
        );
    }
}

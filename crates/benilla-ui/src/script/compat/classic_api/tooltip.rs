//! ClassicAPI's `GameTooltip` extensions: widget **methods** on the GameTooltip class table, so
//! nothing here goes in a `C_*` table. Same mechanism `frame.rs` documents — the per-kind
//! metatable links the method table rather than copying it, so a late install from `compat/`
//! reaches every tooltip. Signatures are from the upstream repo's own `docs/API.md` (fetched
//! 2026-10-05).
//!
//! The valuable half of this namespace is the **reader** family — `GetItem`, `GetSpell`, `HasItem`,
//! `HasSpell`, `GetUnit`, `GetUnitGUID`, `HasUnit`, `GetOwner`, `IsEquippedItem` — because addons
//! constantly ask "what is this tooltip showing?" to decide whether to annotate it. 1.12 keeps the
//! same facts (the reference holds the item id at `tooltip+0x398`) but exposes no getter, so
//! nothing in this client read them until now: `TooltipState::subject` is new state, recorded by
//! the one item renderer (`tooltip_item/render.rs`'s `render_view`) and the one spell renderer
//! (`tooltip_spell.rs`'s `render_spell`) that every `Set*Item`/`Set*Spell` verb funnels through,
//! and cleared with the content. Recording it at those two points rather than at each of the ~16
//! verbs is why `SetBagItem`, `SetMerchantItem`, `SetLootItem`, `SetHyperlink` and the rest all
//! answer `GetItem` without each needing its own wiring.
//!
//! `GetUnit`/`HasUnit` read `TooltipState::unit_token`, which the stock `SetUnit` already kept.
//!
//! The same subject picks ClassicAPI's `OnTooltipSetItem`/`OnTooltipSetSpell`/`OnTooltipSetUnit`/
//! `OnTooltipSetGameObject`, fired by the tail every content verb ends in
//! (`tooltip::show_or_hide_empty`), so a hook reads these getters off finished lines; the aura
//! builder records its spell for `GetSpell` and fires no script, as the upstream documents.
//!
//! `GetUnitGUID` **reverses this file's earlier decision not to build it**, and the reversal is
//! about the *mechanism*, not about the objection. The objection was right and still is: a unit
//! token is resolved against the live snapshots per call, and re-resolving the stored token at read
//! time would answer for whatever the token names *now* — right most of the time and silently
//! wrong exactly when it matters, because a `"mouseover"` tooltip routinely outlives its
//! mouseover. What changed is that the guid is now **recorded beside the token when `SetUnit` ran**
//! (`TooltipState::unit_guid`, written by `tooltip_unit.rs`'s `set_live_token`), so the getter
//! hands back a set-time fact and never resolves anything. That is the modern getter's actual
//! promise — "the guid of the unit this tooltip is showing" — and the stale-token case is now the
//! one it is *most* correct about: the guid still names the unit the lines on screen describe.
//! Built because the absence cost 14 errors in one play session (pfUI's `modules/tooltip.lua:81`
//! is on the tooltip's own `OnShow`, so it fires on every unit hover).
//!
//! `GetGameObject`/`HasGameObject` **reverse this file's other "not built" note** on the same
//! mechanism and for a larger measured cost; the reasoning is at the registration, not here.
//!
//! `SetSpellByID` **reverses that list's third decision**, and is the one entry of the `Set*ByID`
//! family built: the shape check that list deferred found there was no aliasing to do, because
//! `tooltip_spell::set_spell_by_id` already takes a bare id and every 1.12 spell verb funnels
//! through it. The reasoning is at the registration; it cost 7 raises and 7 empty action-button
//! tooltips in one session.
//!
//! Not built, each with the reason:
//! - **`AddSpellByID`**: appends a spell's lines to a tooltip that already shows something; the
//!   spell renderer writes a whole tooltip and has no append form.
//! - **`SetTalentByID`**: no backing — `Talent.dbc` is not reachable from this crate.
//!
//! `SetItemByID`, `SetInventoryItemByID`, `SetTotem` and `SetEquipmentSet` are compositions of
//! stock setters and live in `lua/widgets_kinds.lua`.
//!
//! `SetHyperlinkCompareItem` was in that list, on the grounds that the compare tooltip needs a
//! shopping-tooltip chain this client does not drive. That was simply wrong: 1.12's own
//! `SetMerchantCompareItem` and `SetAuctionCompareItem` drive exactly that chain, over exactly the
//! `index`-into-candidate-slots grammar this verb wants, so the work was already done and sitting
//! one module away. The reasoning is at the registration.

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::object::frame_handle_of;
use crate::script::tooltip::REG_TOOLTIP_METHODS;
use crate::script::Model;
use crate::widget::{KindState, TooltipSubject};

/// A hyperlink argument: a string, or nothing. Not `String` in the signature because every
/// caller here is a hook over a list row that may hold no item, so a nil has to reach the body
/// as "no comparison" rather than as a type error.
fn as_link(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => s.to_str().ok().map(|s| s.to_string()),
        _ => None,
    }
}

/// `lua_isnumber`'s acceptance, numeric strings included, as the rest of this surface uses.
fn as_number(v: &Value) -> Option<f64> {
    match v {
        Value::Integer(i) => Some(*i as f64),
        Value::Number(n) => Some(*n),
        Value::String(s) => s.to_str().ok().and_then(|s| s.parse::<f64>().ok()),
        _ => None,
    }
}

/// This tooltip's recorded subject, if it is showing one.
fn subject(lua: &Lua, this: &Table) -> mlua::Result<Option<TooltipSubject>> {
    let h = frame_handle_of(lua, this)?;
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    Ok(match model.arena.frame(h).map(|f| &f.kind_state) {
        Some(KindState::Tooltip(t)) => t.subject.clone(),
        _ => None,
    })
}

/// This tooltip's `SetUnit` token, if it is showing a unit.
fn unit_token(lua: &Lua, this: &Table) -> mlua::Result<Option<String>> {
    let h = frame_handle_of(lua, this)?;
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    Ok(match model.arena.frame(h).map(|f| &f.kind_state) {
        Some(KindState::Tooltip(t)) => t.unit_token.clone(),
        _ => None,
    })
}

/// The guid `SetUnit` recorded for this tooltip — the set-time fact, never a fresh resolution of
/// [`unit_token`]; see this file's header for why that distinction is the whole point.
fn unit_guid(lua: &Lua, this: &Table) -> mlua::Result<Option<u64>> {
    let h = frame_handle_of(lua, this)?;
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    Ok(match model.arena.frame(h).map(|f| &f.kind_state) {
        Some(KindState::Tooltip(t)) => t.unit_guid,
        _ => None,
    })
}

/// `GameTooltip_Hide()`, the bare global.
///
/// A later-client FrameXML helper, not a 1.12 one: `reference/1.12-globals.tsv` lists exactly six
/// `GameTooltip_*` functions (`AddNewbieTip`, `ClearMoney`, `OnHide`, `OnLoad`,
/// `SetDefaultAnchor`, `UnitColor`) and this is not among them. Its whole purpose is to be *passed
/// by name* as an `OnLeave` handler, which is exactly how the installed addons use all five of
/// their call sites — `button:HookScript("OnLeave", GameTooltip_Hide)`
/// (`pfUI/modules/friendnotes.lua:90`) and `totems.OnLeave = GameTooltip_Hide`. Nil there is not a
/// no-op: `HookScript` raised on the nil third argument and took the rest of the module with it.
///
/// Written as a chunk so it is a plain Lua function value, indistinguishable from the FrameXML one
/// a caller expects to be able to store and compare.
const TOOLTIP_GLOBALS: &str = r#"
function GameTooltip_Hide()
    GameTooltip:Hide()
end
"#;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let m: Table = lua.named_registry_value(REG_TOOLTIP_METHODS)?;

    // `SetUnitAura(unit, index [, filter])`: the modern spelling of the `SetUnitBuff`/
    // `SetUnitDebuff` pair 1.12 already has, picked by the filter rather than by the verb's name.
    // A 1:1 alias — the index still counts within the helpful or harmful list, exactly as the two
    // verbs it forwards to count it — so this adds no behaviour, only the name the caller uses.
    //
    // `HARMFUL` anywhere in the filter selects debuffs; everything else, the absent filter
    // included, is helpful. That is modern's own default (`HELPFUL` when the filter is omitted),
    // and matching on a substring rather than equality is what makes the composite spellings
    // callers pass — `"HELPFUL|PLAYER"`, `"HARMFUL|RAID"` — land on the right list instead of
    // silently falling through to buffs.
    //
    // Built because it raises on **every buff hover**: pfUI's raid and group frames tooltip their
    // buff icons through it (`api/unitframes.lua:67`), so the error repeats for as long as the
    // pointer is moving over a frame.
    m.set(
        "SetUnitAura",
        lua.create_function(
            |_, (this, token, index, filter): (Table, Value, Value, Value)| {
                let harmful =
                    as_link(&filter).is_some_and(|f| f.to_ascii_uppercase().contains("HARMFUL"));
                let verb = if harmful {
                    "SetUnitDebuff"
                } else {
                    "SetUnitBuff"
                };
                // Through the method table, so the pair stays the single implementation.
                this.get::<mlua::Function>(verb)?
                    .call::<mlua::MultiValue>((this.clone(), token, index))?;
                Ok(())
            },
        )?,
    )?;

    // `SetHyperlinkCompareItem(link, index [, shift, comparisonTooltip])` → 1 or nothing: fill
    // this shopping tooltip with what the player is *wearing* in the slot `link`'s item would
    // occupy. **This reverses this file's own "no backing" note on it**, and as with `GetUnitGUID`
    // the reversal is about the mechanism rather than the objection. The objection said the
    // compare chain needs the shopping-tooltip pair — true, but that pair was already built for
    // 1.12's own `SetMerchantCompareItem`/`SetAuctionCompareItem` (`tooltip_item/mod.rs`), down to
    // the equip-location table whose two-seat rows (finger → 11,12; trinket → 13,14; one-hand →
    // 16,17) are the entire reason `index` exists. So this verb is the existing body reached from
    // a link instead of a list row, which is why it is three lines here.
    //
    // Arguments 3 and 4 are **accepted and ignored**, which is the shape pfUI calls with
    // (`modules/eqcompare.lua:21`, `(link, 1, shift, self)`) rather than the upstream's
    // documented three. `shift` is the caller's own "should I be showing this" decision and it has
    // already made it before calling — re-reading it here would second-guess a module that
    // deliberately passes `1` from its merchant path with no key held. `comparisonTooltip` is for
    // anchoring the chain, and that caller does its own `SetOwner`/`SetPoint` on the next line.
    //
    // Built because the absence cost 12 raises in one play session: the module hooks every
    // `Set*Item` verb on GameTooltip, so it fires on each item hover.
    m.set(
        "SetHyperlinkCompareItem",
        lua.create_function(
            |lua, (this, link, index, _shift, _cmp): (Table, Value, Value, Value, Value)| {
                let (Some(link), Some(index)) = (as_link(&link), as_number(&index)) else {
                    // A nil link is the hooked-setter case for a row that holds no item, which
                    // every one of that module's hooks can hand over; nothing, not a raise.
                    return Ok(Value::Nil);
                };
                crate::script::tooltip_item::compare_link_against_worn(lua, &this, &link, index)
            },
        )?,
    )?;

    // `SetSpellByID(spellID)`: fill this tooltip from a spell's own id. **This reverses this
    // file's "not built" note on the `Set*ByID` family**, for the one member of it that costs
    // errors, and the note's objection is answered rather than waived: it said each alias needs
    // its own argument-shape check against the 1.12 verb it stands in for. Done, and the check is
    // what makes this four lines — `tooltip_spell::set_spell_by_id` *is* the body every spell
    // verb in this client already funnels through (`SetSpell`, `SetShapeshift`, `SetPetAction`,
    // `SetTrainerService`), and it takes a bare spell id, because 1.12's own verbs all have to
    // turn their book slot or list row into one first. So there is no aliasing here at all: this
    // is the shared body reached by the argument it actually wants.
    //
    // `show_rank` is the one decision the shape check had to make, and it is **true**, which is
    // `SetAction`'s choice rather than `SetSpell`'s. The split is not arbitrary: the spellbook
    // draws "Rank N" itself as the button's `subSpellName` (`SpellBookFrame.lua`), so its tooltip
    // would say it twice, while an action button has no such label and its tooltip carries the
    // rank. A caller naming a spell by id has no button label either, and the one caller here is
    // standing in for exactly an action button's tooltip, so it takes the action's shape.
    //
    // An id with no cached tooltip view renders empty and *asks* for it
    // (`tooltip_spell::spell_view_of` files a `spell_tooltip_asks` entry `ui_tooltip`'s feed
    // drains), which is how every other spell verb behaves on a cold id. Here the cold id is the
    // **common** case rather than the rare one, and the caller says so: this path is the one
    // CleveRoids falls back to for a `spell:<id>` macro naming a spell **not in either
    // spellbook** (`Extensions/Tooltip/Generic.lua:444` — if `FindSpellBookSlotByID` finds a slot
    // it uses the stock `SetSpell` instead, at `Core.lua:4244`). That is still fine without a
    // special case: the app's feed builds a view for any id in the spell catalog, book or not, and
    // an action button re-asks its own tooltip every `TOOLTIP_UPDATE_TIME` while the pointer rests
    // on it, so the fill lands within 0.2 s of the hover rather than on the next one.
    //
    // Built because it raises on **every action-bar hover** of a macro that resolves to a spell:
    // SuperCleveRoidMacros tooltips a macro's resolved spell through it
    // (`SuperCleveRoidMacros/Core.lua:4217`), reached from pfUI's own `ButtonEnter`
    // (`pfUI/modules/actionbar.lua:449`), so the hover raises *and* leaves the button with no
    // tooltip at all. 7 raises in one 19-minute session of grom's, which is 7 buttons he pointed
    // at and got nothing from.
    m.set(
        "SetSpellByID",
        lua.create_function(|lua, (this, spell_id): (Table, Value)| {
            // `lua_isnumber`'s acceptance, as the rest of this surface uses; a nil or a
            // non-number is nothing to show, not a raise, because every caller reaches this from
            // a lookup that may have missed.
            let Some(id) = as_number(&spell_id).filter(|n| *n >= 0.0) else {
                return Ok(());
            };
            crate::script::tooltip_spell::set_spell_by_id(
                lua,
                &this,
                id as u32,
                None,
                crate::script::tooltip_spell::SpellRenderOpts {
                    show_rank: true,
                    ..Default::default()
                },
                None,
            )
        })?,
    )?;

    // `GetItem()` → `(name, link, itemID)`, nothing at all for a tooltip not showing an item.
    // Returning no values (rather than nils) is the upstream's documented shape and is what
    // `local name, link = tip:GetItem() if name then` branches on.
    m.set(
        "GetItem",
        lua.create_function(|lua, this: Table| {
            Ok(match subject(lua, &this)? {
                Some(TooltipSubject::Item {
                    item_id,
                    name,
                    link,
                }) => MultiValue::from_vec(vec![
                    Value::String(lua.create_string(&name)?),
                    Value::String(lua.create_string(&link)?),
                    Value::Integer(i64::from(item_id)),
                ]),
                _ => MultiValue::new(),
            })
        })?,
    )?;

    // `GetSpell()` → `(name, rank, spellID)`. The rank is the "Rank N" line the spell tooltip
    // already renders, and the empty string for a spell with no rank: the upstream documents the
    // rank position as always filled. An aura's tooltip answers its spell too.
    m.set(
        "GetSpell",
        lua.create_function(|lua, this: Table| {
            Ok(match subject(lua, &this)? {
                Some(TooltipSubject::Spell {
                    spell_id,
                    name,
                    rank,
                    ..
                }) => MultiValue::from_vec(vec![
                    Value::String(lua.create_string(&name)?),
                    Value::String(lua.create_string(rank.as_deref().unwrap_or(""))?),
                    Value::Integer(i64::from(spell_id)),
                ]),
                _ => MultiValue::new(),
            })
        })?,
    )?;

    // `GetGameObject()` → `(name, objectID, guid)`: the hovered world object's name, its
    // `OBJECT_FIELD_ENTRY` (the template id every spawn of that door or chest shares) and its guid.
    //
    // **This reverses this file's own "not built" note**, and as with `GetUnitGUID` above the
    // standard did not move — the mechanism did, and one half of the recorded reason was simply
    // wrong. The note said two things: that no renderer records a GameObject *subject* (true, and
    // now fixed the same way `unit_guid` was: `world_tooltip_gameobject` records entry and name at
    // build time, `clear_content` drops them with the lines), and that "there is no object-template
    // cache keyed like `item_templates`" (not true — `benilla-app`'s `GameObjectTemplates` is a
    // `QueryCache<u32, GoTemplate>` keyed by exactly that entry, and the plate builder was already
    // holding the resolved template in hand when it called over; only the id was being dropped on
    // the floor at the seam).
    //
    // Built because the absence cost **236 raises in one play session** — seventeen times the 14
    // that justified `GetUnitGUID`, and for the same structural reason: pfQuest hangs its reader on
    // a frame parented to `GameTooltip` (`map.lua:253`), so *every* tooltip that becomes visible
    // fires it, unit plates, item plates, pfUI's xp bar and pfQuest's own tracker rows alike.
    //
    // The shape is the upstream's `(name, id, guid)`: pfQuest's `map.lua:296` reads the second
    // value (`local _, oid = GameTooltip:GetGameObject()`) and PrettyOctoTooltip's
    // `TooltipInfo.lua` the second and third. The id is the template entry, the key a static node
    // index is built on; the guid names the one spawn, as `UnitGUID` writes a guid. A plate
    // recorded without a guid answers the first two alone.
    m.set(
        "GetGameObject",
        lua.create_function(|lua, this: Table| {
            Ok(match subject(lua, &this)? {
                Some(TooltipSubject::GameObject {
                    object_id,
                    name,
                    guid,
                }) => {
                    let mut out = vec![
                        Value::String(lua.create_string(&name)?),
                        Value::Integer(i64::from(object_id)),
                    ];
                    if let Some(guid) = guid {
                        out.push(Value::String(
                            lua.create_string(crate::script::unit::guid_token(guid))?,
                        ));
                    }
                    MultiValue::from_vec(out)
                }
                // No values at all, as `GetItem`/`GetSpell`/`GetUnit` answer: the caller's
                // `if oid and …` reads the same, and nothing claims an object that is not there.
                _ => MultiValue::new(),
            })
        })?,
    )?;
    m.set(
        "HasGameObject",
        lua.create_function(|lua, this: Table| {
            Ok(matches!(
                subject(lua, &this)?,
                Some(TooltipSubject::GameObject { .. })
            ))
        })?,
    )?;

    m.set(
        "HasItem",
        lua.create_function(|lua, this: Table| {
            Ok(matches!(
                subject(lua, &this)?,
                Some(TooltipSubject::Item { .. })
            ))
        })?,
    )?;
    m.set(
        "HasSpell",
        lua.create_function(|lua, this: Table| {
            Ok(matches!(
                subject(lua, &this)?,
                Some(TooltipSubject::Spell { .. })
            ))
        })?,
    )?;

    // `GetUnit()` → `(name, unitToken)`: the display name and the token as `SetUnit` received it.
    // The name comes from the live snapshot for that token, which is what the tooltip's own first
    // line shows.
    m.set(
        "GetUnit",
        lua.create_function(|lua, this: Table| {
            let Some(token) = unit_token(lua, &this)? else {
                return Ok(MultiValue::new());
            };
            let name = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                model.unit(&token).and_then(|u| u.name.clone())
            };
            Ok(MultiValue::from_vec(vec![
                match name {
                    Some(n) => Value::String(lua.create_string(&n)?),
                    None => Value::Nil,
                },
                Value::String(lua.create_string(&token)?),
            ]))
        })?,
    )?;
    m.set(
        "HasUnit",
        lua.create_function(|lua, this: Table| Ok(unit_token(lua, &this)?.is_some()))?,
    )?;

    // `GetUnitGUID()` → `(name, guid)`, the same two-value shape as `GetUnit()` with the guid in
    // the token's place. That shape is pinned by a real call site against the real DLL — pfUI's
    // `modules/tooltip.lua:81` is `local _, guid = GameTooltip:GetUnitGUID()` and feeds the second
    // value straight to `UnitTokenFromGUID` — the same evidentiary standard the `ColorMixin` row
    // in `docs/ADDON_COMPAT.md` used, and the reason no third return is appended: nothing pins a
    // third position.
    //
    // The guid is `TooltipState::unit_guid`, recorded when `SetUnit` ran. The **name is resolved
    // from that guid**, not from the token, through the SuperWoW raw-guid arm of `Model::unit` —
    // so the pair always describes one unit even when the token has since moved on. That is a
    // deliberate difference from `GetUnit()`, which reads the token live by its own documented
    // contract. A guid nothing can reach any more answers the guid with no name, which is the
    // honest pair: the identity survives, the snapshot does not.
    //
    // No values at all when there is no recorded guid — a tooltip with no unit, or one whose
    // `SetUnit` snapshot carried guid 0. The second case leaves `HasUnit()` true with nothing
    // here, and pfUI's own `local token = guid and UnitTokenFromGUID(guid)` reads exactly that.
    m.set(
        "GetUnitGUID",
        lua.create_function(|lua, this: Table| {
            let Some(guid) = unit_guid(lua, &this)? else {
                return Ok(MultiValue::new());
            };
            let token = crate::script::unit::guid_token(guid);
            let name = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                model.unit(&token).and_then(|u| u.name.clone())
            };
            Ok(MultiValue::from_vec(vec![
                match name {
                    Some(n) => Value::String(lua.create_string(&n)?),
                    None => Value::Nil,
                },
                Value::String(lua.create_string(&token)?),
            ]))
        })?,
    )?;

    // `GetOwner()`: the frame `SetOwner` was given, which the stock tooltip already keeps. Only
    // the owner, not the anchor — the upstream documents the same single return, and
    // `GetAnchorType()` already answers the anchor half.
    m.set(
        "GetOwner",
        lua.create_function(|lua, this: Table| {
            let h = frame_handle_of(lua, &this)?;
            // The same shape `GetParent` returns a frame in (`object/frame_state.rs`): the id
            // through the shared wrapper, so the result is a real callable frame object.
            let owner_id = {
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                let owner = match model.arena.frame(h).map(|f| &f.kind_state) {
                    Some(KindState::Tooltip(t)) => t.owner,
                    _ => None,
                };
                owner.map(|o| model.frame_id(o))
            };
            match owner_id {
                Some(id) => Ok(Value::Table(crate::script::object::frame_wrapper(lua, id)?)),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    // `IsEquippedItem()`: whether the item being shown is one the player is wearing. False for a
    // tooltip showing no item at all, as the upstream documents (not nil — it is a predicate).
    m.set(
        "IsEquippedItem",
        lua.create_function(|lua, this: Table| {
            let Some(TooltipSubject::Item { item_id, .. }) = subject(lua, &this)? else {
                return Ok(false);
            };
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model
                .inventory_slots
                .iter()
                .flatten()
                .any(|s| s.item_id == item_id))
        })?,
    )?;

    lua.load(TOOLTIP_GLOBALS)
        .set_name("classic_api/tooltip_globals")
        .exec()?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::{ItemTemplateView, UiScript};

    const SWORD: u32 = 25;

    /// A player wearing two rings and one trinket, plus a third ring loose in the world: the
    /// shape `SetHyperlinkCompareItem`'s `index` exists for.
    fn tip_with_two_rings_worn() -> UiScript {
        use crate::script::{InvSlotView, InventorySlots};
        let mut s = UiScript::new().unwrap();
        for (id, name, inv_type) in [
            (7000, "Old Loop", 11u32),
            (7001, "Older Loop", 11),
            (7002, "New Loop", 11),
            (7010, "Worn Charm", 12),
            (7011, "New Charm", 12),
        ] {
            s.set_item_template(
                id,
                ItemTemplateView {
                    name: name.into(),
                    quality: 1,
                    inventory_type: inv_type,
                    ..Default::default()
                },
            );
        }
        let mut inv: InventorySlots = Default::default();
        // Fingers 1 and 2 both filled; trinket 1 filled, trinket 2 empty.
        for (slot, id, name) in [
            (11usize, 7000u32, "Old Loop"),
            (12, 7001, "Older Loop"),
            (13, 7010, "Worn Charm"),
        ] {
            inv[slot] = Some(InvSlotView {
                item_id: id,
                name: Some(name.into()),
                quality: 1,
                ..Default::default()
            });
        }
        s.set_inventory_slots(inv);
        // The compare's gray header is keyed on this GlobalString, which a bare VM has no
        // FrameXML to define; the stand-in is the one `tests/tooltip_item/mod.rs` uses, so the
        // two compare fixtures read the same.
        s.run(
            r#"
            CURRENTLY_EQUIPPED = "[CURRENTLY_EQUIPPED]"
            tip = CreateFrame("GameTooltip", "CATip")
        "#,
        )
        .unwrap();
        s
    }

    /// The verb's whole job: `index` walks the *candidate* slots for the link's inventory type,
    /// so a ring compares against finger 1 then finger 2 — which is the case pfUI's two shopping
    /// tooltips exist to show side by side.
    #[test]
    fn the_index_walks_the_candidate_slots_so_a_ring_compares_against_both_fingers() {
        let s = tip_with_two_rings_worn();
        const LINK: &str = "|cff1eff00|Hitem:7002:0:0:0|h[New Loop]|h|r";

        assert_eq!(
            s.eval::<i64>(&format!(
                r#"return tip:SetHyperlinkCompareItem("{LINK}", 1, nil, GameTooltip)"#
            ))
            .unwrap(),
            1,
            "the number 1, which `if tip:SetHyperlinkCompareItem(...) then` gates on"
        );
        assert_eq!(
            s.eval::<String>("return CATipTextLeft2:GetText()").unwrap(),
            "Old Loop",
            "index 1 is finger 1"
        );

        s.run(&format!(
            r#"tip:SetHyperlinkCompareItem("{LINK}", 2, nil, GameTooltip)"#
        ))
        .unwrap();
        assert_eq!(
            s.eval::<String>("return CATipTextLeft2:GetText()").unwrap(),
            "Older Loop",
            "index 2 is finger 2"
        );

        // The compare header is what makes it read as a compare rather than a second hover; it is
        // the same `CURRENTLY_EQUIPPED` latch the merchant compare arms.
        assert_eq!(
            s.eval::<String>("return CATipTextLeft1:GetText()").unwrap(),
            "[CURRENTLY_EQUIPPED]"
        );
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    /// An empty second seat is not a candidate, so the second shopping tooltip stays dark rather
    /// than showing an empty plate: a trinket with one worn answers index 1 and not index 2.
    #[test]
    fn a_slot_with_nothing_in_it_is_not_a_candidate() {
        let s = tip_with_two_rings_worn();
        const LINK: &str = "|Hitem:7011:0:0:0|h[New Charm]|h";

        assert_eq!(
            s.eval::<i64>(&format!(
                r#"return tip:SetHyperlinkCompareItem("{LINK}", 1)"#
            ))
            .unwrap(),
            1,
            "trinket 1 is worn"
        );
        assert_eq!(
            s.arity(&format!(r#"tip:SetHyperlinkCompareItem("{LINK}", 2)"#))
                .unwrap(),
            1,
            "one value on every path, as the sibling compares return"
        );
        assert!(
            s.eval::<Option<i64>>(&format!(
                r#"return tip:SetHyperlinkCompareItem("{LINK}", 2)"#
            ))
            .unwrap()
            .is_none(),
            "trinket 2 is empty, so there is nothing to compare against"
        );
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    /// Every hook pfUI installs feeds this from a getter that can answer nil — a loot row with no
    /// item, a bag slot that is empty. Nothing, never a raise, because the module's `error` is a
    /// chat printer and a raise there would fall through into the rest of its body.
    #[test]
    fn a_link_that_names_nothing_answers_nothing_rather_than_raising() {
        let s = tip_with_two_rings_worn();
        for call in [
            r#"tip:SetHyperlinkCompareItem(nil, 1)"#,
            r#"tip:SetHyperlinkCompareItem("not a link", 1)"#,
            // An item id with no template cached: the ask is recorded, the compare is nil.
            r#"tip:SetHyperlinkCompareItem("item:999999:0:0:0", 1)"#,
            // A shirt: a real item in a slot with no candidate worn.
            r#"tip:SetHyperlinkCompareItem("item:7002:0:0:0", 0)"#,
            r#"tip:SetHyperlinkCompareItem("item:7002:0:0:0", -1)"#,
            r#"tip:SetHyperlinkCompareItem("item:7002:0:0:0", nil)"#,
        ] {
            assert!(
                s.eval::<Option<i64>>(&format!("return {call}"))
                    .unwrap()
                    .is_none(),
                "{call} should answer nothing"
            );
        }
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    /// A bare `item:<id>` link, which is the shape `SetHyperlink = function(link) return link end`
    /// hands over when a chat link was never escaped, and a numeric-string index, which is what a
    /// `..`-built call site produces. Both are accepted, as everywhere else on this surface.
    #[test]
    fn a_bare_link_and_a_numeric_string_index_are_both_accepted() {
        let s = tip_with_two_rings_worn();
        assert_eq!(
            s.eval::<i64>(r#"return tip:SetHyperlinkCompareItem("item:7002:0:0:0", "2")"#)
                .unwrap(),
            1
        );
        assert_eq!(
            s.eval::<String>("return CATipTextLeft2:GetText()").unwrap(),
            "Older Loop",
            "the string \"2\" is index 2"
        );
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    fn tip_with_sword() -> UiScript {
        let mut s = UiScript::new().unwrap();
        s.set_item_template(
            SWORD,
            ItemTemplateView {
                name: "Worn Shortsword".into(),
                quality: 1,
                ..Default::default()
            },
        );
        s.run(r#"tip = CreateFrame("GameTooltip", "CATip")"#)
            .unwrap();
        s
    }

    #[test]
    fn get_item_answers_after_any_set_verb_that_renders_an_item() {
        let s = tip_with_sword();
        assert!(
            !s.eval::<bool>("return tip:HasItem()").unwrap(),
            "nothing shown yet"
        );
        assert_eq!(
            s.arity("tip:GetItem()").unwrap(),
            0,
            "no returns at all, which is what `if name then` branches on"
        );

        // `SetHyperlink` is one of the ~16 verbs; it funnels through the one renderer, which is
        // what records the subject — so this covers all of them.
        s.run(r#"tip:SetHyperlink("item:25:0:0:0")"#).unwrap();

        assert!(s.eval::<bool>("return tip:HasItem()").unwrap());
        let (name, link, id) = s
            .eval::<(String, String, i64)>("return tip:GetItem()")
            .unwrap();
        assert_eq!(name, "Worn Shortsword");
        assert_eq!(id, i64::from(SWORD));
        assert!(
            link.contains("Hitem:25"),
            "the link is the stock item_link format: {link}"
        );
        assert!(
            !s.eval::<bool>("return tip:HasSpell()").unwrap(),
            "an item tooltip is not a spell tooltip"
        );
    }

    /// A `SetText` rebuild of an item tooltip clears it as `ClearLines` does: the binding
    /// (`0x531b90`) runs the per-tooltip clear `0x530050` (`0x531de5`) before it writes line 1, and
    /// that clear zeroes the item slots and ends by running the `+0x44c` script, which the
    /// script-name map (`0x529618`) names `OnTooltipCleared`. So `OnTooltipCleared` fires and
    /// `GetItem` stops answering, before any line is added back.
    ///
    /// Tmog rebuilds every equipment tooltip this way after the fill, to put its collection
    /// status under the name; PrettyOctoTooltip reads that clear as the item going away and puts
    /// the game's tooltip back on the next frame. The reference does the same, so this is the
    /// behaviour to keep.
    #[test]
    fn a_set_text_rebuild_clears_the_item_and_fires_on_tooltip_cleared() {
        let s = tip_with_sword();
        s.run(
            r#"
            seen = {}
            tip:SetOwner(CreateFrame("Frame"), "ANCHOR_NONE")
            tip:HookScript("OnTooltipCleared", function()
                table.insert(seen, "cleared:" .. tip:NumLines() .. ":" .. tostring((tip:GetItem())))
            end)
            tip:HookScript("OnTooltipSetItem", function() table.insert(seen, "set") end)
            tip:SetHyperlink("item:25:0:0:0")
            local name = tip:GetItem()
            table.insert(seen, "filled:" .. tostring(name))
            tip:SetText("Worn Shortsword", 1, 1, 1)
            tip:AddLine("Not collected")
            table.insert(seen, "rebuilt:" .. tip:NumLines() .. ":" .. tostring((tip:GetItem())))
        "#,
        )
        .unwrap();
        let seen = s.eval::<String>("return table.concat(seen, ',')").unwrap();
        let tail = seen
            .split_once("filled:Worn Shortsword,")
            .map(|(_, t)| t)
            .unwrap_or_else(|| panic!("the fill names its item first: {seen}"));
        assert_eq!(
            tail, "cleared:0:nil,rebuilt:2:nil",
            "SetText clears (lines and item) and fires OnTooltipCleared once; the lines added \
             back do not bring the item back: {seen}"
        );
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    /// The defect this verb was built for: an action-bar hover of a macro that resolves to a
    /// spell. The addon reaches it with nothing but the id (`SuperCleveRoidMacros/Core.lua:4217`),
    /// so the whole plate has to come from that one argument.
    #[test]
    fn set_spell_by_id_renders_a_spell_from_its_id_alone() {
        use crate::script::SpellTooltipView;
        let mut s = UiScript::new().unwrap();
        s.set_screen_size(800.0, 600.0);
        s.set_spell_tooltip(
            133,
            SpellTooltipView {
                name: "Fireball".into(),
                rank: Some("Rank 1".into()),
                cost: Some("30 Mana".into()),
                range: Some("30 yd range".into()),
                cast_time: Some("1.5 sec cast".into()),
                description: "Hurls a fiery ball.".into(),
                ..Default::default()
            },
        );
        s.run(
            r#"
            local b = CreateFrame("Button", "CAIdHost"); b:SetPoint("CENTER", 0, 0)
            b:SetWidth(10); b:SetHeight(10)
            tip = CreateFrame("GameTooltip", "CAIdTip")
            tip:SetOwner(b, "ANCHOR_RIGHT")
            tip:SetSpellByID(133)
        "#,
        )
        .unwrap();
        assert!(
            s.eval::<bool>("return tip:IsShown()").unwrap(),
            "the plate has to come up, not just fill: the addon's own Show() follows but the \
             button had no tooltip at all while this raised"
        );
        assert_eq!(
            s.eval::<String>("return CAIdTipTextLeft1:GetText()")
                .unwrap(),
            "Fireball"
        );
        // The one shape decision: the action's `showRank`, not the spellbook's, because a caller
        // naming a spell by id has no `subSpellName` label to read the rank off.
        assert!(
            s.eval::<bool>("return CAIdTipTextRight1:IsShown()")
                .unwrap(),
            "the rank column shows, as it does on an action button"
        );
        assert_eq!(
            s.eval::<String>("return CAIdTipTextRight1:GetText()")
                .unwrap(),
            "Rank 1"
        );
        // Through the one renderer, so the subject is recorded and this file's own readers answer.
        let (name, rank, id) = s
            .eval::<(String, String, i64)>("return tip:GetSpell()")
            .unwrap();
        assert_eq!(
            (name.as_str(), rank.as_str(), id),
            ("Fireball", "Rank 1", 133)
        );
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    /// Every caller reaches this from a lookup that can miss, so neither a nil nor an id with no
    /// cached view may raise — the raise is the whole defect.
    #[test]
    fn set_spell_by_id_takes_a_miss_and_a_nil_without_raising() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"
            local b = CreateFrame("Button", "CAMissHost"); b:SetPoint("CENTER", 0, 0)
            tip = CreateFrame("GameTooltip", "CAMissTip")
            tip:SetOwner(b, "ANCHOR_RIGHT")
            tip:SetSpellByID(nil)
            tip:SetSpellByID(133)
            tip:SetSpellByID("not a spell")
        "#,
        )
        .unwrap();
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
        assert_eq!(
            s.arity("tip:GetSpell()").unwrap(),
            0,
            "nothing was shown, so nothing is the subject"
        );
    }

    #[test]
    fn clearing_the_tooltip_drops_the_subject() {
        let s = tip_with_sword();
        s.run(r#"tip:SetHyperlink("item:25:0:0:0")"#).unwrap();
        assert!(s.eval::<bool>("return tip:HasItem()").unwrap());
        s.run("tip:ClearLines()").unwrap();
        assert!(
            !s.eval::<bool>("return tip:HasItem()").unwrap(),
            "a cleared tooltip shows no item"
        );
        assert_eq!(s.arity("tip:GetItem()").unwrap(), 0);
    }

    #[test]
    fn is_equipped_item_reads_the_equipment_array() {
        let mut s = tip_with_sword();
        s.run(r#"tip:SetHyperlink("item:25:0:0:0")"#).unwrap();
        assert!(
            !s.eval::<bool>("return tip:IsEquippedItem()").unwrap(),
            "not worn"
        );

        let mut slots: crate::script::InventorySlots = Default::default();
        slots[0] = Some(crate::script::InvSlotView {
            item_id: SWORD,
            ..Default::default()
        });
        s.set_inventory_slots(slots);
        assert!(
            s.eval::<bool>("return tip:IsEquippedItem()").unwrap(),
            "now worn in slot 1"
        );
    }

    #[test]
    fn get_unit_answers_the_token_set_unit_was_given() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "target",
            crate::script::UnitState {
                exists: true,
                name: Some("Hogger".into()),
                ..Default::default()
            }
            .into(),
        );
        s.run(r#"tip = CreateFrame("GameTooltip", "CATip2")"#)
            .unwrap();
        assert!(!s.eval::<bool>("return tip:HasUnit()").unwrap());
        assert_eq!(s.arity("tip:GetUnit()").unwrap(), 0);

        s.run(r#"tip:SetUnit("target")"#).unwrap();
        assert!(s.eval::<bool>("return tip:HasUnit()").unwrap());
        assert_eq!(
            s.eval::<(String, String)>("return tip:GetUnit()").unwrap(),
            ("Hogger".to_string(), "target".to_string()),
            "the display name and the token as given"
        );
    }

    /// Mob → its own nameplate, with **no hidden gap between them**: benilla publishes a mouseover
    /// from a plate as well as from the body, so the world tooltip is rebuilt for a new subject
    /// while it is still on screen. A rebuild clears the lines (`clear_content`), so pfQuest's
    /// annotation is wiped — and if the show is a no-op because the frame never hid, `OnShow`
    /// never fires and nothing re-adds it. Hovering from empty sky worked precisely because the
    /// tooltip *was* hidden first.
    #[test]
    fn a_rebuild_over_a_still_shown_tooltip_raises_on_show_again() {
        let mut s = UiScript::new().unwrap();
        let boar = |name: &str, guid: u64| {
            crate::script::UnitState {
                exists: true,
                name: Some(name.into()),
                guid,
                ..Default::default()
            }
            .into()
        };
        s.run(
            r#"
            CreateFrame("GameTooltip", "GameTooltip"):Hide()
            seen = {}
            local probe = CreateFrame("Frame", "ProbeChild3", GameTooltip)
            probe:SetScript("OnShow", function()
                table.insert(seen, GameTooltip:GetUnitGUID() or "?")
            end)
        "#,
        )
        .unwrap();

        // Hover the body.
        s.set_unit("mouseover", boar("Small Crag Boar", 0x11));
        assert!(s.world_tooltip_unit("mouseover"));
        s.run(r#"assert(GameTooltip:IsShown(), "up after the body hover")"#)
            .unwrap();

        // Straight onto its nameplate: a second rebuild with the tooltip still shown.
        s.set_unit("mouseover", boar("Small Crag Boar", 0x11));
        assert!(s.world_tooltip_unit("mouseover"));

        assert_eq!(
            s.eval::<String>("return table.concat(seen, \",\")")
                .unwrap(),
            "Small Crag Boar,Small Crag Boar",
            "a rebuild that wipes the lines must give addons the OnShow to put them back"
        );
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    /// The live sequence: hover a mob, look away, hover another. pfQuest annotates from `OnShow`,
    /// so it only ever gets a second chance if the tooltip actually returns to hidden between
    /// hovers — the fade has to complete, not merely ramp the alpha. A tooltip left `shown` at
    /// alpha 0 would annotate the first mob of a session and silently nothing after it.
    #[test]
    fn every_hover_gets_its_own_on_show_not_just_the_first_of_the_session() {
        let mut s = UiScript::new().unwrap();
        let boar = |name: &str, guid: u64| {
            crate::script::UnitState {
                exists: true,
                name: Some(name.into()),
                guid,
                ..Default::default()
            }
            .into()
        };
        s.run(
            r#"
            CreateFrame("GameTooltip", "GameTooltip"):Hide()
            seen = {}
            local probe = CreateFrame("Frame", "ProbeChild2", GameTooltip)
            probe:SetScript("OnShow", function()
                table.insert(seen, GameTooltip:GetUnitGUID() or "?")
            end)
        "#,
        )
        .unwrap();

        s.set_unit("mouseover", boar("Small Crag Boar", 0x11));
        assert!(s.world_tooltip_unit("mouseover"));

        // Look away: the hover is lost and the fade is armed, then runs out.
        s.world_tooltip_fade();
        s.tick(0.6);
        s.run(r#"assert(not GameTooltip:IsShown(), "the fade must end in a real hide")"#)
            .unwrap();

        // Hover the next one.
        s.set_unit("mouseover", boar("Chok'sul", 0x22));
        assert!(s.world_tooltip_unit("mouseover"));

        assert_eq!(
            s.eval::<String>("return table.concat(seen, \",\")")
                .unwrap(),
            "Small Crag Boar,Chok'sul",
            "each hover must raise its own OnShow, or the annotation stops after the first"
        );
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    /// pfQuest's integration, mechanism and all (`pfQuest/map.lua:253-290`): a frame **parented
    /// to GameTooltip**, whose `OnShow` reads `GameTooltip:GetUnitGUID()` and annotates the
    /// tooltip with the quest objectives that unit satisfies — "The Boar Hunter / Small Crag
    /// Boar: 0/12" on a mob you hover.
    ///
    /// Three things have to hold at once: the **world** hover path (`world_tooltip_unit`, not a
    /// Lua `SetUnit`) must record the guid; it must record it **before** the tooltip is shown,
    /// since that is when the child's `OnShow` runs; and the child must receive `OnShow` at all
    /// when its parent shows. The first return is the name, which is what that module keys on.
    #[test]
    fn a_child_of_the_tooltip_can_read_the_hovered_units_name_from_its_own_on_show() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "mouseover",
            crate::script::UnitState {
                exists: true,
                name: Some("Rockjaw Trogg".into()),
                guid: 0x0000_0000_dead_f00d,
                ..Default::default()
            }
            .into(),
        );
        s.run(
            r#"
            CreateFrame("GameTooltip", "GameTooltip"):Hide()
            seen, fired = nil, 0
            local probe = CreateFrame("Frame", "ProbeChild", GameTooltip)
            probe:SetScript("OnShow", function()
                fired = fired + 1
                seen = GameTooltip:GetUnitGUID()
            end)
        "#,
        )
        .unwrap();

        assert!(s.world_tooltip_unit("mouseover"), "the hover renders");

        assert_eq!(
            s.eval::<i64>("return fired").unwrap(),
            1,
            "the child must get OnShow when the world hover shows the tooltip"
        );
        assert_eq!(
            s.eval::<Option<String>>("return seen").unwrap().as_deref(),
            Some("Rockjaw Trogg"),
            "and the guid must already be recorded by then — pfQuest reads it inside OnShow"
        );
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    #[test]
    fn get_unit_guid_keeps_answering_for_the_unit_set_unit_saw_after_the_token_moves_on() {
        let mut s = UiScript::new().unwrap();
        let hogger = |name: &str, guid: u64| {
            crate::script::UnitState {
                exists: true,
                name: Some(name.into()),
                guid,
                ..Default::default()
            }
            .into()
        };
        s.set_unit("mouseover", hogger("Hogger", 0xdead_beef));
        s.run(r#"tip = CreateFrame("GameTooltip", "CATipGuid")"#)
            .unwrap();
        assert_eq!(
            s.arity("tip:GetUnitGUID()").unwrap(),
            0,
            "no unit shown yet, so no values at all"
        );

        s.run(r#"tip:SetUnit("mouseover")"#).unwrap();
        assert_eq!(
            s.eval::<(String, String)>("return tip:GetUnitGUID()")
                .unwrap(),
            ("Hogger".to_string(), "0x00000000DEADBEEF".to_string()),
            "the name and the 16-hex-digit guid token, in GetUnit()'s two-value shape"
        );
        // The second value is what pfUI feeds `UnitTokenFromGUID`, so it has to round-trip.
        assert_eq!(
            s.eval::<String>("local _, g = tip:GetUnitGUID() return UnitTokenFromGUID(g)")
                .unwrap(),
            "mouseover",
        );

        // The pointer leaves Hogger for someone else while his lines are still on screen.
        s.set_unit("mouseover", hogger("Defias Thug", 0x1234));
        assert_eq!(
            s.eval::<String>("local _, g = tip:GetUnitGUID() return g")
                .unwrap(),
            "0x00000000DEADBEEF",
            "still Hogger's guid: the tooltip is still showing Hogger"
        );
        assert_eq!(
            s.eval::<String>("local n = tip:GetUnit() return n")
                .unwrap(),
            "Defias Thug",
            "GetUnit() reads the token live by its own contract — which is exactly why a guid \
             resolved from the token at read time would have been wrong here"
        );
        // Hogger is no longer reachable by any token, so his name is gone and the guid is not:
        // the identity outlives the snapshot, and saying so beats inventing a name.
        assert_eq!(
            s.arity("tip:GetUnitGUID()").unwrap(),
            2,
            "two values still, the first of them nil"
        );
        assert!(s
            .eval::<Option<String>>("local n = tip:GetUnitGUID() return n")
            .unwrap()
            .is_none());
    }

    /// Clearing the lines drops the recorded guid with them, the same way it drops the subject.
    #[test]
    fn clearing_the_tooltip_drops_the_recorded_unit_guid() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "target",
            crate::script::UnitState {
                exists: true,
                name: Some("Hogger".into()),
                guid: 0x7,
                ..Default::default()
            }
            .into(),
        );
        s.run(r#"tip = CreateFrame("GameTooltip", "CATipGuid2")"#)
            .unwrap();
        s.run(r#"tip:SetUnit("target")"#).unwrap();
        assert_eq!(s.arity("tip:GetUnitGUID()").unwrap(), 2);
        s.run("tip:ClearLines()").unwrap();
        assert_eq!(
            s.arity("tip:GetUnitGUID()").unwrap(),
            0,
            "a cleared tooltip shows no unit"
        );
    }

    #[test]
    fn get_owner_answers_the_frame_set_owner_was_given() {
        let s = tip_with_sword();
        s.run(
            r#"
            parent = CreateFrame("Frame", "CAOwner")
            tip:SetOwner(parent, "ANCHOR_RIGHT")
            "#,
        )
        .unwrap();
        assert_eq!(
            s.eval::<String>("return tip:GetOwner():GetName()").unwrap(),
            "CAOwner",
            "the real frame object, callable"
        );
    }

    /// The point of the function is being passable *by name* as a handler, so the test does that
    /// rather than calling it directly — storing it and invoking it the way `HookScript` would.
    #[test]
    fn game_tooltip_hide_is_a_value_a_handler_slot_can_hold() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<String>("return type(GameTooltip_Hide)").unwrap(),
            "function",
            "nil here is what raised inside HookScript and aborted pfUI's module loop"
        );
        // A stand-in for FrameXML's frame (a bare VM has no `GameTooltip`), which also pins *which*
        // call it makes: `GameTooltip:Hide()`, as a method on that global, read at call time rather
        // than captured when the chunk loaded.
        s.run("hidden = 0 GameTooltip = { Hide = function(self) hidden = hidden + 1 end }")
            .unwrap();
        s.run("local h = GameTooltip_Hide h()").unwrap();
        assert_eq!(
            s.eval::<i64>("return hidden").unwrap(),
            1,
            "called through a stored reference, it hides the tooltip"
        );
    }

    /// Each `OnTooltipSet*` fires once the content `Set*` has written its last line, with the
    /// getter for it already answering, and the aura builder fires none.
    #[test]
    fn the_set_scripts_fire_after_the_lines_with_the_getters_answering() {
        use crate::script::SpellTooltipView;
        let mut s = tip_with_sword();
        s.set_spell_tooltip(
            133,
            SpellTooltipView {
                name: "Fireball".into(),
                description: "Hurls a fiery ball.".into(),
                ..Default::default()
            },
        );
        s.set_unit(
            "target",
            crate::script::UnitState {
                exists: true,
                name: Some("Hogger".into()),
                ..Default::default()
            }
            .into(),
        );
        s.set_auras(
            "player",
            Some(vec![crate::script::AuraState {
                spell_id: 133,
                name: Some("Fireball".into()),
                helpful: true,
                ..Default::default()
            }]),
        );
        s.run(
            r#"
            seen = {}
            local function note(kind, what) table.insert(seen, kind .. ":" .. tostring(what) .. ":" .. tip:NumLines()) end
            tip:HookScript("OnTooltipSetItem", function() local _, _, id = this:GetItem() note("item", id) end)
            tip:HookScript("OnTooltipSetSpell", function() local _, _, id = this:GetSpell() note("spell", id) end)
            tip:HookScript("OnTooltipSetUnit", function() local _, unit = this:GetUnit() note("unit", unit) end)
            tip:SetHyperlink("item:25:0:0:0")
            tip:SetSpellByID(133)
            tip:SetUnit("target")
            tip:SetUnitBuff("player", 1)
            auraSpell = select(3, tip:GetSpell())
        "#,
        )
        .unwrap();
        let seen = s.eval::<String>("return table.concat(seen, ',')").unwrap();
        let lines = |kind: &str| {
            seen.split(',')
                .find(|e| e.starts_with(kind))
                .and_then(|e| e.rsplit(':').next())
                .and_then(|n| n.parse::<i64>().ok())
                .unwrap_or(0)
        };
        assert!(
            seen.starts_with("item:25:")
                && seen.contains(",spell:133:")
                && seen.contains(",unit:target:"),
            "one script per content kind, in order, each reading its own getter: {seen}"
        );
        assert!(
            lines("item") > 0 && lines("spell") > 0 && lines("unit") > 0,
            "{seen}"
        );
        assert_eq!(
            seen.split(',').count(),
            3,
            "the aura builder fires no OnTooltipSetSpell: {seen}"
        );
        assert_eq!(
            s.eval::<i64>("return auraSpell").unwrap(),
            133,
            "but GetSpell still names the aura's spell"
        );
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    /// A spell whose view is still in flight shows its name; the id is known, so the subject is
    /// recorded and the script fires for it.
    #[test]
    fn a_spell_shown_by_its_name_alone_still_names_its_id() {
        let mut s = UiScript::new().unwrap();
        s.set_auras(
            "player",
            Some(vec![crate::script::AuraState {
                spell_id: 1243,
                name: Some("Power Word: Fortitude".into()),
                helpful: true,
                ..Default::default()
            }]),
        );
        s.run(r#"tip = CreateFrame("GameTooltip", "CAFallbackTip") tip:SetUnitBuff("player", 1)"#)
            .unwrap();
        assert_eq!(
            s.eval::<(String, String, i64)>("return tip:GetSpell()")
                .unwrap(),
            ("Power Word: Fortitude".to_string(), String::new(), 1243),
            "the rank position is the empty string, never nil"
        );
    }

    /// The world hovers fire their scripts too: the unit plate `OnTooltipSetUnit`, the object
    /// plate `OnTooltipSetGameObject`, whose getter answers the spawn's guid third.
    #[test]
    fn the_world_hovers_fire_their_set_scripts() {
        let mut s = UiScript::new().unwrap();
        s.run(
            r#"
            CreateFrame("Frame", "UIParent")
            CreateFrame("GameTooltip", "GameTooltip"):Hide()
            seen = {}
            GameTooltip:HookScript("OnTooltipSetUnit", function() table.insert(seen, "unit:" .. GameTooltip:NumLines()) end)
            GameTooltip:HookScript("OnTooltipSetGameObject", function()
                local name, id, guid = GameTooltip:GetGameObject()
                table.insert(seen, "object:" .. name .. ":" .. id .. ":" .. tostring(guid))
            end)
        "#,
        )
        .unwrap();
        s.set_unit(
            "mouseover",
            crate::script::UnitState {
                exists: true,
                name: Some("Small Crag Boar".into()),
                guid: 0x11,
                ..Default::default()
            }
            .into(),
        );
        assert!(s.world_tooltip_unit("mouseover"));
        assert!(s.world_tooltip_gameobject(
            "Copper Vein",
            Some(1731),
            Some(0xF110_0000_06C3_0000),
            &[],
            None
        ));
        assert_eq!(
            s.eval::<String>("return table.concat(seen, ',')").unwrap(),
            "unit:1,object:Copper Vein:1731:0xF110000006C30000"
        );
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }
}

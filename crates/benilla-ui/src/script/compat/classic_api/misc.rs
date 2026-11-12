//! The small ClassicAPI namespaces with one or two functions each: `Currency`
//! (`C_CurrencyInfo`), `Events` (`C_EventUtils` + `GetFramesRegisteredForEvent`), `System`, and
//! `Combat`. Grouped in one file because a file per function would say less than this header does.
//!
//! Not built, each for want of state rather than by choice (`docs/ADDON_COMPAT.md` carries the same
//! list):
//! - `CopyToClipboard(text[, removeMarkup])`: `benilla-ui` is deliberately engine-free — no
//!   windowing, no OS handles — and a clipboard is an OS capability. The workspace does pull
//!   `arboard` in, but only behind the app's dev tooling; reaching it from here would mean a new
//!   host-callback seam through `Model`, which is a real plumbing job and not a binding.
//! - `StartAttack`/`StopAttack`: these are 1.12's own verbs, not ClassicAPI additions, and benilla
//!   has not built either yet. Registering them from `compat/` would put a stock gap in the wrong
//!   layer and hide it from the reference-surface accounting; they belong beside the other combat
//!   verbs when the attack-request plumbing lands.
//! - `TargetTotem`: `totem.rs` holds a slot's summon spell, not the creature it spawned, so there
//!   is no guid to target.

use mlua::{Lua, Table, Value};

use crate::script::Model;

/// The most copper a `u32` money field holds; both formatters clamp to it.
const MAX_COPPER: f64 = 4_294_967_295.0;

/// The inline coin icon after a count: one cell of the `UI-MoneyIcons` sheet (four cells across),
/// sized by the two `%d`s. `cell` is 0 gold, 1 silver, 2 copper.
fn coin_icon_format(cell: u32) -> String {
    format!(
        "%d|TInterface\\MoneyFrame\\UI-MoneyIcons:%d:%d:2:0:4:1:{}:{}:0:1|t",
        cell,
        cell + 1
    )
}

/// One coin part: the localized global format string `global` when the locale layer defines one,
/// `fallback` otherwise, run through Lua's own `string.format` so an override may use any
/// directive the VM takes.
fn coin_part(lua: &Lua, global: &str, fallback: &str, args: &[i64]) -> mlua::Result<String> {
    let fmt = match lua.globals().get::<Value>(global)? {
        Value::String(s) => s.to_string_lossy(),
        _ => fallback.to_string(),
    };
    let format: mlua::Function = lua.globals().get::<Table>("string")?.get("format")?;
    let mut call = mlua::MultiValue::new();
    call.push_back(Value::String(lua.create_string(&fmt)?));
    for a in args {
        call.push_back(Value::Integer(*a));
    }
    format.call::<String>(call)
}

fn split_coins(copper: u64) -> [i64; 3] {
    [
        (copper / 10_000) as i64,
        (copper / 100 % 100) as i64,
        (copper % 100) as i64,
    ]
}

fn number_arg(v: &Value) -> Option<f64> {
    match v {
        Value::Integer(i) => Some(*i as f64),
        Value::Number(n) => Some(*n),
        _ => None,
    }
}

/// `GetCoinText(amount [, separator])`: the nonzero coin parts in words, gold first, joined by
/// `separator` (`", "`); the empty string for nothing. Fractions of a copper are dropped.
fn coin_text(lua: &Lua, (amount, separator): (Value, Value)) -> mlua::Result<String> {
    let Some(amount) = number_arg(&amount) else {
        return Err(mlua::Error::runtime(
            "Usage: GetCoinText(amount [,separator])",
        ));
    };
    let separator = match &separator {
        Value::String(s) => s.to_string_lossy(),
        Value::Integer(i) => i.to_string(),
        Value::Number(n) => n.to_string(),
        _ => ", ".to_string(),
    };
    let copper = if amount.is_nan() {
        0
    } else {
        amount.clamp(0.0, MAX_COPPER) as u64
    };
    let names = [
        ("GOLD_AMOUNT", "%d Gold"),
        ("SILVER_AMOUNT", "%d Silver"),
        ("COPPER_AMOUNT", "%d Copper"),
    ];
    let mut parts = Vec::new();
    for (count, (global, fallback)) in split_coins(copper).into_iter().zip(names) {
        if count != 0 {
            parts.push(coin_part(lua, global, fallback, &[count])?);
        }
    }
    Ok(parts.join(&separator))
}

/// `GetCoinTextureString(amount [, fontHeight])`: the nonzero coin parts as counts with inline
/// coin icons, space-separated; nothing at all is `0` and a copper icon. The amount is rounded to
/// the nearest copper and the icon height defaults to 14.
fn coin_texture_string(lua: &Lua, (amount, height): (Value, Value)) -> mlua::Result<String> {
    let Some(amount) = number_arg(&amount) else {
        return Err(mlua::Error::runtime(
            "Usage: GetCoinTextureString(amount [, fontHeight])",
        ));
    };
    let copper = if amount.is_nan() {
        0
    } else {
        amount.round().clamp(0.0, MAX_COPPER) as u64
    };
    let height = number_arg(&height).map_or(14, |h| h.clamp(-1.0e6, 1.0e6) as i64);
    let names = [
        "GOLD_AMOUNT_TEXTURE",
        "SILVER_AMOUNT_TEXTURE",
        "COPPER_AMOUNT_TEXTURE",
    ];
    let mut parts = Vec::new();
    for (cell, (count, global)) in split_coins(copper).into_iter().zip(names).enumerate() {
        // Copper is the part that stands in for an amount of nothing.
        if count != 0 || (copper == 0 && cell == 2) {
            let fallback = coin_icon_format(cell as u32);
            parts.push(coin_part(lua, global, &fallback, &[count, height, height])?);
        }
    }
    Ok(parts.join(" "))
}

/// `C_CurrencyInfo`, and the same two formatters as bare globals: each pair is one function under
/// two names. 1.12's FrameXML defines neither, so these are the only copies.
fn currency_info(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    let g = lua.globals();
    let text = lua.create_function(coin_text)?;
    let texture = lua.create_function(coin_texture_string)?;
    t.set("GetCoinText", text.clone())?;
    t.set("GetCoinTextureString", texture.clone())?;
    g.set("GetCoinText", text)?;
    g.set("GetCoinTextureString", texture)?;

    // `Constants.MoneyFormattingConstants`: the gold count above which a money string that asks
    // for it drops its copper. `Constants` is shared with other sections, so an existing table is
    // added to.
    let constants = match g.get::<Value>("Constants")? {
        Value::Table(t) => t,
        _ => {
            let t = lua.create_table()?;
            g.set("Constants", t.clone())?;
            t
        }
    };
    let money = lua.create_table()?;
    money.set("GOLD_REWARD_THRESHOLD_TO_HIDE_COPPER", 10)?;
    constants.set("MoneyFormattingConstants", money)?;
    Ok(t)
}

/// The 1.12.1 client's own event-name table (`reference/1.12-event-catalog.tsv`, the
/// `eventId<TAB>name` rows of the array the engine builds its dispatch table from).
const EVENT_CATALOG: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../reference/1.12-event-catalog.tsv"
));

/// The events the injected libraries add to that table, as this client emits them. ClassicAPI's
/// are the ones its `docs/API.md` documents as events, except `COMBAT_LOG_EVENT`, which the same
/// document names as the example of an event that is not registered; nampower's and SuperWoW's
/// are the ones their modules here fire.
const DLL_EVENTS: &[&str] = &[
    // ClassicAPI
    "ACTION_RANGE_CHECK_UPDATE",
    "ACTION_USABLE_CHANGED",
    "BAG_UPDATE_DELAYED",
    "COMBAT_LOG_EVENT_UNFILTERED",
    "CURSOR_CHANGED",
    "DYNAMIC_GOSSIP_POI_UPDATED",
    "EQUIPMENT_SETS_CHANGED",
    "EQUIPMENT_SWAP_FINISHED",
    "EQUIPMENT_SWAP_PENDING",
    "FACTION_STANDING_CHANGED",
    "GLOBAL_MOUSE_DOWN",
    "GLOBAL_MOUSE_UP",
    "HEARTHSTONE_BOUND",
    "INCOMING_RESURRECT_CHANGED",
    "INVENTORY_SEARCH_UPDATE",
    "LEARNED_SPELL_IN_SKILL_LINE",
    "LOOT_HISTORY_FULL_UPDATE",
    "LOOT_HISTORY_ROLL_CHANGED",
    "LOOT_HISTORY_ROLL_COMPLETE",
    "LOOT_SCAN_COMPLETED",
    "LOSS_OF_CONTROL_ADDED",
    "LOSS_OF_CONTROL_UPDATE",
    "MAP_EXPLORATION_UPDATED",
    "MODIFIER_STATE_CHANGED",
    "NAME_PLATE_CREATED",
    "NAME_PLATE_UNIT_ADDED",
    "NAME_PLATE_UNIT_REMOVED",
    "PLAYER_AVG_ITEM_LEVEL_READY",
    "PLAYER_EQUIPMENT_CHANGED",
    "PLAYER_FOCUS_CHANGED",
    "PLAYER_MOUNT_DISPLAY_CHANGED",
    "PLAYER_SOFT_ENEMY_CHANGED",
    "PLAYER_SOFT_FRIEND_CHANGED",
    "PLAYER_SOFT_INTERACT_CHANGED",
    "PLAYER_SWING",
    "PLAYER_SWING_RANGE_UPDATE",
    "PLAYER_TOTEM_UPDATE",
    "PVP_TIMER_UPDATE",
    "QUEST_ACCEPTED",
    "QUEST_QUERY_COMPLETE",
    "QUEST_REMOVED",
    "QUEST_TURNED_IN",
    "SELF_RES_SPELL_CHANGED",
    "SOUNDKIT_FINISHED",
    "SPELL_ACTIVATION_OVERLAY_GLOW_HIDE",
    "SPELL_ACTIVATION_OVERLAY_GLOW_SHOW",
    "SPELL_ACTIVATION_OVERLAY_HIDE",
    "SPELL_ACTIVATION_OVERLAY_SHOW",
    "UI_SCALE_CHANGED",
    "UNIT_AREA_CHANGED",
    "UNIT_AURA_DELTA",
    "UNIT_CONNECTION",
    "UNIT_DISTANCE_CHECK_UPDATE",
    "UNIT_IN_RANGE_UPDATE",
    "UNIT_MAXPOWER",
    "UNIT_POWER_FREQUENT",
    "UNIT_POWER_UPDATE",
    "UNIT_SPELL_HASTE",
    "UNIT_TARGET",
    "UNIT_TARGETABLE_CHANGED",
    "UPDATE_INVENTORY_DURABILITY",
    "UPDATE_SHAPESHIFT_FORM",
    "USER_WAYPOINT_UPDATED",
    "WEAPON_SLOT_CHANGED",
    "WEAR_EQUIPMENT_SET",
    // nampower
    "AURA_CAST_ON_OTHER",
    "AURA_CAST_ON_SELF",
    "AUTO_ATTACK_OTHER",
    "AUTO_ATTACK_SELF",
    "BUFF_ADDED_OTHER",
    "BUFF_ADDED_SELF",
    "BUFF_REMOVED_OTHER",
    "BUFF_REMOVED_SELF",
    "BUFF_UPDATE_DURATION_SELF",
    "DAMAGE_SHIELD_OTHER",
    "DAMAGE_SHIELD_SELF",
    "DEBUFF_ADDED_OTHER",
    "DEBUFF_ADDED_SELF",
    "DEBUFF_REMOVED_OTHER",
    "DEBUFF_REMOVED_SELF",
    "DEBUFF_UPDATE_DURATION_SELF",
    "ENVIRONMENTAL_DMG_OTHER",
    "ENVIRONMENTAL_DMG_SELF",
    "SPELL_DAMAGE_EVENT_OTHER",
    "SPELL_DAMAGE_EVENT_SELF",
    "SPELL_DELAYED_SELF",
    "SPELL_DISPEL_BY_OTHER",
    "SPELL_DISPEL_BY_SELF",
    "SPELL_ENERGIZE_BY_OTHER",
    "SPELL_ENERGIZE_BY_SELF",
    "SPELL_ENERGIZE_ON_SELF",
    "SPELL_FAILED_OTHER",
    "SPELL_GO_OTHER",
    "SPELL_GO_SELF",
    "SPELL_HEAL_BY_OTHER",
    "SPELL_HEAL_BY_SELF",
    "SPELL_HEAL_ON_SELF",
    "SPELL_MISS_OTHER",
    "SPELL_MISS_SELF",
    "SPELL_QUEUE_EVENT",
    "SPELL_START_OTHER",
    "SPELL_START_SELF",
    "UNIT_DIED",
    // SuperWoW
    "PLAYER_GUILD_UPDATE_GUID",
    "RAW_COMBATLOG",
    "UNIT_AURA_GUID",
    "UNIT_CASTEVENT",
    "UNIT_COMBAT_GUID",
    "UNIT_DYNAMIC_FLAGS_GUID",
    "UNIT_ENERGY_GUID",
    "UNIT_FLAGS_GUID",
    "UNIT_HEALTH_GUID",
    "UNIT_INVENTORY_CHANGED_GUID",
    "UNIT_MANA_GUID",
    "UNIT_MODEL_CHANGED_GUID",
    "UNIT_NAME_UPDATE_GUID",
    "UNIT_PET_GUID",
    "UNIT_PORTRAIT_UPDATE_GUID",
    "UNIT_RAGE_GUID",
];

/// Whether `name` is an event a frame of this client can be sent: the 1.12 table or one of
/// [`DLL_EVENTS`]. Built on first use.
fn is_known_event(name: &str) -> bool {
    static KNOWN: std::sync::OnceLock<std::collections::HashSet<&'static str>> =
        std::sync::OnceLock::new();
    KNOWN
        .get_or_init(|| {
            EVENT_CATALOG
                .lines()
                .filter(|l| !l.starts_with('#'))
                .filter_map(|l| l.split('\t').nth(1))
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .chain(DLL_EVENTS.iter().copied())
                .collect()
        })
        .contains(name)
}

/// `C_EventUtils.IsEventValid(name)`: a boolean, false for anything but a known event's exact
/// name.
fn event_utils(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set(
        "IsEventValid",
        lua.create_function(|_, name: Value| {
            Ok(match name {
                Value::String(s) => s.to_str().is_ok_and(|n| is_known_event(&n)),
                _ => false,
            })
        })?,
    )?;
    Ok(t)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    g.set("C_CurrencyInfo", currency_info(lua)?)?;
    g.set("C_EventUtils", event_utils(lua)?)?;

    // `FlashClientIcon([briefly])`: ask the window manager for attention, the one portable request
    // there is (`benilla-app`'s `window_attention`). It is dropped while the window has focus, as
    // the reference's flash is; `briefly` picks between two Windows flash counts and has nothing
    // to pick between here.
    g.set(
        "FlashClientIcon",
        lua.create_function(|lua, _briefly: Value| {
            lua.app_data_mut::<Model>()
                .expect("model app_data")
                .attention_requests
                .push(false);
            Ok(())
        })?,
    )?;

    // `GetFramesRegisteredForEvent(event)`: the registry's own list for that event, in registration
    // order — the same order `fire_event` walks (`script/tick.rs`), so a caller inspecting it sees
    // dispatch order and not an arbitrary one. An event nothing registered answers an empty table,
    // never nil, so `#result` is always safe.
    g.set(
        "GetFramesRegisteredForEvent",
        lua.create_function(|lua, event: Option<String>| {
            let out = lua.create_table()?;
            let Some(event) = event else { return Ok(out) };
            let handles = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                model
                    .event_to_frames
                    .get(&event)
                    .cloned()
                    .unwrap_or_default()
            };
            for (i, h) in (1..).zip(handles) {
                let id = {
                    let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                    model.frame_id(h)
                };
                out.set(i, crate::script::object::frame_wrapper(lua, id)?)?;
            }
            Ok(out)
        })?,
    )?;

    // `GetPhysicalScreenSize()`: the UI screen rect's own size. Deviation worth knowing: modern
    // WoW's returns true *device* pixels, where this is the logical rect the host pushes through
    // `set_screen_size` — the two differ under a non-1 UI scale or DPI factor, which this crate
    // cannot see. Callers use it for aspect and rough layout, which the logical size answers.
    g.set(
        "GetPhysicalScreenSize",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok((model.screen.width(), model.screen.height()))
        })?,
    )?;

    // `InCombatLockdown()`: always false, and that is the honest answer rather than a stub — the
    // lockdown exists on modern clients to refuse secure-frame edits mid-combat, and 1.12 has no
    // secure-template system at all, so nothing here is ever locked down.
    g.set("InCombatLockdown", lua.create_function(|_, ()| Ok(false))?)?;

    // `Ambiguate(fullName, context)`: 4.x's cross-realm name shortener, which strips a
    // `Name-Realm` suffix when the context says the realm is implied.
    //
    // **The identity function on the part that matters**, and that is the answer rather than a
    // stub: 1.12 has no connected realms and no cross-realm names, so a unit name here never
    // carries a realm and there is nothing to strip. The `-Realm` split is still applied, because
    // a *custom* realm can hand out a hyphenated name and the caller's whole purpose is to get the
    // short one; `"none"` is the context every caller in the corpus passes and it means "always
    // strip", which is what this does unconditionally. A nil name answers nil, as upstream does.
    g.set(
        "Ambiguate",
        lua.create_function(|_, (name, _context): (Option<String>, Option<String>)| {
            Ok(name.map(|n| match n.split_once('-') {
                Some((short, _realm)) if !short.is_empty() => short.to_string(),
                _ => n,
            }))
        })?,
    )?;

    // `GetQuestDifficultyColor(level)`: 2.x's rename of 1.12's own `GetDifficultyColor`, which is
    // FrameXML's (`reference/1.12-globals.tsv` files it under `framexml`) and so is loaded off the
    // player's chain after this. Registered as a **forwarder** rather than a copy of the table, so
    // the colours are whatever that file says and the two spellings cannot drift; a VM with no
    // FrameXML answers nil, which is what the name did before.
    g.set(
        "GetQuestDifficultyColor",
        lua.create_function(|lua, level: Value| {
            let f: Option<mlua::Function> = lua.globals().get("GetDifficultyColor")?;
            match f {
                Some(f) => f.call::<Value>(level),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    // `GetUnitSpeed(unit)`: 3.x's current, running and swim speeds in yards per second.
    //
    // **Not built**, and the reason is that answering would be inventing the number: 1.12 sends no
    // speed field for any unit — `MOVEMENTFLAG`s and the server's speed packets are not in this
    // client's unit model at all — so the only honest answer is the absent one. Its single caller
    // here already reads it that way, gated on `if GetUnitSpeed then` and falling back to a
    // distance-over-time estimate of its own (`Map/Extras.lua:418`), which is a better number than
    // anything this could make up. Listed in `docs/ADDON_COMPAT.md` rather than registered,
    // because a registered `0` would read as "standing still" forever.

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    #[test]
    /// Uses `PLAYER_MONEY` deliberately: the VM installs its own listeners for lifecycle events
    /// (`EventUtil`'s watcher takes `PLAYER_LOGIN`/`ADDON_LOADED`), so asserting an exact count on
    /// one of those would couple this test to whatever else `compat/` registers.
    fn get_frames_registered_for_event_reads_the_registry_in_dispatch_order() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"
            a = CreateFrame("Frame", "RegA")
            b = CreateFrame("Frame", "RegB")
            a:RegisterEvent("PLAYER_MONEY")
            b:RegisterEvent("PLAYER_MONEY")
            "#,
        )
        .unwrap();

        assert_eq!(
            s.eval::<i64>(r#"return table.getn(GetFramesRegisteredForEvent("PLAYER_MONEY"))"#)
                .unwrap(),
            2
        );
        // Registration order, which is also the order `fire_event` walks.
        assert_eq!(
            s.eval::<String>(
                r#"local f = GetFramesRegisteredForEvent("PLAYER_MONEY") return f[1]:GetName()"#
            )
            .unwrap(),
            "RegA"
        );
        assert_eq!(
            s.eval::<String>(
                r#"local f = GetFramesRegisteredForEvent("PLAYER_MONEY") return f[2]:GetName()"#
            )
            .unwrap(),
            "RegB"
        );

        // An event nothing registered is an empty table, not nil, so `#`/`getn` is always safe.
        assert_eq!(
            s.eval::<i64>(r#"return table.getn(GetFramesRegisteredForEvent("NOT_AN_EVENT"))"#)
                .unwrap(),
            0
        );
    }

    #[test]
    fn screen_size_follows_the_pushed_rect() {
        let mut s = UiScript::new().unwrap();
        // The VM's own default until the host pushes one.
        assert_eq!(
            s.eval::<(f64, f64)>("return GetPhysicalScreenSize()")
                .unwrap(),
            (1024.0, 768.0)
        );
        s.set_screen_size(1920.0, 1080.0);
        assert_eq!(
            s.eval::<(f64, f64)>("return GetPhysicalScreenSize()")
                .unwrap(),
            (1920.0, 1080.0)
        );
    }

    #[test]
    fn in_combat_lockdown_is_always_false_because_1_12_has_no_secure_frames() {
        let s = UiScript::new().unwrap();
        assert!(!s.eval::<bool>("return InCombatLockdown()").unwrap());
    }

    #[test]
    fn coin_text_names_the_nonzero_coins_and_honours_the_locale_strings() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<Vec<String>>(
                r#"return { GetCoinText(123456), GetCoinText(123456, " "), GetCoinText(5),
                            GetCoinText(0), GetCoinText(-5), GetCoinText(10001),
                            GetCoinText(99.9), GetCoinText(1e12),
                            C_CurrencyInfo.GetCoinText(100) }"#
            )
            .unwrap(),
            vec![
                "12 Gold, 34 Silver, 56 Copper",
                "12 Gold 34 Silver 56 Copper",
                "5 Copper",
                "",
                "",
                "1 Gold, 1 Copper",
                "99 Copper",
                "429496 Gold, 72 Silver, 95 Copper",
                "1 Silver",
            ]
        );
        assert!(s
            .eval::<bool>("return GetCoinText == C_CurrencyInfo.GetCoinText")
            .unwrap());
        assert!(s
            .eval::<String>(
                r#"local ok, err = pcall(GetCoinText, "x") return tostring(ok) .. tostring(err)"#
            )
            .unwrap()
            .contains("Usage: GetCoinText(amount [,separator])"));
        s.run(r#"GOLD_AMOUNT = "%dg""#).unwrap();
        assert_eq!(s.eval::<String>("return GetCoinText(20000)").unwrap(), "2g");
    }

    #[test]
    fn coin_texture_string_is_counts_with_inline_icons() {
        let s = UiScript::new().unwrap();
        let icon = |h: u32, cell: u32| {
            format!(
                "|TInterface\\MoneyFrame\\UI-MoneyIcons:{h}:{h}:2:0:4:1:{cell}:{}:0:1|t",
                cell + 1
            )
        };
        assert_eq!(
            s.eval::<String>("return GetCoinTextureString(123456)")
                .unwrap(),
            format!("12{} 34{} 56{}", icon(14, 0), icon(14, 1), icon(14, 2))
        );
        assert_eq!(
            s.eval::<Vec<String>>(
                "return { GetCoinTextureString(0), GetCoinTextureString(-3), \
                          GetCoinTextureString(100, 10), GetCoinTextureString(0.6), \
                          C_CurrencyInfo.GetCoinTextureString(10001) }"
            )
            .unwrap(),
            vec![
                format!("0{}", icon(14, 2)),
                format!("0{}", icon(14, 2)),
                format!("1{}", icon(10, 1)),
                format!("1{}", icon(14, 2)),
                format!("1{} 1{}", icon(14, 0), icon(14, 2)),
            ]
        );
        assert!(!s
            .eval::<bool>("return (pcall(GetCoinTextureString, nil))")
            .unwrap());
        s.run(r#"COPPER_AMOUNT_TEXTURE = "%dc""#).unwrap();
        assert_eq!(
            s.eval::<String>("return GetCoinTextureString(7)").unwrap(),
            "7c"
        );
        assert_eq!(
            s.eval::<i64>(
                "return Constants.MoneyFormattingConstants.GOLD_REWARD_THRESHOLD_TO_HIDE_COPPER"
            )
            .unwrap(),
            10
        );
    }

    #[test]
    fn flash_client_icon_queues_one_attention_request_and_answers_nothing() {
        let mut s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>(
                "return select('#', FlashClientIcon()) + select('#', FlashClientIcon(true))"
            )
            .unwrap(),
            0
        );
        assert_eq!(s.take_attention_requests(), [false, false]);
    }
}

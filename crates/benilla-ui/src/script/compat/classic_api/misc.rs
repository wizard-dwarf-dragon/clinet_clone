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
//! - `C_EventUtils.IsEventValid(eventName)`: nothing in this crate knows the valid-event set.
//!   `RegisterEvent` accepts any string (`script/event.rs`), and the only 1.12 event catalogue is
//!   `reference/1.12-events.tsv`, a test fixture that is not compiled in. Answering `true` for
//!   everything would make the getter a lie an addon branches on; answering from a half-known set
//!   would be worse.
//! - `GetInstanceInfo()`: `script/instance.rs` feeds only the instance *type* (`IsInInstance`'s
//!   second return). The modern tuple additionally wants the instance name, a difficulty index and
//!   name, and the max-player count — none of which this client tracks, and the first of which
//!   would have to be guessed from zone text.
//! - `StartAttack`/`StopAttack`: these are 1.12's own verbs, not ClassicAPI additions, and benilla
//!   has not built either yet. Registering them from `compat/` would put a stock gap in the wrong
//!   layer and hide it from the reference-surface accounting; they belong beside the other combat
//!   verbs when the attack-request plumbing lands.
//! - `Totem`'s `GetTotemTimeLeft`/`GetTotemDuration`/`TargetTotem`: no totem state exists in the
//!   model at all — 1.12's own totem bar is unbuilt, so there is nothing to wrap. **`GetTotemInfo`
//!   and the slot constants have since moved to `totem.rs`**, not because the data appeared but
//!   because the absence turned out to cost most of pfUI's UI (it keys a table with the constants
//!   at module scope, and pfUI loops its modules with no `pcall`). That file explains the trade;
//!   the three above stay unbuilt because nothing reaches them at load time.
//! - `Tracking` (`GetNumTrackingTypes`/`GetTrackingInfo`/`SetTracking`): `Model::tracking` is the
//!   one *active* tracking aura (behind the stock `GetTrackingTexture`), not the enumerable list of
//!   known tracking spells these three index into.

use mlua::{Lua, Table, Value};

use crate::script::Model;

/// `C_CurrencyInfo`. Only `GetCoinTextureString`, and it delegates: 1.12 defines that function in
/// FrameXML's own `MoneyFrame.lua`, loaded off the player's patch chain *after* this installs, so
/// the real one is the authority and a Rust copy would be both a second source of truth and dead
/// (FrameXML's would overwrite a bare global of the same name anyway). This reads the global at
/// call time and answers nil before FrameXML has loaded.
fn currency_info(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set(
        "GetCoinTextureString",
        lua.create_function(|lua, (amount, font_height): (Value, Option<Value>)| {
            let Ok(f) = lua.globals().get::<mlua::Function>("GetCoinTextureString") else {
                return Ok(Value::Nil);
            };
            match font_height {
                Some(h) => f.call::<Value>((amount, h)),
                None => f.call::<Value>(amount),
            }
        })?,
    )?;
    Ok(t)
}

/// `C_EventUtils`. `IsEventValid` is absent by design — see this file's header.
fn event_utils(lua: &Lua) -> mlua::Result<Table> {
    lua.create_table()
}

/// `C_Texture`: `GetAtlasInfo(name)`, which answers **nil for every name**.
///
/// That nil is the *answer*, not a stub. An atlas is a named rectangle inside a shipped sheet,
/// published by a table (`UiTextureAtlas`/`UiTextureAtlasMember`) that arrived in 4.x; 1.12 ships
/// no such table and no such sheets, so there is no atlas by any name and nothing could make one.
///
/// It is registered rather than left absent because the *presence of the getter* is what lets a
/// caller's guard work, and a missing namespace makes the common guard take the wrong branch.
/// Measured, in the addon this was found with:
///
/// ```text
/// if look.atlas and (not C_Texture or not C_Texture.GetAtlasInfo
///                    or C_Texture.GetAtlasInfo(look.atlas)) then
///     tex:SetAtlas(look.atlas)
/// else
///     tex:SetTexture(look.texture or look.fallback or ...)
/// ```
///
/// Its own comment says "an atlas this client lacks falls back to the texture", and with the
/// namespace absent the first two disjuncts are *true* — so it called `SetAtlas` on a client that
/// has no atlases and raised, inside the addon's own startup, which caught it and left the whole
/// addon disabled. With the getter here answering nil the condition is false and the fallback
/// texture is drawn, which is what the author meant. Every other atlas guard in the corpus has the
/// same shape.
///
/// `GetAtlasElementID` and the rest of the namespace are not built: they describe members of a
/// table this client does not have, and nothing in the corpus calls one.
fn texture_info(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set(
        "GetAtlasInfo",
        lua.create_function(|_, _name: Option<String>| Ok(Value::Nil))?,
    )?;
    Ok(t)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    g.set("C_CurrencyInfo", currency_info(lua)?)?;
    g.set("C_EventUtils", event_utils(lua)?)?;
    g.set("C_Texture", texture_info(lua)?)?;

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

    // `IsModifiedClick(action)`: whether the modifiers held match the binding for one of the
    // named click actions (`CHATLINK`, `SELFCAST`, `COMPAREITEMS`, …).
    //
    // 1.12 has the *bindings* — they are `SetModifiedClick`/`GetModifiedClick` over a handful of
    // CVar-backed rows, and its own FrameXML reads them with `GetModifiedClick("CHATLINK")` then
    // tests the key itself — but it registers no predicate that does both steps. So this is the
    // composition of two verbs this client already answers, not new state: the bound modifier
    // name for the action, then that modifier's own key test.
    //
    // An unknown action answers false rather than raising: every caller guards the name
    // (`Map/Nav.lua:161` is `IsModifiedClick and IsModifiedClick("CHATLINK")`) and a raise inside
    // a click handler would take the click's whole path with it.
    g.set(
        "IsModifiedClick",
        lua.create_function(|lua, action: Option<String>| {
            let Some(action) = action else {
                return Ok(false);
            };
            let g = lua.globals();
            let get: Option<mlua::Function> = g.get("GetModifiedClick")?;
            let Some(get) = get else {
                return Ok(false);
            };
            let bound: Option<String> = get.call(action.as_str())?;
            let Some(bound) = bound else {
                return Ok(false);
            };
            let down = |name: &str| -> mlua::Result<bool> {
                let f: Option<mlua::Function> = g.get(name)?;
                Ok(match f {
                    Some(f) => !matches!(f.call::<Value>(())?, Value::Nil | Value::Boolean(false)),
                    None => false,
                })
            };
            Ok(match bound.to_ascii_uppercase().as_str() {
                "SHIFT" => down("IsShiftKeyDown")?,
                "CTRL" => down("IsControlKeyDown")?,
                "ALT" => down("IsAltKeyDown")?,
                // `NONE`, and anything the table does not spell: no modifier is required, so a
                // plain click already is the modified click.
                "NONE" => true,
                _ => false,
            })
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

    /// Before FrameXML publishes its own `GetCoinTextureString`, the delegate answers nil rather
    /// than a second, drifting implementation.
    #[test]
    fn coin_texture_string_delegates_to_framexml() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<Option<String>>("return C_CurrencyInfo.GetCoinTextureString(100)")
                .unwrap(),
            None
        );
        // Stand in for FrameXML's own, and confirm the delegate reaches it and passes arguments.
        s.run(
            "function GetCoinTextureString(amount, h) return \
             tostring(amount) .. '/' .. tostring(h) end",
        )
        .unwrap();
        assert_eq!(
            s.eval::<String>("return C_CurrencyInfo.GetCoinTextureString(250)")
                .unwrap(),
            "250/nil"
        );
        assert_eq!(
            s.eval::<String>("return C_CurrencyInfo.GetCoinTextureString(250, 12)")
                .unwrap(),
            "250/12",
            "the optional font height is forwarded"
        );
    }
}

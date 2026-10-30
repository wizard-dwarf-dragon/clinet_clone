//! The two addons that branch *wrongly* on a 5.1-capable Lua, and what ClassicAPI does about each.
//!
//! benilla's parser takes `...` as an expression because ClassicAPI's 5.1 syntax backport does
//! (`third_party/lua-src/BENILLA.md`). That makes the corpus's era probe —
//!
//! ```lua
//! local lua51 = loadstring("return function(...) return ... end") and true or false
//! ```
//!
//! — answer true, here and on a real OctoWoW client alike, and 92 library files in 24 folders
//! branch on it. Nearly all of them branch *correctly*: the 5.1 body they then compile is one our
//! VM now runs. Two do not, and ClassicAPI carries a compensation for each; this module is the
//! same two, read off the DLL's own string pool, so that a player who drops those addons in gets
//! what they get on the real client rather than what the probe alone would give them.
//!
//! Neither fix is speculative and neither is always-on: each is gated on the addon actually being
//! present, so a session without it keeps a clean global namespace.

use mlua::Lua;

/// Both compensations, as one chunk.
///
/// ## Compost-2.0 rev 17406+ — `Erase`
///
/// Bundled by BigWigs and QuickHeal among others. On a 5.1 verdict it replaces most of its body
/// with stubs, reasoning that table recycling is pointless once the collector does it. For
/// `GetTable` and `Reclaim` that is harmless — both are pure recycling hints. `Erase` is not:
///
/// ```lua
/// if lua51 then function lib:Erase() return {} end
/// else          function lib:Erase(t) --[[ clears t in place ]] end
/// ```
///
/// The stub takes **no parameter at all**, so every `compost:Erase(t)` that clears in place
/// (rather than assigning the returned table) silently stops clearing. The reported casualty is
/// Puppeteer: `PTUnit:ClearAuras` erases its debuff-type and aura-id sets in place, so a dispel
/// type never leaves the set once applied — a cursed raid member keeps its curse colour after the
/// curse is cleaned, and `HasDebuffID` answers true for auras long gone.
///
/// Probed **by behaviour**, not by revision or addon name, so a Compost that already clears is
/// left alone. Re-checked on every `ADDON_LOADED` rather than once, because AceLibrary arbitrates
/// on the highest `$Revision` and ignores load order, so an addon loaded on demand mid-session
/// can install a newer copy's functions over ours. Repeating is cheap: the verdict is cached
/// against the function that earned it, so a settled check is two identity comparisons and only
/// an `Erase` we have never seen costs a probe.
///
/// ## Cartographer_Notes — `WorldMapDeathRelease`
///
/// It gates a release-spirit hook behind the same probe, treating a 5.1-capable Lua as a modern
/// client that has the `WorldMapDeathRelease` frame. 1.12's WorldMap never had one, so the modern
/// branch runs and indexes nil. An inert, hidden stub lets the hook succeed and do nothing —
/// which is the outcome vanilla had, where the branch never ran at all.
const FALLOUT: &str = r#"
local watcher = CreateFrame("Frame")

-- Compost-2.0 ---------------------------------------------------------------------------------
local vetted, replaced

local function ErasesInPlace(fn, lib)
    local probe = { a = 1 }
    local ok = pcall(fn, lib, probe)
    return ok and probe.a == nil
end

local function InPlaceErase(self, t)
    if type(t) ~= "table" then return end
    if self and self.var and self.var.disabled then return {} end
    setmetatable(t, nil)
    for k in pairs(t) do t[k] = nil end
    if table.setn then pcall(table.setn, t, 0) end
    return t
end

local function CheckCompost()
    if type(AceLibrary) ~= "function" and type(AceLibrary) ~= "table" then return end
    local ok, lib = pcall(AceLibrary, "Compost-2.0")
    if not ok or type(lib) ~= "table" or type(lib.Erase) ~= "function" then return end
    -- Settled already? Two identity comparisons and out.
    if lib.Erase == replaced or lib.Erase == vetted then return end
    if ErasesInPlace(lib.Erase, lib) then
        vetted = lib.Erase
        return
    end
    lib.Erase = InPlaceErase
    replaced = lib.Erase
end

-- Cartographer_Notes --------------------------------------------------------------------------
local function CheckCartographer()
    if WorldMapDeathRelease then return end
    if not IsAddOnLoaded("Cartographer") and not IsAddOnLoaded("Cartographer_Notes") then return end
    CreateFrame("Button", "WorldMapDeathRelease", WorldMapButton or UIParent):Hide()
end

watcher:RegisterEvent("ADDON_LOADED")
watcher:SetScript("OnEvent", function()
    CheckCompost()
    CheckCartographer()
end)
"#;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.load(FALLOUT)
        .set_name("benilla:lua51_probe_fallout")
        .exec()
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// The probe the whole module exists for answers true, which is the premise.
    #[test]
    fn the_era_probe_answers_true_so_the_fallout_is_real() {
        let s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>(
                r#"return (loadstring("return function(...) return ... end") and true or false) == true"#
            )
            .unwrap());
    }

    /// A stubbed `Erase` is replaced with one that clears in place; the caller's own table is the
    /// thing that has to change, since that is what Puppeteer relies on.
    #[test]
    fn a_stubbed_compost_erase_is_replaced_with_one_that_clears_in_place() {
        let mut s = UiScript::new().unwrap();
        s.run(
            r#"
            Compost = { var = {}, Erase = function() return {} end }
            function AceLibrary(name) if name == "Compost-2.0" then return Compost end end
            "#,
        )
        .unwrap();
        s.fire_event(
            "ADDON_LOADED",
            vec![crate::script::ScriptValue::Str("Puppeteer".into())],
        );
        assert_eq!(
            s.eval::<String>(
                r#"local t = { cursed = 1, n = 2 }
                   Compost:Erase(t)
                   return tostring(t.cursed) .. "/" .. tostring(t.n)"#
            )
            .unwrap(),
            "nil/nil",
            "the caller's own table must come back empty — assigning the return value is the \
             idiom that was never broken"
        );
    }

    /// A Compost that already clears is left exactly as it is: the probe is behavioural, so a
    /// future revision that fixes itself upstream must not be overwritten by ours.
    #[test]
    fn a_working_compost_erase_is_left_alone() {
        let mut s = UiScript::new().unwrap();
        s.run(
            r#"
            Marker = function(self, t) for k in pairs(t) do t[k] = nil end t.mine = true return t end
            Compost = { var = {}, Erase = Marker }
            function AceLibrary(name) if name == "Compost-2.0" then return Compost end end
            "#,
        )
        .unwrap();
        s.fire_event(
            "ADDON_LOADED",
            vec![crate::script::ScriptValue::Str("BigWigs".into())],
        );
        assert!(
            s.eval::<bool>("return Compost.Erase == Marker").unwrap(),
            "the vetted function must still be the addon's own"
        );
    }

    /// Cartographer's missing frame is stubbed only when Cartographer is there.
    #[test]
    fn the_world_map_death_release_stub_is_gated_on_cartographer() {
        let mut s = UiScript::new().unwrap();
        s.fire_event(
            "ADDON_LOADED",
            vec![crate::script::ScriptValue::Str("pfUI".into())],
        );
        assert!(
            s.eval::<bool>("return WorldMapDeathRelease == nil")
                .unwrap(),
            "no Cartographer, no stub — the namespace stays clean"
        );
    }
}

//! `ClassicAPI_ToggleUnitMenu`: the right-click unit dropdown, by unit token.
//!
//! 1.12 has the menu but no way to ask for one *by unit* — each frame carries its own dropdown and
//! its own hardcoded `which` (`PlayerFrameDropDown` says `"SELF"`, `TargetFrameDropDown` picks
//! between `"PLAYER"`, `"PARTY"` and `"RAID"` inline, and so on). An addon drawing its own unit
//! frames has no such dropdown, so ClassicAPI adds the one entry point that takes the unit and
//! works the `which` out.
//!
//! Built because **right-clicking a pfUI unit frame did nothing**: its frames route the click
//! through `SetAttribute("type2", "menu")` and that dispatch calls this by name
//! (`api/unitframes.lua:1301` calls it directly too, for the Clique path), so with the global
//! absent both routes reached a nil.
//!
//! Pure composition of stock verbs — `UnitPopup_ShowMenu`, `UIDropDownMenu_Initialize`,
//! `ToggleDropDownMenu` are all 1.12's — so it is a Lua chunk rather than a binding. The `which`
//! ladder is the union of what those per-frame dropdowns choose, in their order, restricted to the
//! menus this client's `UnitPopupMenus` actually defines (`SELF`, `PET`, `PARTY`, `RAID`,
//! `PLAYER`, `FRIEND`): an unknown `which` would open an empty menu, which reads as "right-click
//! is still broken".

use mlua::Lua;

/// `ClassicAPI_ToggleUnitMenu(unit)` plus the one dropdown frame it reuses.
const UNIT_MENU: &str = r#"
-- One shared dropdown, built on first use: `UIDropDownMenuTemplate` is FrameXML's and exists by
-- the time any addon can call this.
local function EnsureDropDown()
    if not ClassicAPI_UnitMenuDropDown then
        ClassicAPI_UnitMenuDropDown = CreateFrame(
            "Frame", "ClassicAPI_UnitMenuDropDown", UIParent, "UIDropDownMenuTemplate")
    end
    return ClassicAPI_UnitMenuDropDown
end

-- Which stock menu a unit gets. The order matters: the player is SELF even while in a party, and
-- the pet is PET even though it is also "not a player".
local function MenuFor(unit)
    if UnitIsUnit(unit, "player") then return "SELF" end
    if UnitIsUnit(unit, "pet") then return "PET" end
    if not UnitIsPlayer(unit) then
        -- An NPC: 1.12 has no NPC unit menu, and opening an empty PLAYER one would be worse than
        -- opening nothing. Reported as no menu so the caller's own fallback (if any) can run.
        return nil
    end
    if UnitInRaid and UnitInRaid(unit) then return "RAID" end
    if UnitInParty and UnitInParty(unit) then return "PARTY" end
    return "PLAYER"
end

function ClassicAPI_ToggleUnitMenu(unit)
    if not unit or unit == "" then return end
    if not UnitExists(unit) then return end
    local which = MenuFor(unit)
    if not which then return end

    local dd = EnsureDropDown()
    dd.unit = unit
    dd.which = which
    dd.name = UnitName(unit)
    -- Re-initialised per open: the unit behind one frame changes (target, mouseover), and a
    -- dropdown initialised once would keep answering for whoever it first saw.
    UIDropDownMenu_Initialize(dd, function()
        -- The frame, not its name. `UIDROPDOWNMENU_OPEN_MENU` holds a *name string* in 1.12 --
        -- which is why every stock initialiser that wants the frame writes
        -- `getglobal(UIDROPDOWNMENU_INIT_MENU)` -- and `UnitPopup_ShowMenu` indexes its first
        -- argument, so handing it the string raised at `UnitPopup.lua:136` and the menu never
        -- opened. `dd` is the frame this closure was built for, so it needs no lookup at all.
        UnitPopup_ShowMenu(dd, dd.which, dd.unit, dd.name)
    end, "MENU")
    ToggleDropDownMenu(1, nil, dd, "cursor", 0, 0)
end
"#;

pub(in crate::script) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.load(UNIT_MENU)
        .set_name("benilla:ClassicAPI_ToggleUnitMenu")
        .exec()
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// The initialiser hands `UnitPopup_ShowMenu` the dropdown **frame**.
    ///
    /// It used to pass `UIDROPDOWNMENU_OPEN_MENU`, which in 1.12 is a frame *name string* — every
    /// stock initialiser that wants the frame writes `getglobal(UIDROPDOWNMENU_INIT_MENU)` for
    /// exactly that reason. `UnitPopup_ShowMenu` indexes its first argument, so the string raised
    /// at `UnitPopup.lua:136` and right-clicking a unit frame opened nothing at all.
    ///
    /// The stock verbs are stubbed because they live in the player's own FrameXML chain, which a
    /// VM in a unit test does not load; what is under test is the argument this file passes.
    #[test]
    fn the_menu_initialiser_passes_the_dropdown_frame_not_its_name() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"
            -- Pre-made so `EnsureDropDown` short-circuits: `UIDropDownMenuTemplate` lives in the
            -- player's FrameXML, which a unit-test VM does not load.
            ClassicAPI_UnitMenuDropDown = CreateFrame("Frame", "ClassicAPI_UnitMenuDropDown")
            UIDROPDOWNMENU_OPEN_MENU = "SomeOtherDropDownName"
            seen_type = nil
            seen_which = nil
            function UnitExists(u) return 1 end
            function UnitIsUnit(a, b) return a == b and 1 or nil end
            function UnitIsPlayer(u) return 1 end
            function UnitName(u) return "Tester" end
            function UIDropDownMenu_Initialize(frame, init) init() end
            function ToggleDropDownMenu() end
            function UnitPopup_ShowMenu(dropdownMenu, which)
                seen_type = type(dropdownMenu)
                seen_which = which
            end
            ClassicAPI_ToggleUnitMenu("player")
        "#,
        )
        .unwrap();
        assert_eq!(
            s.eval::<String>("return tostring(seen_type)").unwrap(),
            "table",
            "a frame, not the name string in UIDROPDOWNMENU_OPEN_MENU"
        );
        assert_eq!(
            s.eval::<String>("return tostring(seen_which)").unwrap(),
            "SELF",
            "the player's own menu"
        );
    }
}

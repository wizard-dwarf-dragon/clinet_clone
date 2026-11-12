//! Addon compatibility for the vanilla-private-server client extensions this install bundles
//! (`docs/ADDON_COMPAT.md` at the repo root tracks what each one needs and what's here): benilla
//! has no `WoW.exe` and no DLL injection, so a DLL's Lua-facing contract is reimplemented here
//! natively, always on, rather than loaded. One file per tool, each an `install(lua)` in the same
//! shape every other `script/` module uses.

pub(in crate::script) mod classic_api;
mod nampower;
mod superwow;
pub(in crate::script) mod unitxp;
mod vanilla_helpers;

pub(super) fn install(lua: &mlua::Lua) -> mlua::Result<()> {
    superwow::install(lua)?;
    nampower::install(lua)?;
    unitxp::install(lua)?;
    vanilla_helpers::install(lua)?;
    classic_api::install(lua)
}

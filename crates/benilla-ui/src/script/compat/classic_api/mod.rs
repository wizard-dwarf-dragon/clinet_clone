//! ClassicAPI (<https://github.com/brues-code/ClassicAPI>) compatibility: 550+ functions and 50+
//! events across ~60 namespaces backported from modern WoW onto 1.12.1, plus a Lua 5.1 syntax
//! backport. That repo's own `docs/API.md` is the authoritative per-function spec (a point-in-time
//! names-only snapshot lives at `docs/classic-api-functions.md`, re-fetch upstream before
//! resuming); `docs/ADDON_COMPAT.md` tracks namespace-by-namespace status. One file per namespace
//! here, each a `pub(in crate::script) fn install(lua: &Lua) -> mlua::Result<()>` (a bare-global
//! namespace) or returning an `mlua::Table` (a `C_*` namespace), called from this file's own
//! `install`.
//!
//! **Both halves of the 5.1 backport are here, and both were maintainer calls:**
//!
//! * the *stdlib* half (`select`, `string.match`/`gmatch`/`reverse`, `math.fmod`/`modf`) in
//!   `stdlib_backport.rs`, which hands back the originals `script/lua50.rs` stashed before
//!   nil-ing them;
//! * the *syntax* half (`#`, `%`, `...` as an expression, `0x` hex, `[=[ ]=]`) in the Lua fork
//!   itself, `third_party/lua-src/BENILLA.md`. It is **not** free, which this comment used to
//!   claim: the fork had deliberately deleted the first three from 5.1's parser and 5.0-ified
//!   `read_numeral` to match stock 1.12, and the realm's addons are written against a client
//!   where ClassicAPI has put them back. SoftSpoken's nine load failures were all of them.
//!
//! Both are always-on, like everything in `compat/`, and both are the same trade: an addon that
//! feature-tests for a modern client now takes the modern branch. On this server, with ClassicAPI
//! loaded, that *is* the correct answer. `lua51_probe_fallout.rs` carries the two addons for
//! which it is not.
//!
//! Detection: [`CLASSIC_API_VERSION`] is set, and deliberately so — see its own comment for what
//! the number claims and why it is the number it is. Most functions here need no flag at all (an
//! addon checks `if FnName then` directly), but pfUI gates its *entire* load on this global, so
//! withholding it is not neutral: it disables the addon outright.

use mlua::Lua;

mod action;
mod addons;
mod animation;
mod callback_registry;
mod chat_bubbles;
mod chat_ext;
mod chat_info;
mod class_color;
mod color_mixin;
mod color_util;
pub(in crate::script) mod combat_log;
mod console;
mod container;
mod creature_info;
mod cvar;
mod date_and_time;
mod debug_ext;
mod encoding_util;
mod enums;
pub(in crate::script) mod equipment_set;
mod event_util;
mod expansion;
mod faction;
mod focus;
pub(in crate::script) mod frame;
mod friend_list;
mod gossip;
mod hooks;
mod input;
mod instance_info;
mod item;
mod item_location;
mod item_mixin;
mod item_sources;
mod loot_history;
mod loss_of_control;
mod lua51_probe_fallout;
mod lua_ext;
mod lua_half;
mod macro_ext;
mod macro_icons;
pub(in crate::script) mod macro_run;
mod map;
mod math_ext;
mod merchant_frame;
mod message_frame;
mod mirror;
mod misc;
mod modified_click;
mod uimap;
// `pub(in …compat)` for its `plate_frame`, which SuperWoW's `UnitNameplate` shares.
pub(in crate::script::compat) mod nameplate;
mod new_items;
mod override_bindings;
pub(in crate::script) mod paper_doll;
mod pixel_util;
mod player_cache;
mod player_info;
mod player_util;
mod pools;
mod profiling;
mod quest_log;
mod secure;
mod shared_xml;
mod sound;
pub(in crate::script::compat) mod spell;
mod spell_data;
mod spell_ext;
mod spellbook;
mod state;
mod stdlib_backport;
mod string_ext;
mod string_methods;
mod string_trim;
mod table_util;
mod talent;
mod taxi_map;
pub(crate) mod texture;
pub(in crate::script) mod timer;
mod tooltip;
mod totem;
mod tracking;
mod tradeskill;
mod tts;
mod unit;
mod unit_auras;
mod unit_extra;
mod unit_fields;
mod unit_menu;
mod widgets;
pub(in crate::script) use widgets::REG_INTRINSIC_HOOK;
mod xml_util;

/// `CLASSIC_API_VERSION`, packed `X*10000 + Y*100 + Z` as upstream packs it.
///
/// **What this number claims.** Not a version of benilla's code: a claim about which ClassicAPI
/// *API surface* is present, which real addons gate on.
///
/// **v1.18.0, at grom's ask** — "need classic api to report version 1.18 in our client please".
/// What is on his disk beside the real client is older: `ClassicAPI.dll`'s PE version resource
/// reads `FileVersion 1.15.0.0`, and the highest number any addon in his folder tests is pfUI's
/// `PFUI_CLASSIC_API_LATEST = 11400`, which is only the threshold for its "an update is
/// available" chat line. So nothing measured here *needs* 11800; it is what the player asked the
/// client to say, and the risk it carries is written down rather than argued with: an addon that
/// feature-gates on a version instead of on the function takes a branch into whatever 1.16-1.18
/// added, and reaches for names this layer may not have.
///
/// That risk is bounded by how this layer fails. An addon reaching for something unbuilt gets a
/// clean `nil`-call error naming the function, which is how the rest of `compat/` already behaves
/// and is a far better failure than a silent wrong answer. We do **not** implement every function
/// of that release — `docs/ADDON_COMPAT.md` has the per-namespace truth, and several namespaces
/// are partial or absent — and this number has never claimed we did.
///
/// The floor is unchanged and still load-bearing: pfUI 9.0.25 refuses to load at all below
/// `11304` (`API_Check.lua`'s `PFUI_CLASSIC_API_MIN`), so a *lower* number is not a humbler
/// claim, it is "pfUI is disabled".
const CLASSIC_API_VERSION: i64 = 11800;

/// `INTERFACE_VERSION`: the client's own interface number, 1.12.1's `11200` — the `## Interface`
/// value a 1.12 `.toc` carries. Unrelated to [`CLASSIC_API_VERSION`] despite living beside it.
const INTERFACE_VERSION: i64 = 11200;

/// The once-a-frame upkeep of state this layer derives rather than is fed: which spells the
/// activation overlay lights, and which totem slots have run out, and which
/// watched action slots changed range. All fire their events from
/// here, so a handler sees them ahead of the frame's `OnUpdate`s.
pub(in crate::script) fn tick(lua: &Lua) {
    spell_ext::refresh_overlay(lua);
    totem::expire(lua);
    action::poll_range_checks(lua);
}

pub(in crate::script) fn install(lua: &Lua) -> mlua::Result<()> {
    let before = mirror::Before::capture(lua)?;
    unit::install(lua)?;
    unit_menu::install(lua)?;
    unit_extra::install(lua)?;
    unit_fields::install(lua)?;
    focus::install(lua)?;
    let g = lua.globals();
    g.set("CLASSIC_API_VERSION", CLASSIC_API_VERSION)?;
    g.set("INTERFACE_VERSION", INTERFACE_VERSION)?;
    g.set("Enum", enums::install(lua)?)?;
    g.set("C_Timer", timer::install(lua)?)?;
    g.set("C_DateAndTime", date_and_time::install(lua)?)?;
    date_and_time::install_globals(lua)?;
    g.set("C_ChatBubbles", chat_bubbles::install(lua)?)?;
    g.set("C_ChatInfo", chat_info::install(lua)?)?;
    g.set("C_EncodingUtil", encoding_util::install(lua)?)?;
    g.set("C_EquipmentSet", equipment_set::install(lua)?)?;
    g.set("C_LootHistory", loot_history::install(lua)?)?;
    g.set("C_LossOfControl", loss_of_control::install(lua)?)?;
    g.set("C_Container", container::install(lua)?)?;
    g.set("C_CreatureInfo", creature_info::install(lua)?)?;
    g.set("C_CVar", cvar::install(lua)?)?;
    cvar::install_globals(lua)?;
    g.set("C_NamePlate", nameplate::install(lua)?)?;
    g.set("C_NewItems", new_items::install(lua)?)?;
    override_bindings::install(lua)?;
    modified_click::install(lua)?;
    g.set("C_Macro", macro_ext::install(lua)?)?;
    g.set("C_Item", item::install(lua)?)?;
    g.set("C_AddOns", addons::install(lua)?)?;
    // `C_Spell`'s bare half hands out the very same function values the table holds, so the
    // namespaced and bare spellings cannot drift — hence the table before the globals.
    let c_spell = spell::install(lua)?;
    spell::install_globals(lua, &c_spell)?;
    spell_ext::install(lua, &c_spell)?;
    spell_ext::install_overlay(lua)?;
    g.set("C_Spell", c_spell)?;
    g.set("C_SpellBook", spellbook::install(lua)?)?;
    g.set("C_UnitAuras", unit_auras::install(lua)?)?;
    g.set("C_ColorUtil", color_util::install(lua)?)?;
    g.set("C_ClassColor", class_color::install(lua)?)?;
    g.set("C_QuestLog", quest_log::install(lua)?)?;
    g.set("C_Reputation", faction::install(lua)?)?;
    g.set("C_FriendList", friend_list::install(lua)?)?;
    g.set("C_GossipInfo", gossip::install(lua)?)?;
    g.set("C_MerchantFrame", merchant_frame::install(lua)?)?;
    // One `C_Map` table, filled by two files: `map.rs` answers about the 1.12 *selection* (the
    // zone being viewed), `uimap.rs` about the uiMapID *graph*. Both on one table because that is
    // one namespace to a caller, and in that order because the graph's members are the ones a
    // modern map framework reaches for first and so are the ones worth reading last.
    let c_map = map::install(lua)?;
    uimap::extend_c_map(lua, &c_map)?;
    g.set("C_Map", c_map)?;
    g.set("C_MapExplorationInfo", uimap::install_exploration(lua)?)?;
    uimap::install_all_textures(lua)?;
    taxi_map::install(lua)?;
    g.set("C_Sound", sound::install(lua)?)?;
    sound::install_globals(lua)?;
    g.set("C_Texture", texture::install(lua)?)?;
    texture::install_globals(lua)?;
    let (voice_chat, tts_settings) = tts::install(lua)?;
    g.set("C_VoiceChat", voice_chat)?;
    g.set("C_TTSSettings", tts_settings)?;
    g.set("C_PlayerCache", player_cache::install(lua)?)?;
    g.set("C_PlayerInfo", player_info::install(lua)?)?;
    g.set("PlayerUtil", player_util::install(lua)?)?;
    item::install_globals(lua)?;
    g.set("C_PaperDollInfo", paper_doll::install(lua)?)?;
    paper_doll::install_globals(lua)?;
    item_sources::install_globals(lua)?;
    g.set("C_Loot", item_sources::install_loot(lua)?)?;
    equipment_set::install_globals(lua)?;
    macro_ext::install_globals(lua)?;
    action::install(lua)?;
    state::install(lua)?;
    event_util::install(lua)?;
    expansion::install(lua)?;
    input::install(lua)?;
    chat_ext::install(lua)?;
    instance_info::install(lua)?;
    combat_log::install(lua)?;
    console::install(lua)?;
    lua_ext::install(lua)?;
    // After the frame and addon surfaces it probes (`CreateFrame`, `IsAddOnLoaded`).
    lua51_probe_fallout::install(lua)?;
    math_ext::install(lua)?;
    // After `math_ext`: its `Round` is the rounding `PixelUtil.GetNearestPixelSize` does.
    pixel_util::install(lua)?;
    pools::install(lua)?;
    profiling::install(lua)?;
    xml_util::install(lua)?;
    totem::install(lua)?;
    tracking::install(lua)?;
    talent::install(lua)?;
    tradeskill::install(lua)?;
    timer::install_globals(lua)?;
    callback_registry::install(lua)?;
    color_mixin::install(lua)?;
    misc::install(lua)?;
    faction::install_globals(lua)?;
    merchant_frame::install_mail_globals(lua)?;
    hooks::install(lua)?;
    frame::install(lua)?;
    // After `frame::install`: the secure-handler methods go onto the same frame method table and
    // use its `delegate`, and nothing in them is read at load time.
    secure::install(lua)?;
    // Likewise: `CreateAnimationGroup` goes onto the frame table and both region leaves.
    animation::install(lua)?;
    tooltip::install(lua)?;
    // After `frame`, `animation` and `tooltip`: the widget chunks wrap and read methods those
    // put on the same tables (`SetEnabled`, `GetUnit`, `CreateMaskTexture`).
    texture::install_methods(lua)?;
    widgets::install(lua)?;
    message_frame::install(lua)?;
    stdlib_backport::install(lua)?;
    string_methods::install(lua)?;
    // After `string_methods`: `string.trim` is reached as `("x"):trim()` through that metatable.
    string_trim::install(lua)?;
    string_ext::install(lua)?;
    table_util::install(lua)?;
    // After `math_ext`, `color_mixin` and `lua_ext`: the chunk calls `Lerp`, `Saturate`, `Round`,
    // `CreateColor` and `CreateAndInitFromMixin` at *run* time, but `MathUtil` and
    // `TextureKitConstants` are seeded with `or`, so an earlier definition keeps its own table.
    shared_xml::install(lua)?;
    // After `shared_xml`: `CallErrorHandler` and `assertsafe` here are the height-bracketing ones.
    debug_ext::install(lua)?;
    // After `item::install`: the mixin's `IsValid` calls `C_Item.DoesItemExist`. Only at *call*
    // time, as `color_mixin.rs` explains for `CreateColor`, so the order is for the reader rather
    // than for correctness.
    item_location::install(lua)?;
    item_mixin::install(lua)?;
    // After `lua_ext::install`: the mixin chunk is a `CreateFromMixins` consumer and the picker
    // constructs it through `CreateAndInitFromMixin`, both of which that file defines. Unlike the
    // two above, this order is load-time, not call-time — `CreateAndInitFromMixin` is itself a
    // chunk, so it must already be a global.
    macro_icons::install(lua)?;
    // Last: its files read the tables everything above installed.
    lua_half::install(lua)?;
    // After the Lua half: the macro language calls names both halves define.
    macro_run::install(lua)?;
    // After every install above, and before any FrameXML or addon file can replace a global.
    mirror::install(lua, &before)?;
    Ok(())
}

/// What `call` raises, as its message alone: a Rust-side raise reaches `pcall` as an error object
/// whose text carries a `runtime error: ` lead and a traceback, a Lua-side one as the bare string.
/// `<no raise>` when the call returns.
#[cfg(test)]
pub(crate) fn raised(s: &super::super::UiScript, call: &str) -> String {
    let text = s
        .eval::<String>(&format!(
            "local ok, e = pcall(function() return {call} end) \
             if ok then return \"<no raise>\" end return tostring(e)"
        ))
        .unwrap();
    let line = text.lines().next().unwrap_or_default();
    line.strip_prefix("runtime error: ")
        .unwrap_or(line)
        .to_string()
}

//! The nameplate widgets: the reference's `CGNamePlateFrame` (ctor `0x7cb250`), an anonymous
//! `Button` parented to the `WorldFrame` (`0x7786a3`) at strata WORLD, level 1. Plate addons
//! (`_Nameplates`, `CustomNameplates`, pfUI, ShaguTweaks) find it in `WorldFrame:GetChildren()`
//! and read it positionally: six regions in creation order, then one child, the health bar (1.12
//! has no cast bar). Addons take plates over, so static properties are written once, anchors
//! when the window changes and state when it moves.
//!
//! Beside that 1.12 ABI this file also drives the **modern** nameplate contract, which ClassicAPI
//! publishes and this install's pfUI is written against exclusively (`modules/nameplates.lua`
//! registers no `WorldFrame` child scan at all): the slot-bound `nameplate<N>` unit tokens, the
//! three `NAME_PLATE_*` events, and the `C_NamePlate` lookups built on them
//! (`compat/classic_api/nameplate.rs`). All three live here because they are one state machine —
//! the token, the plate and the event edge have to agree inside a single dispatch, and splitting
//! them across two systems is what makes `NAME_PLATE_UNIT_REMOVED` arrive after its own plate is
//! already unfindable. See [`NamePlates::token_slots`] for why that slot space is deliberately
//! *not* the widget pool's.

use crate::layout::{Anchor, Point};
use crate::order::DrawLayer;
use crate::widget::{FrameHandle, FrameKind, KindState, RegionHandle, RegionKind};

use super::model::Model;
use super::unit::UnitState;
use super::UiScript;
use super::{BlendMode, FontShadow, JustifyV, RegionData, ScriptValue, TexCoords};

/// Region 1's art, and the path plate addons identify a plate by.
pub const BORDER_TEXTURE: &str = "Interface\\Tooltips\\Nameplate-Border";
/// Region 2's art; pfUI reads mouseover from `glow:IsShown()` (`nameplates.lua:601`).
pub const GLOW_TEXTURE: &str = "Interface\\Tooltips\\Nameplate-Glow";
/// Region 5's art, the boss and out-of-range skull.
pub const SKULL_TEXTURE: &str = "Interface\\TargetingFrame\\UI-TargetingFrame-Skull";
/// Region 6's art, a 4-column atlas.
pub const RAID_ICON_TEXTURE: &str = "Interface\\TargetingFrame\\UI-RaidTargetingIcons";
/// The health bar's fill, which `GetStatusBarTexture()` returns.
pub const BAR_FILL_TEXTURE: &str = "Interface\\TargetingFrame\\UI-TargetingFrame-BarFill";
/// `NAMEPLATE_FONT`: Friz Quadrata.
pub const PLATE_FONT: &str = "Fonts\\FRIZQT__.TTF";

/// The plate's level; the bar's is one less, set absolutely (`0x7cb33e` → `0x76a4f0`). The draw
/// walks levels outermost and each level's layers inside (`0x765920`), so the whole bar draws
/// before the border that caps it.
const PLATE_LEVEL: u16 = 1;
const BAR_LEVEL: u16 = 0;

/// The plate geometry that follows from the window rather than the unit, in FrameXML units with
/// the seam scale divided out. Written only when it changes, so an addon's bar anchor survives.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlateGeometry {
    pub width: f32,
    pub height: f32,
    /// The health bar, from the plate's BOTTOMLEFT.
    pub bar_off_x: f32,
    pub bar_off_y: f32,
    pub bar_width: f32,
    pub bar_height: f32,
    /// The level text and skull seat, from the plate's BOTTOMRIGHT (x is subtracted, y added).
    pub level_off_x: f32,
    pub level_off_y: f32,
    pub skull_size: f32,
    pub raid_size: f32,
    pub name_height: f32,
    pub level_height: f32,
    /// The text's drop-shadow step, seam divided out like the rest: one logical pixel at any
    /// window size, since the text path multiplies it by the seam.
    pub shadow_offset: f32,
}

/// One plate's per-frame state: everything that can move while the plate is alive.
#[derive(Clone, Debug, PartialEq)]
pub struct PlateState {
    /// The unit's GUID and the plate's identity: a plate is bound to its unit for its life
    /// (`[unit+0xe60]`), and addons cache per-plate state on the frame.
    pub key: u64,
    /// Where the plate's top centre lands, in FrameXML units from the screen's bottom-left; the
    /// plate hangs below it (`0x509ec0`).
    pub top_centre: (f32, f32),
    /// `UNIT_FIELD_HEALTH` and `UNIT_FIELD_MAXHEALTH`, raw: `GetValue()` is the health, not a
    /// fraction (`0x78f5d0`), and `GetMinMaxValues()` is `(0, max)`; plate addons divide.
    pub health: f32,
    pub max_health: f32,
    /// The bar's reaction colour, exact: addons read the unit's reaction from `GetStatusBarColor`.
    pub bar_colour: [f32; 3],
    /// The unit's name, or empty while its name query is out; the plate then draws
    /// `UNKNOWNOBJECT`, as the reference's does, never a blank.
    pub name: String,
    /// The level to show, or `None` before `UNIT_FIELD_LEVEL` arrives: an empty seat, not a skull.
    pub level: Option<u32>,
    /// Show the skull in the level's seat instead of a number.
    pub skull: bool,
    pub level_colour: [f32; 3],
    /// The raid-target mark, 0-based, or `None`.
    pub raid_icon: Option<u8>,
    /// The plate's alpha: exactly 1.0 for the target, dimmed otherwise. Addons find the target
    /// plate by `GetAlpha() == 1`.
    pub alpha: f32,
    /// Mouseover or target: the bar brightens.
    pub lit: bool,
    /// The pointer is on the plate: the name goes yellow (`0x7cb850`) and the glow region shows.
    pub hovered: bool,
}

/// One plate's whole per-frame feed: the widget state, and the unit snapshots its `nameplate<N>`
/// token and that token's `target` answer from.
///
/// One struct rather than two parallel slices so the two halves cannot be paired wrongly: the
/// plate an addon styles and the unit its token names are the same unit *by construction*, from
/// the one pass of the app's plate gate. That matters more than it looks — a token naming the
/// wrong unit is the worst outcome available here, because no caller can detect it.
#[derive(Clone, Debug)]
pub struct PlateFeed {
    pub state: PlateState,
    /// What `nameplate<N>` names: this plate's own unit.
    pub unit: UnitState,
    /// What `nameplate<N>target` names: one hop off the plate unit's `UNIT_FIELD_TARGET`, the same
    /// read `"targettarget"` and ClassicAPI's `"focustarget"` already make (`ui_unit.rs`'s
    /// `target_of`). `None` when that unit targets nothing, or targets something the object
    /// manager is not holding — the token then names nothing, as it must.
    pub unit_target: Option<UnitState>,
}

impl From<PlateState> for PlateFeed {
    /// A plate with no unit snapshot: the widget half alone, for the ABI tests that only read the
    /// `WorldFrame` child list. Its `nameplate<N>` token names a unit that does not exist, which
    /// is what `UnitExists` already answers for an unpushed token.
    fn from(state: PlateState) -> PlateFeed {
        PlateFeed {
            state,
            unit: UnitState::default(),
            unit_target: None,
        }
    }
}

/// One pooled plate's widgets, in the reference's creation order.
#[derive(Debug)]
struct Plate {
    frame: FrameHandle,
    border: RegionHandle,
    glow: RegionHandle,
    name: RegionHandle,
    level: RegionHandle,
    skull: RegionHandle,
    raid: RegionHandle,
    bar: FrameHandle,
    fill: RegionHandle,
    /// Last frame's state, so [`Plate::drive`] writes only what moved; `None` while retired.
    last: Option<PlateState>,
    /// The geometry its anchors were written under, `None` before the first lay-out. Kept per
    /// plate, so a plate the pool grows later is laid out too.
    laid_out: Option<PlateGeometry>,
}

impl Plate {
    fn key(&self) -> Option<u64> {
        self.last.as_ref().map(|s| s.key)
    }
}

/// The plate pool, grown on demand and never shrunk or reordered: addons scan only the children
/// past the count they last saw, so a compacted list would hide every later plate from them.
#[derive(Debug, Default)]
pub(crate) struct NamePlates {
    plates: Vec<Plate>,
    /// Each live unit's pool slot, by [`PlateState::key`]: the reference's `[unit+0xe60]`.
    assigned: std::collections::HashMap<u64, usize>,
    /// Frame to pool slot, never removed: plates are never destroyed.
    by_frame: std::collections::HashMap<FrameHandle, usize>,
    /// Completed clicks, drained by [`UiScript::take_nameplate_clicks`].
    clicks: Vec<NamePlateClick>,
    /// The hit-test veto (`0x7cba30`). Not the mouse-enabled bit: it leaves `IsMouseEnabled()`
    /// true, where freelook (`0x60f830`) clears the bit.
    hit_test_vetoed: bool,
    geometry: Option<PlateGeometry>,
    /// The `nameplate<N>` token slots: index `n` holds the GUID that `nameplate{n+1}` names, or
    /// `None` for a free slot.
    ///
    /// **Slot-bound, not rank-bound.** A unit keeps its index for the whole life of its plate, and
    /// an index only ever changes unit *after* a `NAME_PLATE_UNIT_REMOVED` has fired for it. That
    /// is the one property modern WoW's token has and [`NamePlates::live`]'s dense rank does not:
    /// `live()` compacts retired slots out, so an earlier plate dying shifts every later plate's
    /// position, and a token that silently renames itself to a different unit is worse than one
    /// that names none — the caller cannot tell.
    ///
    /// Deliberately **not** the widget pool index, and nothing an addon can observe ties the two
    /// numbers together ([`UiScript::sync_nameplates`]'s own `GetNamePlateForUnit` path is token →
    /// GUID → [`NamePlates::frame_for_guid`], never token → pool index). The pool recycles a slot
    /// in the very tick it is freed, by design — [`sync`]'s "retire first, so a departing unit's
    /// slot is free for an arriving one", which is how the reference's one free list behaves. A
    /// token cannot do that: inside one tick the removal handler still has to read the departing
    /// unit through `nameplate<N>` while an arriving unit needs a token of its own, so one index
    /// would have to mean two units at once. Keeping the spaces separate is what makes the removal
    /// edge honest; the alternative is a token that is wrong for one dispatch.
    token_slots: Vec<Option<u64>>,
}

/// The unit token for a 0-based [`NamePlates::token_slots`] index: ClassicAPI publishes these
/// 1-based, as every other indexed token family in the game is (`party1`, `raid1`).
fn nameplate_token(slot: usize) -> String {
    format!("nameplate{}", slot + 1)
}

/// `nameplate<N>target`, the hop pfUI's aggro scanner reads (`api/unitframes.lua:186` over the
/// `pfValidUnits` table `env/tables.lua:48-49` fills).
fn nameplate_target_token(slot: usize) -> String {
    format!("nameplate{}target", slot + 1)
}

impl NamePlates {
    /// The slot `guid` already holds, if any.
    fn token_slot_of(&self, guid: u64) -> Option<usize> {
        self.token_slots.iter().position(|s| *s == Some(guid))
    }

    /// The slot `guid` holds, claiming the lowest free one (else a new one at the tail) if it holds
    /// none. Lowest-free rather than FIFO for the reason the widget pool gives: either rule keeps
    /// every live index stable, which is all the contract asks, and lowest-free keeps the token
    /// numbers dense so an addon's `nameplate1..40` table reaches them.
    fn claim_token_slot(&mut self, guid: u64) -> usize {
        if let Some(i) = self.token_slot_of(guid) {
            return i;
        }
        match self.token_slots.iter().position(Option::is_none) {
            Some(i) => {
                self.token_slots[i] = Some(guid);
                i
            }
            None => {
                self.token_slots.push(Some(guid));
                self.token_slots.len() - 1
            }
        }
    }
}

impl NamePlates {
    /// Whether the `0x7cba30` veto refuses `frame`: only a plate, only while the veto stands.
    pub(crate) fn vetoes(&self, frame: FrameHandle) -> bool {
        self.hit_test_vetoed && self.by_frame.contains_key(&frame)
    }

    /// SuperWoW's `frame:GetName(1)`: the unit GUID a plate frame carries, `None` for any other
    /// frame or a retired plate (no live `last` state).
    pub(crate) fn guid_for_frame(&self, frame: FrameHandle) -> Option<u64> {
        self.plates[*self.by_frame.get(&frame)?].key()
    }

    /// Every live plate as `(frame, guid)`, in pool order: ClassicAPI's `C_NamePlate`
    /// (`compat/classic_api/nameplate.rs`). A retired slot has no `last` state and no unit, so it
    /// is skipped — the pool is never compacted, so pool order is stable across frames and a
    /// plate keeps its place for its whole life.
    pub(crate) fn live(&self) -> Vec<(FrameHandle, u64)> {
        self.plates
            .iter()
            .filter_map(|p| Some((p.frame, p.key()?)))
            .collect()
    }

    /// The live plate bound to `guid`, the reference's `[unit+0xe60]` read in reverse. `None` for
    /// a unit with no plate up, which is every unit while nameplates are off.
    pub(crate) fn frame_for_guid(&self, guid: u64) -> Option<FrameHandle> {
        let p = self.plates.get(*self.assigned.get(&guid)?)?;
        // `assigned` keeps a slot while the plate lives; a retired one has no unit to answer for.
        p.key().map(|_| p.frame)
    }
}

/// A completed click on a plate. The reference's click slot (`0x7cb910`) selects the unit on the
/// left button (`0x4925d0`) and selects and interacts on the right (`0x492820`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamePlateClick {
    /// The unit whose plate was clicked ([`PlateState::key`]).
    pub key: u64,
    /// `"LeftButton"` or `"RightButton"`.
    pub button: String,
}

/// What a sync fires outside the model borrow: `OnShow`/`OnHide` for frames whose visibility
/// flipped and `OnValueChanged` for moved bars (pfUI hooks it, `nameplates.lua:393`), plus the two
/// arrival edges of the modern contract. Queue-and-drain, for the reason every other queue here
/// exists: a handler re-entering the VM cannot be allowed to run under a live `Model` borrow.
#[derive(Default)]
struct SyncEffects {
    visibility: Vec<FrameHandle>,
    values: Vec<(FrameHandle, f32)>,
    /// `NAME_PLATE_CREATED`, once per pool slot ever built, `arg1` the plate frame. Fired before
    /// any `NAME_PLATE_UNIT_ADDED` that could name it: pfUI's added-handler does nothing at all
    /// unless `plate.nameplate` is already there (`nameplates.lua:589`), and that field is what
    /// its created-handler installs.
    created: Vec<FrameHandle>,
    /// `NAME_PLATE_UNIT_ADDED`, `arg1` the `nameplate<N>` token, once per slot claim.
    added: Vec<usize>,
}

impl UiScript {
    /// Drive the pool from the app's per-frame feed, one entry per shown plate; a unit with no
    /// entry has its plate retired (hidden, never destroyed). An unchanged `geometry` costs
    /// nothing.
    ///
    /// Also drives the whole modern contract, in the one order that makes each part correct:
    ///
    /// 1. **The departures.** `NAME_PLATE_UNIT_REMOVED` fires *first*, while its token still names
    ///    the departing unit and its plate is still up and still findable — pfUI's handler reads
    ///    both (`C_NamePlate.GetNamePlateForUnit(arg1)` then `UnitGUID(arg1)`,
    ///    `nameplates.lua:611-614`) and its own comment says it depends on the slot outliving the
    ///    dispatch. Only then is the token cleared and the slot freed.
    /// 2. **The pool and the slots.** The widget sync (retire, bind, lay out, write), then the
    ///    token claims, then every live snapshot pushed — so both `nameplate<N>` and
    ///    `nameplate<N>target` are current before any handler can read them.
    /// 3. **The arrivals.** `OnShow`/`OnHide`/`OnValueChanged`, then `NAME_PLATE_CREATED` (`arg1`
    ///    the plate frame), then `NAME_PLATE_UNIT_ADDED` (`arg1` the token). Created before added
    ///    because pfUI's added-handler is a no-op until its created-handler has run on that frame.
    pub fn sync_nameplates(&mut self, geometry: PlateGeometry, plates: &[PlateFeed]) {
        // ── 1. The departures ──────────────────────────────────────────────────────────────────
        let departed: Vec<usize> = {
            let model = self.model_mut();
            model
                .nameplates
                .token_slots
                .iter()
                .enumerate()
                .filter_map(|(i, g)| {
                    let guid = (*g)?;
                    (!plates.iter().any(|p| p.state.key == guid)).then_some(i)
                })
                .collect()
        };
        self.fire_plate_removals(&departed);

        // ── 2. The pool and the slots ──────────────────────────────────────────────────────────
        let (effects, claims) = {
            let lua = self.lua();
            // Read before the model borrow: the name a plate draws while its unit's is unknown.
            let unknown = super::unit::unknownobject(lua)
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            // No WorldFrame (no interface loaded), no plates: no addon walks an invented root. The
            // removals above are still owed — a VM with no WorldFrame has no token either, so that
            // list is empty and this returns having done nothing.
            let Some(world) = model.arena.lookup("WorldFrame") else {
                return;
            };
            let mut effects = sync(&mut model, world, geometry, plates, &unknown);
            // Claimed after the widget sync, so an arriving unit's `GetNamePlateForUnit` already
            // answers with a driven plate rather than a blank one.
            let claims: Vec<usize> = plates
                .iter()
                .map(|p| {
                    let before = model.nameplates.token_slot_of(p.state.key);
                    let slot = model.nameplates.claim_token_slot(p.state.key);
                    if before.is_none() {
                        effects.added.push(slot);
                    }
                    slot
                })
                .collect();
            (effects, claims)
        };
        // Every live plate's snapshots, every frame. Not diffed against a memo: the build is what
        // costs (the app allocates the snapshot either way, as `ui_unit.rs`'s own feed does before
        // *it* diffs), and an undiffed push cannot leave a token a frame behind its plate.
        for (p, slot) in plates.iter().zip(&claims) {
            // A plate whose unit the app could not snapshot names *nothing*, never a blank unit:
            // `UnitExists("nameplate1")` answering true for a token with no GUID, no name and no
            // health is a wrong answer no caller can detect, and a zero GUID would additionally
            // make `Model::unit`'s raw-GUID fallback resolve `"0000000000000000"` to it. Every
            // other token in this VM clears rather than pushes an absence; so does this one.
            let unit = p.unit.exists.then(|| p.unit.clone());
            self.set_unit(&nameplate_token(*slot), unit);
            self.set_unit(
                &nameplate_target_token(*slot),
                p.unit_target.clone().filter(|u| u.exists),
            );
        }

        // ── 3. The arrivals ───────────────────────────────────────────────────────────────────
        let lua = self.lua();
        super::event::fire_visibility_changes(lua, effects.visibility);
        for (bar, value) in effects.values {
            super::statusbar::fire_engine_value_changed(lua, bar, value);
        }
        for frame in effects.created {
            let id = lua
                .app_data_mut::<Model>()
                .expect("model app_data")
                .frame_id(frame);
            super::event::fire_global(lua, "NAME_PLATE_CREATED", &[ScriptValue::Frame(id)]);
        }
        for slot in effects.added {
            self.set_plate_unit_token(slot, true);
            super::event::fire_global(
                self.lua(),
                "NAME_PLATE_UNIT_ADDED",
                &[ScriptValue::Str(nameplate_token(slot))],
            );
        }
    }

    /// Put `namePlateUnitToken` on (or take it off) the plate frame holding `slot`'s GUID.
    ///
    /// Retail's nameplates are FrameXML's, and the field is how **every** later-era plate addon
    /// gets from a frame back to its unit: `plate.namePlateUnitToken or plate.UnitFrame.unit` is
    /// the idiom, six times in `Cinematic/Effects.lua` and `PlateParts.lua` alone. Without it an
    /// addon that walks `GetNamePlates()` can read a plate's rect and nothing about its unit, so
    /// it cannot tell a friendly plate from a hostile one — and Cinematic, which switches every
    /// plate kind ON in CineMode precisely so it can decide visibility by *fading* instead, then
    /// faded none of them. The measured symptom was friendly nameplates appearing the moment
    /// CineMode started, on a profile whose every friendly-plate box is unticked.
    ///
    /// Set before `NAME_PLATE_UNIT_ADDED` and cleared after `NAME_PLATE_UNIT_REMOVED`, so a
    /// handler for either event reads the field the event is about. The token string is the same
    /// one the event carries, so `UnitIsFriend(plate.namePlateUnitToken, "player")` resolves
    /// through the ordinary unit path.
    fn set_plate_unit_token(&mut self, slot: usize, present: bool) {
        let Some(frame) = ({
            let model = self.model_mut();
            model
                .nameplates
                .token_slots
                .get(slot)
                .copied()
                .flatten()
                .and_then(|guid| model.nameplates.frame_for_guid(guid))
        }) else {
            return;
        };
        let lua = self.lua();
        let id = lua
            .app_data_mut::<Model>()
            .expect("model app_data")
            .frame_id(frame);
        let Ok(table) = crate::script::object::frame_wrapper(lua, id) else {
            return;
        };
        let value = if present {
            mlua::Value::String(match lua.create_string(nameplate_token(slot)) {
                Ok(s) => s,
                Err(_) => return,
            })
        } else {
            mlua::Value::Nil
        };
        let _ = table.raw_set("namePlateUnitToken", value);
    }

    /// Fire `NAME_PLATE_UNIT_REMOVED` for each slot, then clear its token pair and free the slot.
    /// The firing comes first on purpose: see [`UiScript::sync_nameplates`] step 1.
    fn fire_plate_removals(&mut self, slots: &[usize]) {
        for &slot in slots {
            super::event::fire_global(
                self.lua(),
                "NAME_PLATE_UNIT_REMOVED",
                &[ScriptValue::Str(nameplate_token(slot))],
            );
            self.set_plate_unit_token(slot, false);
            self.set_unit(&nameplate_token(slot), None);
            self.set_unit(&nameplate_target_token(slot), None);
            // Freed only now, so the slot is reusable from the next claim on — and never inside
            // the dispatch that was still reading it.
            if let Some(s) = self.model_mut().nameplates.token_slots.get_mut(slot) {
                *s = None;
            }
        }
    }

    /// The unit whose plate is the hovered frame, the mouseover its OnEnter publishes (`0x7cb850`
    /// → `0x492890`, `[0xb4e2c8]`); an addon frame on a plate takes the hover from it.
    pub fn hovered_nameplate(&self) -> Option<u64> {
        let lua = self.lua();
        let model = lua.app_data_ref::<Model>().expect("model app_data");
        let frame = model.mouseover?;
        let slot = *model.nameplates.by_frame.get(&frame)?;
        model.nameplates.plates.get(slot)?.key()
    }

    /// Drain the completed plate clicks, physical or `plate:Click()`, for the app to select from.
    pub fn take_nameplate_clicks(&mut self) -> Vec<NamePlateClick> {
        let lua = self.lua();
        let mut model = lua.app_data_mut::<Model>().expect("model app_data");
        std::mem::take(&mut model.nameplates.clicks)
    }

    /// The freelook toggle (`0x60f830`): entering camera freelook disables mouse input on every
    /// plate and leaving re-enables it (called from `0x483e80` and `0x483e70`).
    pub fn set_nameplate_mouse(&mut self, enabled: bool) {
        let lua = self.lua();
        let mut model = lua.app_data_mut::<Model>().expect("model app_data");
        let frames: Vec<FrameHandle> = model.nameplates.plates.iter().map(|p| p.frame).collect();
        for frame in frames {
            model.arena.set_mouse_enabled(frame, enabled);
        }
    }

    /// The plate hit-test veto (`0x7cba30`): while a ground-targeted spell is armed, clicks fall
    /// through plates to the `WorldFrame`. The caller supplies the first two terms of the
    /// reference's `IsTargeting() && (flag & 0x60) && !0x6e6180()`; the third, a test of the same
    /// word against `0x878e` whose meaning is unsettled, is not applied.
    pub fn set_nameplate_hit_test_veto(&mut self, vetoed: bool) {
        let lua = self.lua();
        let mut model = lua.app_data_mut::<Model>().expect("model app_data");
        model.nameplates.hit_test_vetoed = vetoed;
    }

    /// Retire every live plate (`0x608a10` over the active list, as when the master toggle
    /// clears); the app's every early return owes this, since a widget stays up until hidden.
    ///
    /// Every live token departs with its plate, and each gets its `NAME_PLATE_UNIT_REMOVED` while
    /// that plate is still findable, exactly as a one-unit departure does: turning nameplates off
    /// is 40 removals, not an amnesia. Without this an addon's per-plate caches would keep every
    /// unit that was on screen when the toggle cleared.
    pub fn retire_nameplates(&mut self) {
        let departed: Vec<usize> = {
            let model = self.model_mut();
            (0..model.nameplates.token_slots.len())
                .filter(|i| model.nameplates.token_slots[*i].is_some())
                .collect()
        };
        self.fire_plate_removals(&departed);
        let lua = self.lua();
        let effects = {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let mut effects = SyncEffects::default();
            model.nameplates.assigned.clear();
            for i in 0..model.nameplates.plates.len() {
                Plate::retire(&mut model, i, &mut effects);
            }
            effects
        };
        super::event::fire_visibility_changes(lua, effects.visibility);
    }

    /// How many plate widgets the pool holds.
    pub fn nameplate_pool_len(&self) -> usize {
        let lua = self.lua();
        let model = lua.app_data_ref::<Model>().expect("model app_data");
        model.nameplates.plates.len()
    }
}

/// Record a click on `id` if it is a live plate; every button click comes here.
pub(super) fn note_click(lua: &mlua::Lua, id: u32, button: &str) {
    let mut model = lua.app_data_mut::<Model>().expect("model app_data");
    let Some(frame) = model.id_to_frame.get(&id).copied() else {
        return;
    };
    let Some(&slot) = model.nameplates.by_frame.get(&frame) else {
        return;
    };
    let Some(key) = model.nameplates.plates.get(slot).and_then(Plate::key) else {
        return;
    };
    model.nameplates.clicks.push(NamePlateClick {
        key,
        button: button.to_string(),
    });
}

/// The per-frame drive: retire departed units, bind the rest, lay out, write what changed.
fn sync(
    model: &mut Model,
    world: FrameHandle,
    geometry: PlateGeometry,
    plates: &[PlateFeed],
    unknown: &str,
) -> SyncEffects {
    let mut effects = SyncEffects::default();
    let relayout = model.nameplates.geometry != Some(geometry);
    model.nameplates.geometry = Some(geometry);

    // Retire first, so a departing unit's slot is free for an arriving one, as the reference
    // destroys then creates through one free list in the same tick.
    let gone: Vec<u64> = model
        .nameplates
        .assigned
        .keys()
        .copied()
        .filter(|k| !plates.iter().any(|p| p.state.key == *k))
        .collect();
    for key in gone {
        if let Some(i) = model.nameplates.assigned.remove(&key) {
            Plate::retire(model, i, &mut effects);
        }
    }

    for state in plates.iter().map(|p| &p.state) {
        let slot = match model.nameplates.assigned.get(&state.key) {
            Some(&i) => i,
            None => {
                // The lowest free slot, else a new one at the tail. Deviation: the reference's
                // free list is FIFO; either keeps every index stable, all an addon can observe.
                let free = (0..model.nameplates.plates.len())
                    .find(|i| model.nameplates.plates[*i].last.is_none());
                let i = free.unwrap_or_else(|| {
                    let plate = Plate::create(model, world, &mut effects);
                    // `NAME_PLATE_CREATED` is per pool slot ever built, never per binding: the
                    // frame is the addon's handle for its own overlay and it is reused for the
                    // life of the session, which is exactly why pfUI keeps a `registry[arg1]`
                    // guard rather than trusting the event to be once.
                    effects.created.push(plate.frame);
                    model.nameplates.plates.push(plate);
                    model.nameplates.plates.len() - 1
                });
                model.nameplates.assigned.insert(state.key, i);
                i
            }
        };
        if model.nameplates.plates[slot].laid_out != Some(geometry) {
            Plate::lay_out(model, slot, geometry);
        }
        Plate::drive(model, slot, world, state, unknown, &mut effects);
    }

    // A geometry change reaches retired plates too: addons still read them in the child list.
    if relayout {
        for i in 0..model.nameplates.plates.len() {
            if model.nameplates.plates[i].laid_out != Some(geometry) {
                Plate::lay_out(model, i, geometry);
            }
        }
    }
    effects
}

impl Plate {
    /// Build one plate: the Button, its six regions in the reference's order, and the health bar.
    /// Written once, so a region an addon blanks stays blank.
    fn create(model: &mut Model, world: FrameHandle, effects: &mut SyncEffects) -> Plate {
        // Anonymous, as the reference's name is zeroed (`0x76c50b`): plate addons reject a named
        // `WorldFrame` child.
        let frame = model.arena.create(FrameKind::Button, None, Some(world));
        let strata = model
            .arena
            .frame(world)
            .map(|f| f.strata)
            .unwrap_or_default();
        model.arena.set_frame_strata(frame, strata);
        model.arena.set_frame_level(frame, PLATE_LEVEL, true);
        // Every id is minted as its node is built, here and in `texture`/`font_string`: a frame
        // minted bare joins the cached graph as a leaf, and a region minted before its first
        // anchor is appended by that anchor (`lay_out`). Minting the plate after its six regions
        // exist, which is what `lay_out` used to do, cannot be appended and derived the whole
        // graph, and the bar's own mint at its first paint derived it again: two ~15 ms frames
        // for every plate the pool ever grew by, on a pull, where they are least wanted.
        let _ = model.frame_id(frame);
        // Mouse-enabled from birth by `CSimpleButton`'s ctor (`0x7786a3`), and registered for
        // both buttons on the up edge (`RegisterForClicks(0x500)`, `0x7cb637`); the arena's
        // Button default is the left alone.
        if let Some(KindState::Button(bs)) = model.arena.frame_mut(frame).map(|f| &mut f.kind_state)
        {
            bs.registered_clicks = ["LeftButtonUp", "RightButtonUp"]
                .into_iter()
                .map(str::to_string)
                .collect();
        }

        // The ctor's blend modes, one `0x7703f0` call per texture: BLEND, but the glow is ADD
        // (`0x7cb36a`), which [`is_unpainted_glow`] depends on.
        let border = texture(
            model,
            frame,
            DrawLayer::Artwork,
            BORDER_TEXTURE,
            BlendMode::Blend,
        );
        let glow = texture(
            model,
            frame,
            DrawLayer::Highlight,
            GLOW_TEXTURE,
            BlendMode::Add,
        );
        let name = font_string(model, frame, JustifyV::Bottom);
        let level = font_string(model, frame, JustifyV::Middle);
        let skull = texture(
            model,
            frame,
            DrawLayer::Overlay,
            SKULL_TEXTURE,
            BlendMode::Blend,
        );
        let raid = texture(
            model,
            frame,
            DrawLayer::Artwork,
            RAID_ICON_TEXTURE,
            BlendMode::Blend,
        );
        // The order above is the ABI addons walk and, as 5875 has no sub-level, the draw order
        // within a layer.

        // The one child, below the plate's level so the border draws over the fill.
        let bar = model.arena.create(FrameKind::StatusBar, None, Some(frame));
        model.arena.set_frame_strata(bar, strata);
        model.arena.set_frame_level(bar, BAR_LEVEL, true);
        let _ = model.frame_id(bar);
        let fill = model
            .arena
            .create_region(bar, RegionKind::Texture, DrawLayer::Artwork, 0)
            .expect("live bar");
        let fill_data = model.region_data.entry(fill).or_default();
        fill_data.texture = Some(BAR_FILL_TEXTURE.to_string());
        // The fill keeps `CSimpleTexture`'s default BLEND (`0x76fc40`), written out as a fact.
        fill_data.blend = BlendMode::Blend;
        let _ = model.region_id(fill);
        if let Some(KindState::StatusBar(sb)) =
            model.arena.frame_mut(bar).map(|f| &mut f.kind_state)
        {
            sb.bar = Some(fill);
            sb.min = 0.0;
            sb.max = 1.0;
            sb.value = 0.0;
        }

        for rh in [glow, skull, raid] {
            model.region_data.entry(rh).or_default().hidden = true;
        }

        // Born retired and hidden: addons tell a live plate from a pooled one by `IsShown()`.
        effects
            .visibility
            .extend(model.arena.set_shown(frame, false));

        model
            .nameplates
            .by_frame
            .insert(frame, model.nameplates.plates.len());

        Plate {
            frame,
            border,
            glow,
            name,
            level,
            skull,
            raid,
            bar,
            fill,
            last: None,
            laid_out: None,
        }
    }

    /// Write the window-derived sizes and anchors, on the first drive and a geometry change. The
    /// reference's are real anchors too, through `SetPoint`'s own store (`0x767c70`).
    fn lay_out(model: &mut Model, i: usize, g: PlateGeometry) {
        let p = &model.nameplates.plates[i];
        let (frame, bar) = (p.frame, p.bar);
        let (border, glow, name, level, skull, raid) =
            (p.border, p.glow, p.name, p.level, p.skull, p.raid);
        let plate_id = model.frame_id(frame);

        // What each node read before this write, for the edge re-point at the end. Empty on the
        // first lay-out, where the regions join the graph as leaves.
        let regions = [border, glow, name, level, skull, raid];
        let was_regions = regions.map(|rh| {
            model.region_data.get(&rh).map_or_else(Vec::new, |d| {
                d.anchors
                    .iter()
                    .map(|a| a.relative_to)
                    .collect::<Vec<u32>>()
            })
        });
        let was_bar: Vec<u32> = model.layout_inputs.get(&bar).map_or_else(Vec::new, |i| {
            i.anchors.iter().map(|a| a.relative_to).collect()
        });

        // The plate's size; its position is per-frame, in `drive`.
        let input = model.layout_inputs.entry(frame).or_default();
        input.width = g.width;
        input.height = g.height;

        for rh in [border, glow] {
            model.region_data.entry(rh).or_default().anchors = vec![
                Anchor::new(Point::TopLeft, plate_id, Point::TopLeft, 0.0, 0.0),
                Anchor::new(Point::BottomRight, plate_id, Point::BottomRight, 0.0, 0.0),
            ];
        }

        let bar_input = model.layout_inputs.entry(bar).or_default();
        bar_input.anchors = vec![Anchor::new(
            Point::BottomLeft,
            plate_id,
            Point::BottomLeft,
            g.bar_off_x,
            g.bar_off_y,
        )];
        bar_input.width = g.bar_width;
        bar_input.height = g.bar_height;

        // The name's (`0x7cb456`) and level's (`0x7cb7f5`) anchors, which `_Nameplates` checks.
        let name_data = model.region_data.entry(name).or_default();
        name_data.anchors = vec![Anchor::new(
            Point::Bottom,
            plate_id,
            Point::Center,
            0.0,
            0.0,
        )];
        name_data.font_height = Some(g.name_height);

        for rh in [name, level] {
            model.region_data.entry(rh).or_default().font_shadow = Some(FontShadow {
                offset: [g.shadow_offset, -g.shadow_offset],
                color: [0.0, 0.0, 0.0, 1.0],
            });
        }

        let level_data = model.region_data.entry(level).or_default();
        level_data.anchors = vec![Anchor::new(
            Point::Center,
            plate_id,
            Point::BottomRight,
            -g.level_off_x,
            g.level_off_y,
        )];
        level_data.font_height = Some(g.level_height);
        level_data.font_explicit.height = true;
        model.touch_measure(level);

        let skull_data = model.region_data.entry(skull).or_default();
        skull_data.anchors = vec![Anchor::new(
            Point::Center,
            plate_id,
            Point::BottomRight,
            -g.level_off_x,
            g.level_off_y,
        )];
        skull_data.size = Some((g.skull_size, g.skull_size));

        let raid_data = model.region_data.entry(raid).or_default();
        raid_data.anchors = vec![Anchor::new(Point::Right, plate_id, Point::Left, 0.0, 0.0)];
        raid_data.size = Some((g.raid_size, g.raid_size));

        // Every node written above, named: the plate and its bar by their size and anchor, each
        // region by its new edges. A geometry change re-points the same edges at the same plate.
        model.touch_layout_frame(frame);
        model.touch_layout_retarget_frame(bar, &was_bar, &[plate_id]);
        for (rh, was) in regions.into_iter().zip(was_regions) {
            let now: Vec<u32> = model.region_data.get(&rh).map_or_else(Vec::new, |d| {
                d.anchors.iter().map(|a| a.relative_to).collect()
            });
            model.touch_layout_retarget_region(rh, &was, &now);
        }
        model.nameplates.plates[i].laid_out = Some(g);
    }

    /// The per-frame write, each property only when it moved.
    fn drive(
        model: &mut Model,
        i: usize,
        world: FrameHandle,
        state: &PlateState,
        unknown: &str,
        effects: &mut SyncEffects,
    ) {
        let p = &model.nameplates.plates[i];
        let (frame, bar) = (p.frame, p.bar);
        let (glow, name, level, skull, raid, fill) =
            (p.glow, p.name, p.level, p.skull, p.raid, p.fill);
        let last = p.last.clone();
        let world_id = model.frame_id(world);

        // Re-seated whenever it moves, as the reference does (`0x509ec0`). A moved offset keeps
        // the graph's edges, so the precise touch; the first seat adds an edge, so the retarget.
        if last
            .as_ref()
            .is_none_or(|l| l.top_centre != state.top_centre)
        {
            let fresh = model
                .layout_inputs
                .get(&frame)
                .is_none_or(|i| i.anchors.is_empty());
            let input = model.layout_inputs.entry(frame).or_default();
            input.anchors = vec![Anchor::new(
                Point::Top,
                world_id,
                Point::BottomLeft,
                state.top_centre.0,
                state.top_centre.1,
            )];
            if fresh {
                model.touch_layout_retarget_frame(frame, &[], &[world_id]);
            } else {
                model.touch_layout_frame(frame);
            }
        }

        if last.is_none() {
            effects
                .visibility
                .extend(model.arena.set_shown(frame, true));
        }
        if last.as_ref().is_none_or(|l| l.alpha != state.alpha) {
            model.arena.set_alpha(frame, state.alpha);
        }

        // Raw health on the bar; the fill's reaction colour brightens while lit (`LIT_BOOST`).
        if last
            .as_ref()
            .is_none_or(|l| l.health != state.health || l.max_health != state.max_health)
        {
            if let Some(KindState::StatusBar(sb)) =
                model.arena.frame_mut(bar).map(|f| &mut f.kind_state)
            {
                sb.min = 0.0;
                sb.max = state.max_health;
                sb.value = state.health.clamp(0.0, state.max_health);
            }
            effects.values.push((bar, state.health));
        }
        if last
            .as_ref()
            .is_none_or(|l| l.bar_colour != state.bar_colour || l.lit != state.lit)
        {
            let boost = if state.lit { LIT_BOOST } else { 1.0 };
            let c = state.bar_colour;
            model.region_data.entry(fill).or_default().vertex_color =
                Some([c[0] * boost, c[1] * boost, c[2] * boost, 1.0]);
        }

        if last.as_ref().is_none_or(|l| l.name != state.name) {
            // A pending name draws `UNKNOWNOBJECT` (`0x609324`'s fallback): an empty FontString
            // answers `GetText` with nil, and pfUI's `GetUnitInfo` indexes a table by that answer.
            let text = if state.name.is_empty() {
                unknown
            } else {
                &state.name
            };
            model.region_data.entry(name).or_default().text = Some(text.to_owned());
            model.touch_measure(name);
            model.touch_layout_region(name);
        }
        if last.as_ref().is_none_or(|l| l.hovered != state.hovered) {
            let c = if state.hovered {
                [1.0, 1.0, 0.0, 1.0]
            } else {
                [1.0, 1.0, 1.0, 1.0]
            };
            model.region_data.entry(name).or_default().vertex_color = Some(c);
            // The glow really shows, as addons read mouseover from it; it only paints nothing.
            model.region_data.entry(glow).or_default().hidden = !state.hovered;
            // The glow lives in draw layer 4, HIGHLIGHT, which is off until something highlights
            // the frame. The plate's own `OnEnter` override chains back into the base notify
            // (`0x7cb8a5` -> `0x76b6a0`), so the hover that shows the region enables the layer
            // under it; the region's shown flag alone would leave it dark.
            super::button::set_highlight_layer(model, frame, state.hovered);
        }

        if last.as_ref().is_none_or(|l| {
            l.level != state.level || l.skull != state.skull || l.level_colour != state.level_colour
        }) {
            match (state.level, state.skull) {
                // The skull flag wins the seat, whatever the level.
                (_, true) => {
                    model.region_data.entry(level).or_default().hidden = true;
                    model.region_data.entry(skull).or_default().hidden = false;
                }
                (Some(n), false) => {
                    let c = state.level_colour;
                    let data = model.region_data.entry(level).or_default();
                    data.text = Some(n.to_string());
                    data.vertex_color = Some([c[0], c[1], c[2], 1.0]);
                    data.hidden = false;
                    model.region_data.entry(skull).or_default().hidden = true;
                    model.touch_measure(level);
                    model.touch_layout_region(level);
                }
                // No level yet and no skull: the seat stays empty.
                (None, false) => {
                    model.region_data.entry(level).or_default().hidden = true;
                    model.region_data.entry(skull).or_default().hidden = true;
                }
            }
        }

        if last.as_ref().is_none_or(|l| l.raid_icon != state.raid_icon) {
            match state.raid_icon {
                Some(idx) => {
                    let (u0, v0) = (f32::from(idx & 3) * 0.25, f32::from(idx >> 2) * 0.25);
                    let data = model.region_data.entry(raid).or_default();
                    data.tex_coords = Some(TexCoords::Rect([u0, u0 + 0.25, v0, v0 + 0.25]));
                    data.hidden = false;
                }
                None => model.region_data.entry(raid).or_default().hidden = true,
            }
        }

        model.nameplates.plates[i].last = Some(state.clone());
    }

    /// Retire a plate: hide it, never destroy it (`0x608a10`), so it keeps its child-list index and
    /// comes back as the same Lua object addons key their per-plate state by.
    fn retire(model: &mut Model, i: usize, effects: &mut SyncEffects) {
        if model.nameplates.plates[i].last.is_none() {
            return;
        }
        let frame = model.nameplates.plates[i].frame;
        effects
            .visibility
            .extend(model.arena.set_shown(frame, false));
        model.nameplates.plates[i].last = None;
    }
}

/// One of the plate's textures, with its path and the blend mode the ctor sets (`0x7703f0`).
fn texture(
    model: &mut Model,
    frame: FrameHandle,
    layer: DrawLayer,
    path: &str,
    blend: BlendMode,
) -> RegionHandle {
    let rh = model
        .arena
        .create_region(frame, RegionKind::Texture, layer, 0)
        .expect("live plate");
    let data = model.region_data.entry(rh).or_default();
    data.texture = Some(path.to_string());
    data.blend = blend;
    let _ = model.region_id(rh);
    rh
}

/// One of the plate's two FontStrings, OVERLAY as the ctor re-layers them (`0x7cb438`,
/// `0x7cb4ea`). `justify_v` seats the name by its ink: our shaper's Friz line box is ascent-heavy
/// and would drop it ~8 px below where the reference's metrics put it.
fn font_string(model: &mut Model, frame: FrameHandle, justify_v: JustifyV) -> RegionHandle {
    let rh = model
        .arena
        .create_region(frame, RegionKind::FontString, DrawLayer::Overlay, 0)
        .expect("live plate");
    let data = model.region_data.entry(rh).or_default();
    data.font_path = Some(PLATE_FONT.to_string());
    data.font_explicit.face = true;
    data.justify.set_v(justify_v);
    let _ = model.region_id(rh);
    rh
}

/// Whether a text's owner is a plate. A plate's rect snaps to device pixels as it slides, and its
/// text must follow that rect, not the UI's coarser grid, or it jumps. Asked of the frame so an
/// addon's strings on the plate get it too; a string on the plate's health bar does not.
pub(super) fn is_world_seated(model: &Model, frame: FrameHandle) -> bool {
    model.nameplates.by_frame.contains_key(&frame)
}

/// Whether this is the plate's own glow art on its ADD mode, which the quad walk
/// ([`super::extract`]) skips. Deviation: the reference adds this rim over the bar; we brighten
/// the bar ([`LIT_BOOST`]), because the rim reads as hard edge lines in our linear-blending
/// pipeline. The art has no alpha and is mostly black, so as BLEND it would be an opaque box.
pub(super) fn is_unpainted_glow(data: &RegionData) -> bool {
    data.blend == BlendMode::Add && data.texture.as_deref() == Some(GLOW_TEXTURE)
}

/// The lit bar's brighten, a multiply of the fill tint in encoded sRGB like the client's modulate:
/// 255/215 takes the fill texture's encoded peak exactly to white, so no gradient row clips.
const LIT_BOOST: f32 = 255.0 / 215.0;

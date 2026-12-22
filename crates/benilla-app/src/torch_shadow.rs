//! MONKEY (torch shadows, Phase 1) — the lights' own shadows, one cube of depth
//! pictures a light.
//!
//! **Why this is not Bevy's point shadows.** benilla's world camera sets
//! `bevy::light::cluster::ClusterConfig::None`, which disables Bevy's point/spot clustering AND
//! starves the point-light shadow-map prep — so `fetch_point_shadow` / `clusterable_objects` are
//! DEAD here. The old design (promote the nearest fixtures to shadow-casting `PointLight` proxies and
//! sample their cube maps) could never fire, so it is gone. In its place: this lane picks the
//! interior fixtures that actually LIGHT the player, computes six reverse-Z cube-face `view_proj`s for each, gathers the
//! rigid model parts near it, and publishes it all as [`TorchShadowViews`] (an
//! [`ExtractResource`]). The render world then renders a depth map per fixture
//! (`benilla_world::static_gx::torch_depth`), drawing the static world and the ground straight
//! from their GPU meshes (MODERN, step B2: `static_gx::torch_casters`), and `static_gx.wgsl`'s interior surface lane samples
//! it so a pillar throws a radial shadow.
//!
//! **MONKEY (torch caster selection).** Which fixtures get maps used to be "the four nearest the
//! camera", recomputed and hard-switched every frame. That is the shadow POP: in Northshire Abbey
//! (42 candelabra, ~5 yd apart) the nearest-four set churns every few steps, and every fixture
//! outside it lit with no shadow at all, so a fixture's shadow appeared as you walked up to it and
//! vanished as you moved on. The selection is now (a) ranked by the fixture's own DIRECT
//! CONTRIBUTION at the player using the shaders' profile ([`fixture_score`]), (b) hysteretic
//! (a challenger must beat an incumbent by [`TORCH_SWAP_RATIO`], one swap per
//! [`TORCH_SWAP_COOLDOWN`]), and (c) CROSS-FADED — every slot carries a weight the receivers
//! `mix` with, so a promotion ramps in and a demotion ramps out before the slot is reused. The
//! budget is [`MAX_TORCH_CASTERS`] slots, of which `interiorShadowCasters` (default 12) are filled.
//!
//! MODERN (lighting, step B): ONE shadow list. The candidates are the lights the packer puts in
//! the receivers' table (every `WorldPointLight` but the cube-less proxies and lava), ranked by the
//! light each delivers at the player by the receivers' own law ([`light_score`]), with the
//! packer's own reach. No interior/exterior lanes, no room claims, no night gate, no shadow floor:
//! each promoted light's slot is published by entity ([`TorchShadowViews::fixtures`]) and the
//! packer links the light to it, so `point_visibility` finds a light's cube by index.
//!
//! Gated on `interiorShadows` ([`VideoConfig`]); remove this module + its plugin + the `interiorShadows` cvar and the other lanes are
//! untouched. MONKEY (static torch cache): static_gx and wow_model share the 6416-byte table.
//! Player distance must be <= 4R+3. Contribution ranking,
//! 1.5x hysteresis and fades choose up to twelve of sixteen resident slots; this is still a finite
//! budget, not a promise that a room with forty eligible candles can give all forty cube maps.
//! Rigid furniture joins the cached static geometry. Only the nearest interiorShadowDynamic
//! promoted fixtures (default four, maximum eight, measured from the player) overlay creatures/animated parts.
//!
//! MONKEY (torch lane perf): what the lane costs when nothing is happening. Three fixed per-frame
//! charges were paid regardless of every count dial — which is why `interiorShadowCasters 8` and
//! `interiorShadowDynamic 2` measured identically to the defaults — and each now has a gate:
//! the static-cache FINGERPRINT walks one slot a frame instead of four AND skips even that while
//! the scene census is unchanged ([`TORCH_SCAN_PER_FRAME`], [`PartCensus`]); the moving-caster
//! gather runs at `interiorShadowEntityRate` Hz (default 30, `0` = every frame) over each dynamic
//! fixture's OWN reach rather than the cube's 48 yd ([`entity_gather_due`],
//! [`entity_gather_radius`]); and the receivers skip the table scan where the fixture's direct term
//! is already nothing (`light_hook::POINT_SKIP_EPS`). None of it changes what is drawn: the
//! overlay passes still run every frame from the last mesh, so a lower rate ages a POSE and never
//! removes a shadow. `WOW_TORCH_TRACE=1` prints the three counters as `torch-perf:` lines.

use std::hash::{Hash, Hasher};

use bevy::asset::RenderAssetUsages;
use bevy::camera::Camera;
use bevy::camera::Projection;
use bevy::mesh::Indices;
use bevy::mesh::Mesh;
use bevy::mesh::PrimitiveTopology;
use bevy::prelude::*;
use bevy::render::extract_resource::ExtractResourcePlugin;

use bevy::pbr::MeshMaterial3d;

use benilla_assets::coords::wow_to_bevy;
use benilla_assets::materials::WowModelMaterial;
use benilla_world::billboard::BillboardCard;
use formats::ModelBlend;
// MONKEY (torch owner exclusion): the placement identity an entity-lane caster part carries, and
// the model-local bound the containment fallback is decided on.
use benilla_world::interact::{PickMesh, WorldObject};
use benilla_world::lighting::{
    interior_reach, DynamicInteriors, FireLightGain, LavaLight, LightReach, SpellFxLight,
    SyntheticFireLight, WorldPointLight,
};
use bevy::camera::primitives::Aabb;
// MONKEY (carried light stability): the settle verdict a carried light earns by standing still.
use crate::entities::CarriedLightMotion;
use benilla_world::model_render::{ModelKind, ModelPart, ShadowOccluder};
use benilla_world::rig_palette::{RigPalettes, RigPart, RigSkin};
use benilla_world::static_gx::{
    torch_flame_inside_bounds, LightOwner, SlotMask, TorchDepthWanted, TorchShadowViews,
    TORCH_RANGE,
};
use benilla_world::view::WorldCamera;

use crate::char_select::ClientState;
use crate::net::SelfPlayer;
use crate::video::VideoConfig;

/// How many lights can hold a shadow cube at once — the table's length (`MAX_TORCH_MAPS`).
/// MODERN (lighting, step B2): every eligible light takes one; the atlas sizes their faces.
const MAX_TORCH_CASTERS: usize = TorchShadowViews::MAX_TORCH_MAPS;
/// MODERN (lighting, step B2): the static atlas budget the per-light face sizes are fitted into
/// (texels): 7/8 of the render world's four 4096² pages, the rest is slack for the buddy
/// allocator and for the old cube a resized light keeps until its new one lands.
const ATLAS_BUDGET_TEXELS: u64 = 4 * 4096 * 4096 * 7 / 8;
const FACE_MIN: u16 = 64;
const FACE_MAX: u16 = 1024;
/// MODERN (lighting, step B2): a light keeps its face size while the wanted size stays within this
/// band of it, so a step toward or away from a light does not re-render its cube.
const SIZE_KEEP_LOW: f32 = 0.6;
const SIZE_KEEP_HIGH: f32 = 2.4;
/// MODERN (lighting, step B2): how many lights may be promoted, and how many may rebuild their
/// part-caster mesh, per frame. With every eligible light holding a cube, a town needs dozens.
const TORCH_PROMOTIONS_PER_FRAME: usize = 8;
const TORCH_PART_REBUILDS_PER_FRAME: usize = 4;
/// MONKEY (live bank rank): the cvar and resource consumer share the render allocation's cap.
pub(crate) const MAX_TORCH_DYNAMIC: usize = TorchShadowViews::MAX_TORCH_DYNAMIC;
/// MONKEY (torch caster reach): promote out to FOUR times the fixture's effective reach. Its
/// pool still needs shadows when viewed across the room, long before it lights the player's body.
const TORCH_ELIGIBLE_REACH_MULT: f32 = 4.0;
/// MONKEY (torch caster reach): extra eligibility slack beyond the expanded 4R window (yd).
const TORCH_ELIGIBLE_SLACK: f32 = 3.0;
/// MONKEY (torch caster selection): a challenger must beat the weakest incumbent by this FACTOR
/// before it may take its slot. Pure "best N" thrashes: two candles a step apart trade the lead
/// every few frames as you walk between them, and each trade used to be an instant on/off. 1.5 is
/// wide enough that a real change of room wins immediately and a step sideways never does.
const TORCH_SWAP_RATIO: f32 = 1.5;
/// MONKEY (torch caster selection): and at most ONE contested swap this often (s). The ratio alone
/// still permits a cascade — six slots could each lose their contest in the same frame, which is
/// six shadows changing at once no matter how smooth each fade is.
const TORCH_SWAP_COOLDOWN: f64 = 0.25;
/// MONKEY (torch caster selection): the cross-fade rate (weight per second) — ~1/3 s to ramp a
/// shadow fully in or out. Slow enough to read as "the light reaches you now", fast enough that
/// the geometry is not visibly shadow-less while you stand in front of it.
const TORCH_FADE_RATE: f32 = 3.0;
/// MODERN (lighting, step B): the receivers' point-light law, MIRRORED from
/// `light_hook::point_atten` (keep in sync): inverse square with a 0.5 yd core at gain 2.5.
/// Ranking by the shaders' OWN contribution is the point: distance ranked a bright forge behind
/// you below a dead candle at your feet.
const POINT_CORE_YD: f32 = 0.5;
const POINT_GAIN: f32 = 2.5;
/// MONKEY (static torch cache): how many resident slots have their source FINGERPRINT recomputed
/// per frame. Hashing one fixture's 48 yd source set walks every rigid model part (MODERN, step
/// B2: the static world is keyed by the render world, from its GPU meshes); doing that for all twelve residents every frame hands the CPU back the cost the GPU cache
/// just saved (~12 full scene scans per frame, and it is a per-frame cost even in a room where
/// nothing ever changes).
///
/// MONKEY (torch lane perf): ONE, not four. Four was already the "don't scan them all" compromise,
/// but it is still four full walks of the resident static scene AND of every model part, every
/// frame, forever — measured as the bulk of the ~3 ms the whole lane costs at the Lion's Pride Inn,
/// which is exactly why neither `interiorShadowCasters` nor `interiorShadowDynamic` moved the frame
/// time: the cost was never per map. One slot a frame is a 12-frame (~0.26 s) sweep of a full
/// resident set, which is the same order as the cross-fade a newly promoted slot ramps in over, so
/// nothing the eye can catch waits on it. Two further things keep that honest: a slot that has
/// never been fingerprinted JUMPS the queue (see `scan_start`), so a promotion still builds at
/// once, and the walk itself is skipped whenever the entity-part census has not changed since that slot last looked ([`PartCensus`]).
const TORCH_SCAN_PER_FRAME: usize = 4;
/// MONKEY (torch lane perf): slack (yd) added to a fixture's own reach when gathering MOVING
/// casters for it. The receivers' direct term is `interior_window(d, reach, ..)`, which is exactly
/// zero at `d >= reach`, so a caster further than `reach` from the fixture can only shadow
/// fragments the fixture does not light — it is invisible by construction. The margin covers the
/// part's own extent, because the admission test is on the part's ORIGIN and a body is a couple of
/// yards tall: without it a unit standing just inside the pool with its origin just outside would
/// lose its shadow. (The STATIC gather is untouched at the full [`TORCH_RANGE`]: it is cached, so
/// its radius is not a per-frame cost, and shrinking it would invalidate every cached map.)
const TORCH_ENTITY_REACH_MARGIN: f32 = 4.0;
/// MONKEY (static torch cache): how far (yd²) a fixture may drift from the position its cached map
/// was rendered at before that map is WITHDRAWN. A cached map that is merely STALE (the room
/// streamed a chair in since it was baked) keeps being published — the shadow is a few frames out
/// of date, which is invisible. A map whose fixture MOVED is not stale but WRONG: every projection
/// in it aims from somewhere else, and the published `view_projs` (rebuilt from the live position
/// each frame) no longer address it. Withdrawing a merely-stale map instead was a hard on/off
/// blink: an unready slot's `positions[i].w` is forced to 0 with no fade — precisely the pop the
/// whole cross-fade exists to prevent — for however many frames the rebuild budget takes to reach it.
const TORCH_STALE_DRIFT_SQ: f32 = TorchShadowViews::STALE_DRIFT_SQ;
/// MONKEY (moving fixture): how many slots may be FULLY DYNAMIC in one frame — rebuilt from
/// scratch (static geometry AND entities, into their live layers) because their fixture is
/// physically moving. Shared with the render plan, which keeps a matching separate rebuild budget.
const TORCH_MOVING_MAX: usize = TorchShadowViews::MAX_TORCH_MOVING;
/// MONKEY (moving fixture): how long a fixture must hold still before it is treated as SETTLED and
/// handed back to the cached path. Long enough to cover a walk cycle's pauses and a pet's
/// stop-turn-start, short enough that a brazier dropped on the ground is cached within a second.
const TORCH_MOVING_SETTLE: f64 = 0.75;
/// MONKEY (moving fixture): how far (yd²) a fixture must shift between two frames to count as
/// having MOVED at all. A hand-held flame on an idling NPC jitters by millimetres with the breathe
/// animation; at 60 fps this threshold is ~1.2 yd/s, so an idle never registers and a walk always
/// does. It is deliberately NOT [`TORCH_STALE_DRIFT_SQ`]: that one asks "is the cached map still
/// valid" (a question about the map), this one asks "is the fixture in motion" (a question about
/// the fixture), and a fixture creeping 0.09 yd a frame would answer the first "yes, forever".
const TORCH_MOVING_EPS_SQ: f32 = 0.0004;
/// MONKEY (moving fixture): the fade rate (weight per second) for a moving slot that could NOT get
/// the moving budget — 0.15 s to nothing, five times the normal [`TORCH_FADE_RATE`]. The normal
/// rate exists to keep a *correct* shadow on screen while it dissolves; this one is for a shadow
/// that is already wrong (its map is frozen at a position the light has left), so the only good
/// answer is to get rid of it faster than the eye tracks it, and the fade is there purely so it
/// dissolves instead of blinking.
const TORCH_MOVING_FADE_RATE: f32 = 1.0 / 0.15;
/// MONKEY (torch owner exclusion): how far up the `ChildOf` chain a caster part is followed while
/// asking "is this the host model of the light that is lighting me?" — the entity-lane half of the
/// owner test ([`benilla_world::static_gx::LightOwner::Instance`]). A part's chain to its model
/// frame is `part → (joint → …) → frame`, and a rig's joint chain is the deep part; 64 clears every
/// shipped skeleton (it is `carried_light`'s own `ANCHOR_WALK_DEPTH`, for the same hierarchy) and
/// the cap is there so a malformed cycle can never hang the frame.
const OWNER_WALK_DEPTH: usize = 64;

pub(crate) struct TorchShadowPlugin;

impl Plugin for TorchShadowPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<TorchLane>()
            .init_resource::<TorchShadowViews>()
            // The render world reads the published fixtures/caster through this.
            .add_plugins(ExtractResourcePlugin::<TorchShadowViews>::default())
            .add_systems(Last, update_torch_shadows)
            .add_systems(
                Last,
                want_torch_depth.run_if(
                    resource_exists::<TorchDepthWanted>
                        .and(resource_exists_and_changed::<VideoConfig>),
                ),
            );
    }
}

/// Publishes whether either shadow lane is switched on, which is what sizes the shared depth
/// array. The cvars and not the sun: a resize touches every material, so it happens on a settings
/// change and never at dusk.
fn want_torch_depth(video: Res<VideoConfig>, mut wanted: ResMut<TorchDepthWanted>) {
    let on = interior_shadows_on(&video);
    if wanted.0 != on {
        wanted.0 = on;
    }
}

/// MONKEY (torch caster selection): one OCCUPIED caster slot — a fixture that holds (or is
/// releasing) six depth-map layers. Slots are retained across frames, which is what makes
/// hysteresis and cross-fading possible at all: the old lane recomputed "the nearest four" from
/// scratch every frame and so had no notion of an incumbent to keep.
struct TorchSlot {
    // MONKEY (static torch cache): physical residency survives Vec compaction and rank changes.
    cache_slot: usize,
    mesh: Option<Handle<Mesh>>,
    geometry_key: Option<u64>,
    /// `WOW_TORCH_TRACE`: the key's (pos, entity) parts, to name what re-keyed it.
    key_parts: [u64; 2],
    /// MONKEY (static torch cache): the fixture position `mesh` was actually gathered AT, which is
    /// not necessarily `pos` — the cursor scans only [`TORCH_SCAN_PER_FRAME`] slots a frame, so a
    /// slot can be published several frames after it last rebuilt. `None` until the first build.
    /// See [`TORCH_STALE_DRIFT_SQ`] for why staleness publishes and drift does not.
    built_at: Option<Vec3>,
    /// The fixture entity — the identity the slot is held BY. Matching on entity rather than on
    /// position is what lets a CARRIED torch (which moves every frame) keep its slot.
    fixture: Entity,
    /// Its world position this frame (absolute Bevy), the shader's correlation key.
    pos: Vec3,
    /// Its contribution score at the player this frame (see [`fixture_score`]).
    score: f32,
    /// MONKEY (torch lane perf): the fixture's EFFECTIVE reach in yards — the same `R` the light
    /// packer writes into the receivers' colour row and the same one [`fixture_score`] ranks with.
    /// Carried on the slot so the moving-caster gather can be sized off the light that will
    /// actually be sampled, instead of the cube projection's flat 48 yd far plane.
    reach: f32,
    /// MONKEY (torch lane perf): the `(static-part census, position)` this slot last
    /// FINGERPRINTED at. While both are unchanged its part set cannot have changed either, so the
    /// walk over every model part is skipped outright. `None` = never fingerprinted, which also jumps the scan queue.
    checked: Option<(u64, Vec3)>,
    /// MONKEY (torch owner exclusion): WHO this fixture is part of — the identity its caster
    /// gathers drop out of its own map, so the lamp never shadows itself. `None` for a fixture
    /// that carries no owner tag (an authored WMO MOLT fixture, which has no model at all, and any
    /// light source predating the tag); those fall back to the containment rule alone.
    owner: Option<LightOwner>,
    /// MONKEY (torch owner exclusion): how many items the LAST rebuild of this slot dropped as its
    /// own body — `WOW_TORCH_TRACE` only. Held on the slot rather than in a per-frame counter
    /// because the gather is cached: the answer is "at the last rebuild", not "this frame".
    trace_excluded: (u32, u32),
    /// MONKEY (moving fixture): where the fixture stood LAST frame, and the last time it was seen
    /// to move further than [`TORCH_MOVING_EPS_SQ`]. `still_since` starts "long ago" (0.0) so a
    /// freshly promoted slot takes the ordinary cached path on its first frame and only becomes a
    /// moving slot once it has actually been observed moving — a placed brazier or a standing NPC's
    /// torch must never spend its first three quarters of a second on the moving budget.
    last_pos: Vec3,
    still_since: f64,
    /// MONKEY (moving fixture): this slot holds one of the [`TORCH_MOVING_MAX`] live rebuild
    /// budgets this frame — its caster mesh is regathered and its six faces re-rendered EVERY
    /// frame, from the live fixture position, with the moving entities overlaid.
    moving_live: bool,
    /// MONKEY (moving fixture): …and this one is moving but did NOT get a budget, so it is being
    /// dropped at [`TORCH_MOVING_FADE_RATE`] rather than kept as a stale map.
    fast_fade: bool,
    /// The cross-fade weight, published as `positions[i].w` and applied as `mix(1, shadow, w)` by
    /// both receivers.
    w: f32,
    /// MODERN (lighting, step B2): the face edge this light's cube is published at (texels).
    size: u16,
    /// Set once the slot has lost its contest (or its fixture went out of reach, or the budget
    /// shrank). It keeps rendering while `w` ramps down, and the slot is freed for a challenger
    /// only when `w` reaches 0 — "fade, not switch".
    evicting: bool,
}

impl TorchSlot {
    /// MONKEY (moving fixture): has the fixture left the position its cached map was baked from?
    /// This is [`map_publishable`]'s complement with one extra condition — a slot that has NEVER
    /// built is not "drifted", it is simply new, and belongs to the promotion path rather than to
    /// the moving budget.
    fn drifted(&self) -> bool {
        self.built_at
            .is_some_and(|p| p.distance_squared(self.pos) > TORCH_STALE_DRIFT_SQ)
    }

    /// MONKEY (moving fixture): is this fixture MOVING right now, i.e. does it need its whole cube
    /// re-rendered this frame instead of its cached one republished?
    ///
    /// Two halves, and both are needed. WHO it is: an entity-hosted light ([`LightOwner::Instance`]
    /// — `entities::carried_light`'s pet flames, NPC torches, GameObject braziers) is the only kind
    /// that CAN move, and a fixture that has already drifted off its baked map is proof of motion
    /// whoever owns it. WHETHER it is moving NOW: a placed campfire is `Instance`-owned and never
    /// moves, so the owner alone would put every brazier in a village on the moving budget forever.
    /// `still_since` is stamped by the per-frame motion test and the fixture is handed back to the
    /// cache [`TORCH_MOVING_SETTLE`] after it stops.
    fn moving(&self, now: f64) -> bool {
        (matches!(self.owner, Some(LightOwner::Instance(_))) || self.drifted())
            && now - self.still_since < TORCH_MOVING_SETTLE
    }
}

/// MONKEY (static torch cache): stable physical slots and per-fixture source meshes.
/// Camera drift never rebuilds static geometry; only a source-set/fixture change does.
#[derive(Resource, Default)]
struct TorchLane {
    // MONKEY (static torch cache): only moving casters are rebuilt every frame. Each slot owns
    // its own static geometry handle; a replacement gets a NEW asset id, so the render world
    // cannot certify an old GPU mesh as the newly streamed geometry while uploads catch up.
    entity_mesh: Option<Handle<Mesh>>,
    rebuild_cursor: usize,
    /// MONKEY (torch caster selection): the occupied slots, at most `interiorShadowCasters` of them
    /// (plus any still fading out after the budget shrank). Published in this order.
    slots: Vec<TorchSlot>,
    /// When the last CONTESTED swap was started (seconds of `Time::elapsed`), for the cooldown.
    last_swap: f64,
    /// MONKEY (torch lane perf): when the moving-caster mesh was last REGATHERED, and for which
    /// dynamic set. The mesh is retained between regathers — the six overlay passes still run every
    /// frame from it — so this is a staleness dial on the POSE, never an on/off for the shadow.
    /// The mask rides along because a gather is only valid for the fixtures it was gathered
    /// around: when the dynamic set changes the cadence is overridden and the mesh rebuilt at once.
    entity_at: f64,
    entity_mask: SlotMask,
    /// MONKEY (torch lane perf): `WOW_TORCH_TRACE` accounting for the second in progress — how many
    /// fingerprint walks actually ran, how many regathers, and the last gather's admitted-part
    /// count and radius. Counters, not timings: they are what tells the user whether a cadence or
    /// a gate is doing anything at all.
    trace_scans: u32,
    trace_gathers: u32,
    trace_parts: u32,
    trace_reach: f32,
}

/// MONKEY (torch lane perf): the per-frame "has anything a fingerprint would hash MOVED?" summary,
/// computed ONCE for the whole lane instead of once per scanned slot.
///
/// The fingerprint it guards is order-independent and covers every rigid opaque model part (the
/// static world and the ground are keyed by the render world since step B2). `parts` folds one branch-free mix per part over its
/// entity id, its geometry `Arc` identity, its translation AND one basis column, so an arrival, a
/// despawn, a geometry swap, a move and a rotation each change it. It is deliberately NOT a
/// substitute for the fingerprint — it is scene-wide where the fingerprint is fixture-local, so it
/// can only ever say "nothing changed anywhere, don't bother looking".
#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct PartCensus {
    parts: u64,
}

/// MONKEY (torch caster selection): the interior direct term this fixture delivers at distance `d`
/// — the shaders' own profile (core inverse-square with a soft core, times the C1 window), times
/// the fixture's luminous intensity. This is the ranking key, and it is the answer to the bug: at
/// Northshire's candelabra spacing "nearest 4" and "the 4 that light you" are different sets, and
/// only the second one is stable as you walk, because a fixture's contribution changes smoothly
/// with distance while its RANK by distance changes in steps.
///
/// MONKEY (torch caster selection): one scored candidate — `(fixture, position, score, reach,
/// owner)`. Named so a `(.., x)` pattern over a bare tuple cannot silently re-bind.
type Candidate = (Entity, Vec3, f32, f32, Option<LightOwner>);

/// MONKEY (torch owner exclusion): one fixture in a caster gather — `(slot, position, admission
/// radius, owner)`. The owner rides the gather because the exclusion is per FIXTURE, not per lane:
/// the static gather runs for one slot at a time and is therefore exact, and the shared moving
/// gather (one mesh for the whole dynamic set) excludes a part owned by ANY of its fixtures, which
/// is the only thing one mesh can express.
type GatherFixture = (usize, Vec3, f32, Option<LightOwner>);

/// MODERN (lighting, step B): a light's claim on a shadow cube — the light it delivers at distance
/// `d` by the receivers' own law ([`POINT_GAIN`] / (d² + core²), times the smooth window), with the
/// window stretched from its reach `r` to 4R + slack so a pool seen across the room still ranks:
/// small there, positive, and still falling, reaching zero at the eligibility edge.
fn light_score(lum: f32, d: f32, r: f32) -> f32 {
    let extent = TORCH_ELIGIBLE_REACH_MULT * r + TORCH_ELIGIBLE_SLACK;
    let q = (d / extent.max(1e-4)).clamp(0.0, 1.0);
    let q = q * q;
    let w = (1.0 - q * q).clamp(0.0, 1.0);
    lum.max(0.0) * POINT_GAIN * w * w / (d * d + POINT_CORE_YD * POINT_CORE_YD)
}

/// May a light `player_d` yd from the player, reaching `r` yd, hold a shadow cube?
fn fixture_eligible(player_d: f32, r: f32) -> bool {
    player_d <= TORCH_ELIGIBLE_REACH_MULT * r + TORCH_ELIGIBLE_SLACK
}

/// MONKEY (static torch cache): may a slot publish its cached map this frame? Yes while the
/// fixture still stands where the map was baked from (see [`TORCH_STALE_DRIFT_SQ`]) — staleness in
/// the SURROUNDINGS is invisible for the few frames a rebuild takes, whereas withdrawing the map
/// zeroes the slot's weight with no fade. No when the fixture has moved: the six projections are
/// republished from the live position every frame and would no longer address that depth.
fn map_publishable(built_at: Option<Vec3>, pos: Vec3) -> bool {
    built_at.is_some_and(|p| p.distance_squared(pos) <= TORCH_STALE_DRIFT_SQ)
}

/// MONKEY (moving fixture): split this frame's scored movers into the [`TORCH_MOVING_MAX`] that get
/// a live rebuild and the rest, which are dropped (fast-faded) rather than kept as frozen maps.
///
/// Ranked by the SAME contribution score the whole lane ranks by, so the budget goes to the mover
/// whose shadow the player can actually see, and tied scores fall back to slot order so the answer
/// is deterministic frame to frame — a budget that alternated between two equally-scored pets would
/// fast-fade each of them in turn, which is the churn the whole selection machinery exists to avoid.
fn moving_budget(mut movers: Vec<(usize, f32)>) -> (Vec<usize>, Vec<usize>) {
    movers.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    (
        movers
            .iter()
            .take(TORCH_MOVING_MAX)
            .map(|(i, _)| *i)
            .collect(),
        movers
            .iter()
            .skip(TORCH_MOVING_MAX)
            .map(|(i, _)| *i)
            .collect(),
    )
}

/// MONKEY (static torch cache): the nearest promoted fixtures to the player receive entities.
/// Stable physical-slot tie breaking keeps coincident/equidistant candles deterministic; this
/// subset is independent of contribution ranking and never moves the resident static maps.
fn dynamic_set(fixtures: &[(usize, Vec3)], anchor: Vec3, budget: usize) -> SlotMask {
    let mut nearest = fixtures.to_vec();
    nearest.sort_by(|a, b| {
        a.1.distance_squared(anchor)
            .total_cmp(&b.1.distance_squared(anchor))
            .then(a.0.cmp(&b.0))
    });
    // MONKEY (live bank rank): also clamp resource values that bypass the cvar setter.
    nearest
        .iter()
        .take(budget.clamp(1, MAX_TORCH_DYNAMIC))
        .fold(0, |mask, (i, _)| mask | (1 << i))
}

/// MODERN (lighting, step B2): the camera a light's face size is fitted to.
struct ScreenFit {
    height: f32,
    tan_half_fov: f32,
}

/// MODERN (lighting, step B2): the face edge (texels) a light of reach `reach` at `pos` wants: one
/// shadow texel per screen pixel at the nearest point of its pool. A face spans 90° from the light,
/// so a texel at the pool's edge is `2·reach / edge` yd wide; a pixel at camera distance `D` is
/// `2·D·tan(fov/2) / height` yd. Inside the pool the whole screen can be under it: the maximum.
fn wanted_face_px(pos: Vec3, reach: f32, cam: Vec3, screen: &ScreenFit) -> f32 {
    let nearest = (pos.distance(cam) - reach).max(0.0);
    let fraction = (reach / (nearest * screen.tan_half_fov).max(1e-3)).min(1.0);
    fraction * screen.height
}

/// A power of two in [`FACE_MIN`]..=[`FACE_MAX`], nearest to `px` in log scale.
fn face_for_px(px: f32) -> u16 {
    let log = px.max(1.0).log2().round().clamp(6.0, 10.0);
    (1u16 << log as u16).clamp(FACE_MIN, FACE_MAX)
}

/// MODERN (lighting, step B2): size every slot's faces. A slot keeps its size while the wanted
/// pixels stay inside [`SIZE_KEEP_LOW`]..[`SIZE_KEEP_HIGH`] of it (a resize re-renders the cube);
/// then the sizes are fitted into [`ATLAS_BUDGET_TEXELS`], best-scoring light first, by halving
/// what does not fit — never below [`FACE_MIN`], so every light keeps a shadow.
fn fit_sizes(slots: &mut [TorchSlot], cam: Vec3, screen: &ScreenFit) {
    for slot in slots.iter_mut() {
        let px = wanted_face_px(slot.pos, slot.reach, cam, screen);
        let keep = slot.size != 0
            && px >= f32::from(slot.size) * SIZE_KEEP_LOW
            && px <= f32::from(slot.size) * SIZE_KEEP_HIGH;
        if !keep {
            slot.size = face_for_px(px);
        }
    }
    let mut order: Vec<usize> = (0..slots.len()).collect();
    order.sort_by(|a, b| slots[*b].score.total_cmp(&slots[*a].score));
    let cost = |e: u16| 6 * u64::from(e).pow(2);
    let mut left = ATLAS_BUDGET_TEXELS;
    for (k, &i) in order.iter().enumerate() {
        // Hold back the minimum for everyone after this light.
        let reserve = (order.len() - k - 1) as u64 * cost(FACE_MIN);
        let mut e = slots[i].size;
        while e > FACE_MIN && cost(e) + reserve > left {
            e /= 2;
        }
        slots[i].size = e;
        left = left.saturating_sub(cost(e));
    }
}

/// MONKEY (torch lane perf): the radius the MOVING-caster gather admits parts inside, for a
/// fixture of effective reach `reach`. See [`TORCH_ENTITY_REACH_MARGIN`] for why `reach + margin`
/// is the honest bound and not a tightening of the effect; clamped to [`TORCH_RANGE`] because
/// nothing outside the cube projection can be recorded anyway.
fn entity_gather_radius(reach: f32) -> f32 {
    if !reach.is_finite() {
        return TORCH_RANGE;
    }
    (reach + TORCH_ENTITY_REACH_MARGIN).clamp(TORCH_ENTITY_REACH_MARGIN, TORCH_RANGE)
}

/// MONKEY (torch lane perf): is `origin` inside ANY of the gather's fixtures' own radii — the
/// UNION that replaced "48 yd of every dynamic fixture". Split out as a pure function because it is
/// the whole admission rule of the gather and the one part of it worth a test.
fn within_any_reach(fixtures: &[GatherFixture], origin: Vec3) -> bool {
    fixtures
        .iter()
        .any(|(_, p, r, _)| p.distance_squared(origin) <= r * r)
}

/// MONKEY (torch owner exclusion): is this entity-lane caster part the fixture's OWN body?
///
/// The entity half of `static_gx`'s `torch_item_is_emitter`, and deliberately the same two rules in
/// the same order — a part must not cast or not cast depending on which lane happens to be drawing
/// its placement that frame:
///
///  1. OWNERSHIP. A placed light names its placement by content ([`LightOwner::Placement`]), and
///     the entity path's parts carry a CLONE of that identity, so a doodad still in its feather
///     band (or one the retained lane never took) is excluded exactly as its retained twin is. A
///     carried light names its host model FRAME instead ([`LightOwner::Instance`] — a GameObject
///     brazier, an NPC's torch have no placement identity at all), and a part is its body iff it
///     hangs under that frame.
///  2. CONTAINMENT of the flame in the part's own bound, shared verbatim with the retained lane
///     ([`torch_flame_inside_bounds`], including the fixture-size cap that stops a room-sized batch
///     from claiming every candle in it).
///
/// Excluded if ANY fixture of the gather owns it: the moving gather feeds ONE mesh to up to eight
/// fixtures, so per-fixture exclusion is not representable there. The cost is that a self-lit
/// creature stops casting for the other fixtures of the same dynamic set — a shadow that is at
/// worst missing, against a self-shadow artefact that is always visible.
///
/// **Rule 2 never applies to a CREATURE.** A body standing against a wall torch has that torch's
/// flame inside its own bounding box perfectly often, and a player who walks up to a brazier and
/// loses their shadow is a worse bug than the one this function exists to fix. A creature that
/// really does carry its own light (an imp's hand fire, a fire elemental, a torch-bearing guard)
/// is covered by rule 1 instead, which is exact — `entities::carried_light` tags every one of
/// those lights with the frame it hangs under.
fn part_is_own_body(
    ents: &EntityCasters,
    fixtures: &[GatherFixture],
    entity: Entity,
    kind: ModelKind,
    object: Option<&WorldObject>,
    global: Option<&GlobalTransform>,
    aabb: Option<&Aabb>,
) -> bool {
    let bound = (kind != ModelKind::Creature)
        .then_some(())
        .and(global.zip(aabb));
    fixtures.iter().any(|(_, pos, _, owner)| {
        let owned = match owner.map(|o| (o, o.instance())) {
            Some((_, Some(frame))) => hangs_under(ents, entity, frame),
            Some((o, None)) => object.is_some_and(|obj| o.owns(obj)),
            None => false,
        };
        owned
            || bound.is_some_and(|(g, b)| {
                torch_flame_inside_bounds(g.affine(), b.center.into(), b.half_extents.into(), *pos)
            })
    })
}

/// MONKEY (torch owner exclusion): is `entity` `frame`, or a descendant of it? See
/// [`OWNER_WALK_DEPTH`] for the cap.
fn hangs_under(ents: &EntityCasters, entity: Entity, frame: Entity) -> bool {
    let mut at = entity;
    for _ in 0..OWNER_WALK_DEPTH {
        if at == frame {
            return true;
        }
        let Ok(parent) = ents.parents.get(at) else {
            return false;
        };
        at = parent.parent();
    }
    false
}

/// MONKEY (torch lane perf): is a REGATHER of the moving-caster mesh due this frame?
///
/// `rate == 0` is the pre-feature every-frame behaviour, kept as the live A/B. A changed dynamic
/// SET always forces one — the mesh is only valid for the fixtures it was gathered around, and
/// keeping a stale one there would put a shadow in a room the overlay no longer serves. `elapsed`
/// is compared against `1/rate` with a small tolerance so a 30 Hz cadence on a 60 fps frame lands
/// on every other frame rather than alternating 1 and 3 frames as the two clocks beat.
fn entity_gather_due(rate: u32, elapsed: f64, mask: SlotMask, last_mask: SlotMask) -> bool {
    rate == 0 || mask != last_mask || elapsed >= 1.0 / f64::from(rate) - 1e-4
}

/// MONKEY (torch caster selection): the entity-caster query trio, bundled as ONE `SystemParam`.
/// Not tidiness — [`update_torch_shadows`] sat at 15 of Bevy's 16 system params before this change
/// added the player anchor and the interior knobs, and three separate members would not compile.
#[derive(bevy::ecs::system::SystemParam)]
#[allow(clippy::type_complexity)] // the caster query, written inline by the lane's own contract
struct EntityCasters<'w, 's> {
    /// The SAME query the world lane passes to `collect_entity_geometry` (written inline by that
    /// contract so a lane can pass its own).
    parts: Query<
        'w,
        's,
        (
            Entity,
            &'static PickMesh,
            &'static ModelPart,
            Option<&'static GlobalTransform>,
            Option<&'static RigPart>,
            &'static ShadowOccluder,
            Option<&'static MeshMaterial3d<WowModelMaterial>>,
            // MONKEY (torch owner exclusion): the placement identity the entity lane carries (a
            // CLONE of the retained lane's `Arc`, which is why the owner key compares by content),
            // and the model-local bound the containment fallback needs. Both `Option`: a part that
            // has neither is simply never excluded, which is the safe failure direction.
            Option<&'static WorldObject>,
            Option<&'static Aabb>,
        ),
        Without<BillboardCard>,
    >,
    /// MONKEY (torch owner exclusion): the hierarchy walk for a CARRIED light's owner — a brazier
    /// GameObject's light names its model frame, and its own meshes are that frame's descendants.
    parents: Query<'w, 's, &'static ChildOf>,
    rigs: Query<'w, 's, &'static RigSkin>,
    palettes: Res<'w, RigPalettes>,
}

/// MONKEY (daylight: terrain torch casters): does an EXTERIOR slot's static map include the ground?
/// The cvar `torchTerrainShadows`, or `WOW_TORCH_TERRAIN=0|1` (read once) for hermetic captures.
fn terrain_casters_on(video: &VideoConfig) -> bool {
    static ENV: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    ENV.get_or_init(
        || match std::env::var("WOW_TORCH_TERRAIN").ok().as_deref() {
            Some("1") => Some(true),
            Some("0") => Some(false),
            _ => None,
        },
    )
    .unwrap_or(video.torch_terrain_shadows)
}

/// The INTERIOR lane is active when its shadow toggle is on.
fn interior_shadows_on(video: &VideoConfig) -> bool {
    video.interior_shadows
}

#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)] // one Bevy system's full input set
fn update_torch_shadows(
    video: Res<VideoConfig>,
    state: Res<State<ClientState>>,
    mut lane: ResMut<TorchLane>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut views: ResMut<TorchShadowViews>,
    cameras: Query<(&GlobalTransform, &Camera, &Projection), With<WorldCamera>>,
    // MONKEY (torch caster selection): the RANKING ANCHOR. Shadows are for the player's own
    // surroundings — a free-look camera swung across the room must not re-pick the casters — so
    // scoring is done at the body, and only falls back to the camera when there is none (the glue
    // scene, a capture fixture, the frame before the player streams in).
    player: Query<&GlobalTransform, With<SelfPlayer>>,
    // MODERN (lighting, step B): every light the packer lights with. The intensity/colour and the
    // authored reach ride along (the score is the light's own contribution, so the lane reads
    // exactly what the packer reads). MONKEY (carried light stability): `Has<ChildOf>` +
    // `Option<&CarriedLightMotion>` let the filter refuse a MOVING carried light a slot.
    // MONKEY (torch owner exclusion): `Option<&LightOwner>` — who this fixture is part of; the
    // caster gathers drop that body from the light's own map.
    torches: Query<
        (
            Entity,
            &GlobalTransform,
            &WorldPointLight,
            Option<&LightReach>,
            Has<SyntheticFireLight>,
            Has<ChildOf>,
            Option<&crate::entities::CarriedLightMotion>,
            Option<&LightOwner>,
        ),
        // Lava is an AREA source (a lake of small fixtures), not a point a cube can stand for; a
        // spell light is a flash that lives about as long as a cube's fade-in, and a missile one
        // moves every frame: neither is worth a cube (a shadow ray will cover them later).
        (Without<LavaLight>, Without<SpellFxLight>),
    >,
    // MONKEY (torch caster selection): `atten_scale` — a fixture's EFFECTIVE radius is its authored
    // end times this live cvar, and the score's window is a fraction of that radius. Reading the
    // same resource the packer folds into the shader's `.w` keeps ranking and rendering agreed.
    interiors: Res<DynamicInteriors>,
    fire_gain: Res<FireLightGain>,
    // MONKEY (Phase 3B): the entity caster inputs, bundled (see [`EntityCasters`]).
    ents: EntityCasters,
    time: Res<Time>,
    mut last_trace: Local<f64>,
) {
    let on = interior_shadows_on(&video) && *state.get() == ClientState::InWorld;
    if !on {
        teardown(&mut lane, &mut meshes, &mut views);
        return;
    }
    let Some((cam_gt, camera, projection)) = cameras.iter().next() else {
        return;
    };
    let cam = cam_gt.translation();
    // MODERN (lighting, step B2): the screen the face sizes are fitted to.
    let screen = ScreenFit {
        height: renderer_feeder::RendererFeeder::camera_physical_viewport_size(camera)
            .map_or(1080.0, |s| s.y as f32),
        tan_half_fov: match projection {
            Projection::Perspective(p) => (p.fov * 0.5).tan(),
            _ => 1.0,
        },
    };

    // (1) MONKEY (torch caster selection): who casts. Three rules, in this order.
    //
    //   RANK BY CONTRIBUTION, NOT DISTANCE. The old lane took the four fixtures nearest the camera
    //   and hard-switched the set every frame. In a candle-dense room that set churns every few
    //   steps — Northshire Abbey authors 42 candelabra about 5 yd apart — and every fixture NOT
    //   in it lit with no shadow at all, so shadows visibly popped in as you approached a candle
    //   and out again as you passed it. Scoring by the light's own direct term at the PLAYER makes
    //   the ranking a smooth function of position instead of a step function, and makes it right:
    //   a bright forge across the room outranks a guttering candle at your feet, which is what the
    //   eye expects of a shadow.
    //
    //   HYSTERESIS. A smooth score still crosses. An incumbent keeps its slot unless a challenger
    //   beats it by TORCH_SWAP_RATIO, and at most one contested swap starts per
    //   TORCH_SWAP_COOLDOWN — so walking the candle corridor does not trade slots every step.
    //
    //   FADE, NOT SWITCH. A promoted slot ramps its weight 0 to 1; a losing one ramps 1 to 0 and is
    //   only REPLACED at 0 (it keeps rendering while it fades). The receivers apply the weight as
    //   `mix(1, shadow, w)`, so a shadow dissolves rather than blinking.
    let anchor = player
        .iter()
        .next()
        .map(GlobalTransform::translation)
        .unwrap_or(cam);
    // MODERN (lighting, step B2): every eligible light, up to the table (the atlas fits the sizes).
    let want = MAX_TORCH_CASTERS;
    let dt = time.delta_secs();
    let now = time.elapsed_secs_f64();
    // MONKEY (moving fixture): who held a live rebuild budget LAST frame. Read before the candidate
    // closure because the closure needs it and `lane` is borrowed mutably from (1b) on; last
    // frame's answer is the right one anyway — the point of the test is incumbency.
    let live_held: Vec<Entity> = lane
        .slots
        .iter()
        .filter(|s| s.moving_live)
        .map(|s| s.fixture)
        .collect();

    // (1a) MODERN (lighting, step B): every light the receivers are lit by is a candidate, ranked
    // by what it delivers at the player ([`light_score`]); each pool is eligible from 4R + slack.
    let mut cands: Vec<Candidate> = torches
        .iter()
        .filter_map(|(e, gt, pl, reach, synthetic, carried, motion, owner)| {
            // MONKEY (moving fixture): a moving CARRIED light (a pet's hand flame, an NPC's torch)
            // must re-render its whole cube every frame; only [`TORCH_MOVING_MAX`] can be afforded,
            // so one is admitted only if it already holds such a budget or one is free. Settled
            // ones (a placed brazier, a campfire) take the ordinary cached path.
            if carried
                && !motion.is_some_and(CarriedLightMotion::settled)
                && !live_held.contains(&e)
                && live_held.len() >= TORCH_MOVING_MAX
            {
                return None;
            }
            let p = gt.translation();
            let d = p.distance(anchor);
            // The packer's own reach (`build_light_data`): the authored MOLT end times the live
            // `interiorAttenScale` where there is one, else the source's own range.
            let r = reach
                .map(|r| r.0)
                .filter(|r| *r > 0.5)
                .map_or(pl.range, |r| interior_reach(r, interiors.atten_scale));
            if !fixture_eligible(d, r) {
                return None;
            }
            // The packer's own recovery of authored colour x intensity (`spawn_point_light`
            // premultiplied 4*pi), as Rec.709 luminance: ONE scalar for "how much light is this",
            // with the same synthetic-only gain the packer applies.
            let base = pl.intensity / (4.0 * std::f32::consts::PI);
            let c = pl.color;
            let gain = if synthetic { fire_gain.0.max(0.0) } else { 1.0 };
            let lum = (0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]).max(0.0) * base * gain;
            let score = light_score(lum, d, r);
            (score > 0.0).then_some((e, p, score, r, owner.copied()))
        })
        .collect();
    cands.sort_by(|a, b| b.2.total_cmp(&a.2));

    // (1b) Refresh the incumbents against this frame's candidates. A fixture that dropped out of
    // the set (it moved away, despawned, its room streamed out) starts fading rather than
    // vanishing. A slot past the live budget does the same, so lowering `interiorShadowCasters`
    // fades its extra shadows out instead of cutting them.
    for (i, slot) in lane.slots.iter_mut().enumerate() {
        match cands.iter().find(|(e, ..)| *e == slot.fixture) {
            Some((_, p, sc, r, owner)) => {
                slot.pos = *p;
                slot.score = *sc;
                slot.reach = *r;
                // The owner tag can only ever LAND (it is written at spawn and never removed), so
                // refreshing it here is what lets a fixture promoted on its very first frame pick
                // it up rather than casting its own body's shadow until it is next re-promoted.
                slot.owner = *owner;
            }
            None => {
                slot.score = 0.0;
                slot.evicting = true;
            }
        }
        if i >= want {
            slot.evicting = true;
        }
    }

    // (1b2) MONKEY (moving fixture): the motion test and the live-rebuild budget.
    //
    // The bug this answers: a carried light's slot kept publishing the cube it baked at `built_at`
    // while the light pool followed the pet, so the imp walked around the Darkshire inn dragging a
    // dark smear that belonged to where it had been. The eviction rule that produced it ("a drifted
    // slot on its way out publishes from `built_at` and fades") is correct for a fixture that is
    // LEAVING; it is simply the wrong rule for one that is merely walking, and the only right
    // answer for that one is to re-render it.
    //
    // Ordering matters: this sits between the incumbent refresh (which wrote this frame's `pos` and
    // `score`) and the weight ramp below (which needs to know who fades fast), so every slot's
    // verdict is made from fresh positions and acted on in the same frame it is made.
    for slot in lane.slots.iter_mut() {
        if slot.pos.distance_squared(slot.last_pos) > TORCH_MOVING_EPS_SQ {
            slot.still_since = now;
        }
        slot.last_pos = slot.pos;
    }
    let (live, dropped) = moving_budget(
        lane.slots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.moving(now))
            .map(|(i, s)| (i, s.score))
            .collect(),
    );
    for (i, slot) in lane.slots.iter_mut().enumerate() {
        slot.moving_live = live.contains(&i);
        // A mover past the cap is withdrawn rather than kept: a frozen map on a fixture that is
        // still walking is a shadow in the wrong place, which is worse than no shadow. It still
        // FADES (over 0.15 s) rather than blinking, and it still publishes from `built_at` while it
        // does, which is what the `evicting` flag buys it in the publish step below.
        slot.fast_fade = dropped.contains(&i);
        if slot.fast_fade {
            slot.evicting = true;
        }
    }

    // (1c) Ramp the weights, then release the slots that finished fading out.
    let step = TORCH_FADE_RATE * dt;
    for slot in lane.slots.iter_mut() {
        // MONKEY (moving fixture): a dropped mover leaves five times faster — see the const.
        let step = if slot.fast_fade {
            TORCH_MOVING_FADE_RATE * dt
        } else {
            step
        };
        slot.w = if slot.evicting {
            (slot.w - step).max(0.0)
        } else {
            (slot.w + step).min(1.0)
        };
    }
    lane.slots.retain(|s| {
        let release = s.evicting && s.w <= 0.0;
        if release {
            if let Some(mesh) = &s.mesh {
                meshes.remove(mesh.id());
            }
        }
        !release
    });

    // (1d) Fill free slots from the best unassigned candidates. A newly filled slot starts at
    // w = 0 and fades IN. Note this can only run once a fading slot has fully drained, which is
    // what stops a churn from being visible even when the SELECTION churns.
    // MONKEY (static torch cache): at most two new residents per frame, including startup.
    let mut promotions = 0;
    while lane.slots.len() < want && promotions < TORCH_PROMOTIONS_PER_FRAME {
        let Some(&(e, p, sc, reach, owner)) = cands
            .iter()
            .find(|(e, ..)| !lane.slots.iter().any(|s| s.fixture == *e))
        else {
            break;
        };
        let cache_slot = (0..MAX_TORCH_CASTERS)
            .find(|i| !lane.slots.iter().any(|s| s.cache_slot == *i))
            .unwrap();
        promotions += 1;
        lane.slots.push(TorchSlot {
            cache_slot,
            mesh: None,
            geometry_key: None,
            key_parts: [0; 2],
            built_at: None,
            fixture: e,
            pos: p,
            score: sc,
            reach,
            checked: None,
            owner,
            trace_excluded: (0, 0),
            // MONKEY (moving fixture): born settled — `still_since` at 0 is "moved long ago", so
            // the first frame takes the ordinary (queue-jumping) cached build and only an observed
            // move promotes the slot onto the live budget.
            last_pos: p,
            still_since: 0.0,
            moving_live: false,
            fast_fade: false,
            w: 0.0,
            evicting: false,
            size: 0,
        });
    }

    // (1e) The contested swap: the best unassigned candidate takes the weakest incumbent's slot
    // only if it beats it by the ratio AND the cooldown has elapsed. Marking `evicting` rather
    // than replacing is the whole of "fade, not switch" — (1c) drains it and (1d) refills it a
    // fade later, by which time the challenger has been re-scored at the player's new position.
    if now - lane.last_swap >= TORCH_SWAP_COOLDOWN {
        let weakest = lane
            .slots
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.evicting)
            .min_by(|a, b| a.1.score.total_cmp(&b.1.score))
            .map(|(i, s)| (i, s.score));
        let challenger = cands
            .iter()
            .find(|(e, ..)| !lane.slots.iter().any(|s| s.fixture == *e))
            .map(|(_, _, sc, ..)| *sc);
        if let (Some((idx, weak)), Some(best)) = (weakest, challenger) {
            if best > weak * TORCH_SWAP_RATIO {
                lane.slots[idx].evicting = true;
                lane.last_swap = now;
            }
        }
    }

    // (1f) MODERN (lighting, step B2): each light's face size, by the screen its pool covers.
    fit_sizes(&mut lane.slots, cam, &screen);

    // The published set, in slot order: fixture, position, score (trace only) and fade weight,
    // capped at the table's allocation.
    let promoted: Vec<(usize, Entity, Vec3, f32, f32)> = lane
        .slots
        .iter()
        .take(MAX_TORCH_CASTERS)
        .map(|s| (s.cache_slot, s.fixture, s.pos, s.score, s.w))
        .collect();

    // (2) MONKEY (static torch cache): fingerprint resident SOURCE geometry per fixture, not
    // StaticGx's change tick (frame bookkeeping changes it continuously). This catches arrivals,
    // removals and replacements even with a stationary camera. Entity-resident rigid furniture
    // joins the static mesh; creatures and skinned/animated parts belong to the dynamic overlay.
    let fixture_positions: Vec<_> = promoted.iter().map(|(i, _, p, ..)| (*i, *p)).collect();
    // MONKEY (moving fixture): a live slot is dynamic BY DEFINITION — the moving entities are half
    // of what makes its map wrong when it is frozen (the pet's own body is usually excluded as its
    // own owner, but everyone it walks past is not), and the overlay is where they are drawn. OR'd
    // in rather than folded into `dynamic_set`'s nearest-N so the cvar keeps meaning exactly what
    // it says; `torch_cache_plan` still clamps the union to the eight-cube live bank.
    let moving_mask = lane
        .slots
        .iter()
        .filter(|s| s.moving_live)
        .fold(0 as SlotMask, |mask, s| mask | (1 << s.cache_slot));
    let dynamic = dynamic_set(
        &fixture_positions,
        anchor,
        video.interior_shadow_dynamic as usize,
    ) | moving_mask;
    let mut rebuilt = 0;
    // MONKEY (moving fixture): the live slots' own rebuild allowance, kept apart from `rebuilt`.
    let mut moving_rebuilt = 0;
    let mut static_rebuilt: SlotMask = 0;
    // MONKEY (torch lane perf): how many fingerprint walks the gate actually let through this
    // frame, folded into the lane's per-second trace below (`lane` is mutably borrowed inside the
    // loop, so the counter cannot live on it until the loop has finished).
    let mut lane_scans = 0u32;
    let mut published = TorchShadowViews {
        count: promoted
            .iter()
            .map(|(i, ..)| *i as u32 + 1)
            .max()
            .unwrap_or(0),
        soft: video.interior_shadow_soft,
        terrain: terrain_casters_on(&video),
        dynamic_mask: dynamic,
        // MONKEY (moving fixture): the render plan's own budget follows the same set.
        moving_mask,
        ..Default::default()
    };
    // MONKEY (static torch cache): rotate service order so two moving/carried fixtures cannot
    // consume the rebuild budget forever and starve a newly resident room's static maps. The
    // rotation bounds the SCAN as well as the rebuild (see TORCH_SCAN_PER_FRAME): fingerprinting a
    // fixture's surroundings is the one part of this lane that is O(resident scene), so doing it
    // for every slot every frame would be the new cost ceiling — and at most two of those slots
    // could act on the answer anyway.
    let slot_count = lane.slots.len();
    // MONKEY (torch lane perf): the scene-wide census, computed ONCE for the whole lane rather
    // than implicitly once per scanned slot: one branch-free mix per rigid opaque model part.
    // While it is unchanged a slot's part set cannot have changed either, so its walk is skipped.
    // MODERN (lighting, step B2): the static world and the ground are no longer gathered here —
    // the render world draws their GPU meshes into the cube and keys them itself.
    let census = if slot_count > 0 {
        PartCensus {
            parts: static_part_census(&ents),
        }
    } else {
        PartCensus::default()
    };
    // A slot that has NEVER been fingerprinted jumps the queue: with one scan a frame a fresh
    // promotion would otherwise wait a whole sweep for its first map, and a slot with no map
    // publishes none (`map_publishable`), so that wait is a shadow that is simply missing. There
    // are at most two promotions a frame, so this can never crowd the rotation out for long.
    let start = lane
        .slots
        .iter()
        .position(|s| s.checked.is_none())
        .unwrap_or_else(|| {
            if slot_count == 0 {
                0
            } else {
                lane.rebuild_cursor % slot_count
            }
        });
    let scan = slot_count.min(TORCH_SCAN_PER_FRAME);
    // MONKEY (moving fixture): a live slot is scanned EVERY frame, in addition to (and ahead of)
    // the cursor's window. It cannot wait its turn in a rotation that takes a dozen frames to come
    // round: its fingerprint changes every frame by construction (`slot.pos` is hashed into it), so
    // "wait for the cursor" and "publish a map baked somewhere else for twelve frames" are the same
    // sentence. The two budgets stay separate below, so this never costs the resident slots their
    // own rebuild.
    let mut scanning: Vec<usize> = lane
        .slots
        .iter()
        .enumerate()
        .filter(|(_, s)| s.moving_live)
        .map(|(i, _)| i)
        .collect();
    for offset in 0..scan {
        let index = (start + offset) % slot_count;
        if !scanning.contains(&index) {
            scanning.push(index);
        }
    }
    for index in scanning {
        let slot = &mut lane.slots[index];
        let i = slot.cache_slot;
        // MONKEY (moving fixture): this slot's verdict, read once — it picks the gather radius,
        // the rebuild budget and whether the mesh asset is reused in place.
        let moving = slot.moving_live;
        // MONKEY (moving fixture): a moving fixture gathers static geometry inside its OWN reach
        // rather than the cube's flat 48 yd. The receivers' direct term is exactly zero past
        // `reach` (`interior_window`), so everything between the two radii could only ever shadow
        // fragments this fixture does not light — for a cached slot that waste is paid once and
        // does not matter, but this slot pays it EVERY frame, and an imp's flame reaches ~10 yd
        // where the cube reaches 48 (a hundredth of the volume). Settled slots keep the full range
        // verbatim, so no cached key or mesh changes meaning.
        let range = if moving {
            entity_gather_radius(slot.reach)
        } else {
            TORCH_RANGE
        };
        // MODERN (lighting, step B): where this slot's cube is cast FROM. A settled light keeps
        // the origin its cube was rendered at while it stays inside `TORCH_STALE_DRIFT_SQ` of it —
        // a lamp on an animated bone sways by centimetres every frame, and keying (and publishing)
        // the live bits re-rendered its cube from a new origin five times a second, each time with
        // a new caster mesh the GPU did not have yet: a one-frame light leak, seen as flicker. A
        // shadow cast from 10 cm off the flame is not visible; a blink is.
        let origin = if moving {
            slot.pos
        } else {
            slot.built_at
                .filter(|_| map_publishable(slot.built_at, slot.pos))
                .unwrap_or(slot.pos)
        };
        // MONKEY (torch lane perf): the skip. The fixture's own position joins the census because
        // it is hashed INTO the fingerprint (a carried torch moves without the world changing),
        // and a slot is only ever stamped once its key is actually committed below — a rebuild
        // deferred by the budget must come back and try again, not be certified as looked at.
        if slot.checked == Some((census.parts, origin)) {
            continue;
        }
        lane_scans += 1;
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        slot.fixture.hash(&mut hash);
        origin.to_array().map(f32::to_bits).hash(&mut hash);
        // MONKEY (torch owner exclusion): the owner is part of the ADMISSION, so it is part of the
        // FINGERPRINT by construction — a key computed over a different source set than the mesh
        // would certify the wrong geometry as current. (It needs no separate hash lane: the owner
        // is a function of `slot.fixture`, which is hashed above, and it never changes for a slot.)
        let owner = slot.owner;
        let gather = [(i, origin, range, owner)];
        let mut entity_key = 0u64;
        for (entity, pick, part, global, rig, occluder, _, object, aabb) in &ents.parts {
            if !static_part(part, rig.is_some()) || !occluder.0 {
                continue;
            }
            let Some(global) = global else { continue };
            if global.translation().distance_squared(origin) > range * range {
                continue;
            }
            // The same exclusion the gather below applies, or the key would certify a mesh that
            // was never built from this set.
            if part_is_own_body(
                &ents,
                &gather,
                entity,
                part.kind,
                object,
                Some(global),
                aabb,
            ) {
                continue;
            }
            // Arc identity catches geometry replacement, transform bits catch moved furniture.
            let mut part_hash = std::collections::hash_map::DefaultHasher::new();
            entity.hash(&mut part_hash);
            (std::sync::Arc::as_ptr(&pick.0) as usize).hash(&mut part_hash);
            global
                .to_matrix()
                .to_cols_array()
                .map(f32::to_bits)
                .hash(&mut part_hash);
            entity_key = entity_key.wrapping_add(part_hash.finish());
        }
        entity_key.hash(&mut hash);
        let key = hash.finish();
        let dirty = slot.geometry_key != Some(key);
        let parts = [
            origin
                .to_array()
                .map(f32::to_bits)
                .iter()
                .fold(0u64, |a, b| a.rotate_left(21) ^ u64::from(*b)),
            entity_key,
        ];
        if dirty && slot.geometry_key.is_some() && std::env::var_os("WOW_TORCH_TRACE").is_some() {
            let names = ["pos", "entity"];
            let changed: Vec<&str> = (0..2)
                .filter(|k| parts[*k] != slot.key_parts[*k])
                .map(|k| names[k])
                .collect();
            info!(
                "torch-rekey: slot {i} {:?} moving {moving} changed {changed:?}",
                slot.fixture
            );
        }
        if !dirty {
            slot.checked = Some((census.parts, origin));
        }
        // MONKEY (moving fixture): two budgets, not one. A moving slot asks to rebuild every
        // frame, so sharing the resident slots' two would let one walking pet freeze every static
        // map in the room for as long as it walked.
        let afford = if moving {
            moving_rebuilt < TORCH_MOVING_MAX
        } else {
            rebuilt < TORCH_PART_REBUILDS_PER_FRAME
        };
        if dirty && afford {
            // MONKEY (moving fixture): recycle THIS slot's own buffers when it is live, so a
            // fixture that rebuilds sixty times a second does not allocate two Vecs a frame.
            let (mut positions, mut indices) = slot
                .mesh
                .as_ref()
                .filter(|_| moving)
                .and_then(|h| meshes.get_mut(h))
                .map(take_mesh_buffers)
                .unwrap_or_default();
            let (_, part_excluded) =
                collect_torch_entities(&ents, true, &gather, &mut positions, &mut indices);
            slot.trace_excluded = (0, part_excluded);
            // MONKEY (moving fixture): a live slot MUTATES its mesh in place and keeps its asset
            // id; only a settled rebuild takes a fresh one. Two reasons. A new `Mesh` asset every
            // frame churns a vertex+index GPU allocation per frame per mover. And, worse, a brand
            // new asset is not certified resident on the frame it is added — `torch_cache_plan`
            // answers an unready mesh by clearing the slot's ready bit, which `TorchTable::pack`
            // turns into a zero cross-fade weight: the shadow would blink off on exactly the frames
            // the fixture is moving. With the id stable the mesh is always ready, and the render
            // plan rebuilds a `moving_mask` slot unconditionally instead of on an id change.
            match slot
                .mesh
                .as_ref()
                .filter(|_| moving)
                .and_then(|h| meshes.get_mut(h))
            {
                Some(mesh) => restore_mesh_buffers(mesh, positions, indices),
                None => {
                    let mut mesh = empty_shadow_mesh();
                    restore_mesh_buffers(&mut mesh, positions, indices);
                    if let Some(old) = slot.mesh.replace(meshes.add(mesh)) {
                        meshes.remove(old.id());
                    }
                }
            }
            slot.geometry_key = Some(key);
            slot.key_parts = parts;
            slot.built_at = Some(origin);
            slot.checked = Some((census.parts, origin));
            if moving {
                moving_rebuilt += 1
            } else {
                rebuilt += 1
            }
            static_rebuilt |= 1 << i;
        }
    }
    // Advance past everything scanned, not just what was rebuilt, so the window sweeps the whole
    // resident set at a steady rate instead of re-examining the head of it.
    lane.rebuild_cursor = (start + scan) % slot_count.max(1);

    // MONKEY (static torch cache): publish EVERY slot every frame — position, fade weight and the
    // six projections all move with the fixture and the cross-fade, and only the caster MESH is
    // cached. A slot whose map is stale (dirty, awaiting its rebuild turn) still publishes it; a
    // slot whose fixture has drifted away from where its map was baked publishes none, which forces
    // its weight to zero rather than showing shadows cast from a position the light has left.
    for slot in &lane.slots {
        let i = slot.cache_slot;
        // MONKEY (carried light stability): where this slot casts FROM this frame. Normally the
        // live fixture position. A slot that has drifted off its baked map AND is on its way out
        // publishes from `built_at` instead of withdrawing: withdrawing clears the slot's
        // `ready_mask` bit, and `TorchTable::pack` answers that by forcing the cross-fade weight
        // to 0 with no ramp — a hard shadow-off in one frame, which is the very pop the "fade,
        // not switch" law of this lane exists to remove. Frozen, the shadow dissolves over
        // `TORCH_FADE_RATE` from the last place it was correct; a third of a second later the
        // fixture is a stride away and the shadow is already gone, which reads as a shadow being
        // left behind rather than as a blink. A slot that is NOT evicting still withdraws — a
        // resident fixture mid-rebuild must never show shadows cast from a position it has left.
        // MODERN (lighting, step B): from where the cube WAS rendered (`built_at`), not the live
        // bits — the projection then addresses the map it was baked for, and a swaying lamp's
        // table stops changing every frame.
        let origin = if map_publishable(slot.built_at, slot.pos) {
            slot.built_at
        } else {
            slot.built_at.filter(|_| slot.evicting)
        };
        if origin.is_some() {
            published.caster_meshes[i] = slot.mesh.as_ref().map(Handle::id);
        }
        let at = origin.unwrap_or(slot.pos);
        published.positions[i] = at.extend(slot.w);
        // MODERN (lighting, step B): the link the packer follows from the light to this slot.
        published.fixtures[i] = Some(slot.fixture);
        // MODERN (lighting, step B2): the render world draws the static world's GPU meshes into
        // this cube: it needs the light's own body (to leave it out) and its caster radius.
        published.owners[i] = slot.owner;
        published.ranges[i] = if slot.moving_live {
            entity_gather_radius(slot.reach)
        } else {
            TORCH_RANGE
        };
        published.sizes[i] = slot.size;
    }
    // MONKEY (static torch cache): gather only around the dynamic subset, not every promoted
    // fixture. A single mesh serves those N maps and contains no rigid furniture already cached.
    //
    // MONKEY (torch lane perf): …and only within each of those fixtures' OWN reach, not within the
    // cube projection's flat 48 yd. The receivers' direct term is exactly zero past `reach`
    // (`interior_window`), so a caster admitted beyond it could only ever shadow fragments this
    // fixture does not light — it was pure cost. A candle's ~12 yd pool is a twentieth of the
    // volume the 48 yd radius swept, and this gather CPU-SKINS every part it admits.
    let dynamic_positions: Vec<GatherFixture> = lane
        .slots
        .iter()
        .take(MAX_TORCH_CASTERS)
        .filter(|s| dynamic & (1 << s.cache_slot) != 0)
        .map(|s| (s.cache_slot, s.pos, entity_gather_radius(s.reach), s.owner))
        .collect();
    // MONKEY (torch lane perf): and only at `interiorShadowEntityRate` Hz. The gather + the
    // `Mesh` mutation it feeds (a full vertex/index re-extraction, a GPU re-upload and an
    // `AssetChanged<Mesh3d>` fan-out through material specialisation) were paid EVERY frame
    // regardless of every count dial — the fixed charge that made `interiorShadowCasters 8` and
    // `interiorShadowDynamic 2` measure identically to the defaults. The mesh is RETAINED between
    // regathers and the six overlay passes still draw it every frame, so this ages the pose the
    // casters were skinned at; it never removes a shadow.
    if dynamic != 0 {
        let fresh = lane.entity_mesh.is_none();
        if fresh {
            lane.entity_mesh = Some(meshes.add(empty_shadow_mesh()));
        }
        // MONKEY (moving fixture): a live slot overrides the cadence. `interiorShadowEntityRate`
        // ages the POSE of the moving casters, which is invisible on a fixture that is standing
        // still (the shadow is in the right place either way, a frame's stride out of date at
        // worst). On a fixture that is itself walking it is not: the overlay is re-rendered from a
        // NEW position every frame, so a mesh gathered two frames ago puts the room's other bodies
        // in the wrong place relative to the light, which is the smear this change is about. The
        // rate is untouched for the settled case, which is every other slot in the room.
        let due = fresh
            || moving_mask != 0
            || entity_gather_due(
                video.interior_shadow_entity_rate,
                now - lane.entity_at,
                dynamic,
                lane.entity_mask,
            );
        if due {
            if let Some(mesh) = lane.entity_mesh.as_ref().and_then(|h| meshes.get_mut(h)) {
                let (mut positions, mut indices) = take_mesh_buffers(mesh);
                (lane.trace_parts, _) = collect_torch_entities(
                    &ents,
                    false,
                    &dynamic_positions,
                    &mut positions,
                    &mut indices,
                );
                restore_mesh_buffers(mesh, positions, indices);
            }
            lane.trace_gathers += 1;
            lane.entity_at = now;
            lane.entity_mask = dynamic;
        }
        published.entity_mesh = lane.entity_mesh.as_ref().map(Handle::id);
    }
    lane.trace_scans += lane_scans;
    lane.trace_reach = dynamic_positions
        .iter()
        .map(|(_, _, r, _)| *r)
        .fold(0.0, f32::max);
    *views = published;

    // `WOW_TORCH_TRACE=1` — once a second, what the lane published: fixture distances + whether a
    // caster mesh exists. The app-side half of the debug (the shader group-3 sample is the GPU half).
    if std::env::var_os("WOW_TORCH_TRACE").is_some() && now - *last_trace >= 1.0 {
        *last_trace = now;
        info!(
            "torch-trace: {}/{} slots of {} ({} candidates, caster {}, {} entity casters)",
            promoted.len(),
            want,
            MAX_TORCH_CASTERS,
            cands.len(),
            if lane.slots.iter().any(|s| s.mesh.is_some()) {
                "built"
            } else {
                "none"
            },
            lane.trace_parts,
        );
        // MONKEY (torch lane perf): the FIXED per-frame cost, in the two counters that bound
        // it. `gather parts N (rate R Hz, reach X yd)` is the CPU-skinned moving-caster set and
        // the cadence + union radius it was taken at; `fingerprint scans S` is how many full
        // resident-scene walks the census gate actually let through in the last second (a
        // still room should read 0, a streaming one a handful). Both are per SECOND, so they
        // are directly comparable to the frame rate beside them: `gathers` equal to the fps is
        // `interiorShadowEntityRate 0`, and `scans` equal to the fps is the old behaviour with
        // the gate defeated.
        info!(
            "torch-perf: gather parts {} (rate {} Hz, {} gathers/s, reach {:.0} yd), fingerprint scans {}/s",
            lane.trace_parts,
            video.interior_shadow_entity_rate,
            lane.trace_gathers,
            lane.trace_reach,
            lane.trace_scans,
        );
        lane.trace_gathers = 0;
        lane.trace_scans = 0;
        // MONKEY (torch caster selection): per SLOT, the three numbers the selection is made
        // of — which fixture, what it scores at the player, and how far its cross-fade has
        // ramped. A shadow that pops is a `w` that jumped; a shadow that should be there and
        // is not is a fixture missing from this list (then read `cands`, above).
        // MONKEY (torch caster reach): scientific scores expose the small distant tail;
        // distance is still from the player, and eligibility now extends to 4R + 3 yd.
        for (i, e, p, sc, w) in &promoted {
            // MONKEY (torch owner exclusion): `owner` + `own body` are the fix's own readout —
            // "who this fixture belongs to" and "how many retained items / entity parts its
            // LAST rebuild dropped as that owner's body". A fixture standing in its own black
            // square with `own body 0/0` is a missing owner tag; one with a plausible count and
            // a shadow still under it is a caster arriving by some third route.
            let slot = lane.slots.iter().find(|s| s.cache_slot == *i);
            let (_, part_excl) = slot.map_or((0, 0), |s| s.trace_excluded);
            // MONKEY (moving fixture): `moving` is this feature's readout — `live` is a slot
            // being re-rendered from scratch every frame, `dropped` one that is moving but past
            // TORCH_MOVING_MAX and fast-fading out, `settled` the ordinary cached path. An imp
            // whose shadow lags is a slot reading `settled` while it walks (then look at
            // `still_since` / the owner tag); a room whose static shadows freeze is two slots
            // stuck on `live`.
            info!(
                "  slot {i}: {e} at [{:.1},{:.1},{:.1}] d(player) {:.1} score {:.4e} w {:.2} owner {:?} moving {} own body {part_excl} parts (static: see torch-cache) (player <= 4R+3) static {} dynamic {} requested_live_rank {:?}",
                p.x,
                p.y,
                p.z,
                p.distance(anchor),
                sc,
                w,
                slot.and_then(|s| s.owner),
                match slot {
                    Some(s) if s.moving_live => "live",
                    Some(s) if s.fast_fade => "dropped",
                    _ => "settled",
                },
                if static_rebuilt & (1 << i) != 0 { "rebuilt (GPU pending)" } else { "cached/requested" },
                if dynamic & (1 << i) != 0 { "yes" } else { "no" },
                (dynamic & (1 << i) != 0).then(|| TorchShadowViews::live_rank(dynamic, *i)),
            );
        }
    }
}

// MONKEY (static torch cache): a rig can deform even while its root stands still. Cache only
// rigid non-creature parts; animated furniture follows the same nearest-N policy as characters.
fn static_part(part: &ModelPart, rigged: bool) -> bool {
    part.kind != ModelKind::Creature && !rigged && part.blend == ModelBlend::Opaque
}

/// MONKEY (torch lane perf): `fixtures` is `(slot, position, RADIUS, owner)` — each fixture carries
/// the radius it admits casters inside, instead of the whole gather sharing [`TORCH_RANGE`]. The
/// static (cached) caller passes `TORCH_RANGE`, so its admission WINDOW is the one it always was;
/// only the per-frame MOVING gather narrows, to `entity_gather_radius(reach)`.
///
/// MONKEY (torch owner exclusion): …and the owner, which drops the fixture's own body
/// ([`part_is_own_body`]). Returns `(admitted, excluded-as-own-body)` — the second is trace only.
fn collect_torch_entities(
    ents: &EntityCasters,
    want_static: bool,
    fixtures: &[GatherFixture],
    positions: &mut Vec<[f32; 3]>,
    indices: &mut Vec<u32>,
) -> (u32, u32) {
    let mut admitted = 0;
    let mut excluded = 0;
    for (entity, pick, part, global, rig_part, occluder, _, object, aabb) in &ents.parts {
        if !occluder.0 || static_part(part, rig_part.is_some()) != want_static {
            continue;
        }
        let solid = part.blend == ModelBlend::Opaque
            || (part.kind == ModelKind::Creature && part.blend == ModelBlend::AlphaTest);
        if !solid {
            continue;
        }
        let rig = rig_part.and_then(|r| ents.rigs.get(r.0).ok());
        let origin = global
            .map(GlobalTransform::translation)
            .or_else(|| rig.and_then(|r| ents.palettes.slot_origin(r.slot)));
        let Some(origin) = origin else { continue };
        if !within_any_reach(fixtures, origin) {
            continue;
        }
        // After the cheap window, before the expensive CPU skin: this is the lamp's own housing,
        // the brazier's own bowl, the lantern post the light hangs off.
        if part_is_own_body(ents, fixtures, entity, part.kind, object, global, aabb) {
            excluded += 1;
            continue;
        }
        let base = positions.len() as u32;
        if let Some(rig) = rig {
            let Some(palette) = ents.palettes.world_palette(rig.slot, rig.bones() as usize) else {
                continue;
            };
            for (v, p) in pick.0.positions.iter().enumerate() {
                let p = wow_to_bevy(*p);
                let (Some(joints), Some(weights)) = (pick.0.joints.get(v), pick.0.weights.get(v))
                else {
                    positions.push(
                        palette
                            .first()
                            .map(|m| m.transform_point3(p))
                            .unwrap_or(origin)
                            .to_array(),
                    );
                    continue;
                };
                let mut skinned = Vec3::ZERO;
                for lane in 0..4 {
                    if weights[lane] > 0.0 {
                        if let Some(m) = palette.get(joints[lane] as usize) {
                            skinned += m.transform_point3(p) * weights[lane];
                        }
                    }
                }
                positions.push(skinned.to_array());
            }
        } else if rig_part.is_none() {
            if let Some(global) = global {
                positions.extend(
                    pick.0
                        .positions
                        .iter()
                        .map(|p| global.transform_point(wow_to_bevy(*p)).to_array()),
                );
            }
        }
        let added = positions.len() as u32 - base;
        if added == 0 {
            continue;
        }
        for tri in pick.0.indices.as_chunks::<3>().0 {
            if tri.iter().all(|i| *i < added) {
                indices.extend(tri.iter().map(|i| base + *i));
            }
        }
        admitted += 1;
    }
    (admitted, excluded)
}

/// MONKEY (torch lane perf): the entity half of [`PartCensus`] — one branch-free mix per RIGID
/// OPAQUE model part (the exact set the fingerprint's own entity walk hashes), folded
/// order-independently so archetype reordering is invisible.
///
/// Deliberately much cheaper than the thing it guards: no `DefaultHasher` per part and no
/// `to_matrix()`, just the entity id, the geometry `Arc`'s identity, the affine's translation and
/// ONE basis column. Translation catches a moved prop, the basis column catches a rotated one (a
/// door on its hinge barely moves its origin), the `Arc` catches a geometry swap, and the id sum
/// catches an arrival or a despawn. What it cannot see — a part rotating exactly about the axis of
/// the column sampled — has no bearing on a shadow's silhouette to the precision this lane renders.
fn static_part_census(ents: &EntityCasters) -> u64 {
    let mut census = 0u64;
    for (entity, pick, part, global, rig, occluder, ..) in &ents.parts {
        if !occluder.0 || !static_part(part, rig.is_some()) {
            continue;
        }
        let Some(global) = global else { continue };
        let a = global.affine();
        let mut mix = entity.to_bits() ^ (std::sync::Arc::as_ptr(&pick.0) as usize as u64);
        for v in [
            a.translation.x,
            a.translation.y,
            a.translation.z,
            a.matrix3.x_axis.x,
            a.matrix3.x_axis.y,
            a.matrix3.x_axis.z,
        ] {
            mix = mix.rotate_left(11) ^ u64::from(v.to_bits());
        }
        census = census.wrapping_add(mix);
    }
    census
}

/// Tear down the caster mesh and clear the published views (the lane went off, or we left the world).
fn teardown(lane: &mut TorchLane, meshes: &mut Assets<Mesh>, views: &mut TorchShadowViews) {
    for slot in &mut lane.slots {
        if let Some(handle) = slot.mesh.take() {
            meshes.remove(handle.id());
        }
    }
    if let Some(handle) = lane.entity_mesh.take() {
        meshes.remove(handle.id());
    }
    // MONKEY (torch caster selection): the slot table goes with them — an incumbent kept across a
    // teardown would come back at full weight in a room it is no longer in.
    lane.slots.clear();
    // MONKEY (torch lane perf): the gather bookkeeping goes with them. A lane that comes back up in
    // a different room must regather on its first frame, not wait out a cadence tick against a
    // timestamp from before the teardown.
    lane.entity_at = 0.0;
    lane.entity_mask = 0;
    *views = TorchShadowViews::default();
}

// MONKEY (torch caster reach): regression boundaries and the unfloored distant ranking tail.
/// Take a caster mesh's own buffers so a rebuild reuses their allocations. The mesh is left
/// attribute-less until [`restore_mesh_buffers`] puts them back.
fn take_mesh_buffers(mesh: &mut Mesh) -> (Vec<[f32; 3]>, Vec<u32>) {
    let mut positions = match renderer_feeder::RendererFeeder::mesh_remove_attribute(
        &mut *mesh,
        Mesh::ATTRIBUTE_POSITION,
    ) {
        Some(bevy::mesh::VertexAttributeValues::Float32x3(values)) => values,
        _ => Vec::new(),
    };
    let mut indices = match renderer_feeder::RendererFeeder::mesh_remove_indices(&mut *mesh) {
        Some(Indices::U32(values)) => values,
        _ => Vec::new(),
    };
    positions.clear();
    indices.clear();
    (positions, indices)
}

fn restore_mesh_buffers(mesh: &mut Mesh, positions: Vec<[f32; 3]>, indices: Vec<u32>) {
    renderer_feeder::RendererFeeder::mesh_insert_attribute(
        &mut *mesh,
        Mesh::ATTRIBUTE_POSITION,
        positions,
    );
    renderer_feeder::RendererFeeder::mesh_insert_indices(&mut *mesh, Indices::U32(indices));
}

fn empty_shadow_mesh() -> Mesh {
    let mut mesh = renderer_feeder::RendererFeeder::mesh_new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    renderer_feeder::RendererFeeder::mesh_insert_attribute(
        &mut mesh,
        Mesh::ATTRIBUTE_POSITION,
        Vec::<[f32; 3]>::new(),
    );
    renderer_feeder::RendererFeeder::mesh_insert_indices(&mut mesh, Indices::U32(Vec::new()));
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    // MODERN (lighting, step B): the ranking key is the receivers' own law — linear in the light,
    // inverse square past the 0.5 yd core, finite at the light, zero at the eligibility edge.
    #[test]
    fn light_scores_follow_the_receivers_law() {
        let r = 10.0;
        assert!((light_score(1.0, 0.0, r) - POINT_GAIN / 0.25).abs() < 1e-3);
        let (a, b) = (light_score(1.0, 2.0, r), light_score(1.0, 4.0, r));
        assert!(a > b && b > 0.0);
        assert!(
            (a / b - (16.25 / 4.25)).abs() < 0.05,
            "inverse square: {}",
            a / b
        );
        assert!((light_score(3.0, 2.0, r) - 3.0 * a).abs() < 1e-4);
        assert_eq!(light_score(1.0, 4.0 * r + 3.0, r), 0.0);
        assert_eq!(light_score(-1.0, 2.0, r), 0.0);
    }

    #[test]
    fn eligibility_covers_four_reaches_with_slack() {
        for r in [7.0, 15.0, 48.0] {
            assert!(fixture_eligible(3.5 * r, r));
            assert!(fixture_eligible(4.0 * r + 3.0, r));
            assert!(!fixture_eligible(4.2 * r + 3.0, r));
        }
        assert!(!fixture_eligible(32.0, 7.0));
        assert!(!fixture_eligible(f32::NAN, 48.0));
    }

    // MONKEY (live bank rank): sparse slots, tie stability and both ends of the live budget.
    #[test]
    fn dynamic_subset_is_nearest_and_deterministic() {
        let fixtures = [
            (15, Vec3::X),
            (8, -Vec3::X),
            (2, Vec3::X * 20.0),
            (4, Vec3::ZERO),
        ];
        assert_eq!(dynamic_set(&fixtures, Vec3::ZERO, 2), (1 << 4) | (1 << 8));
        assert_eq!(dynamic_set(&fixtures, Vec3::X * 20.0, 1), 1 << 2);
        assert_eq!(dynamic_set(&fixtures, Vec3::ZERO, 0), 1 << 4);
        assert_eq!(dynamic_set(&fixtures, Vec3::ZERO, 16).count_ones(), 4);
        let all: Vec<_> = (0..MAX_TORCH_CASTERS)
            .map(|i| (i, Vec3::X * i as f32))
            .collect();
        assert_eq!(dynamic_set(&all, Vec3::ZERO, 16), 0xff);
        assert_eq!(dynamic_set(&[], Vec3::ZERO, 1), 0);
    }

    // MONKEY (static torch cache): a never-built slot publishes nothing; a merely STALE map keeps
    // being published (its shadow must not blink off while the rebuild cursor reaches it); a map
    // whose fixture has MOVED is withdrawn, because the projections no longer address it.
    #[test]
    fn a_cached_map_survives_staleness_but_not_fixture_drift() {
        assert!(!map_publishable(None, Vec3::ZERO));
        assert!(map_publishable(Some(Vec3::ZERO), Vec3::ZERO));
        assert!(map_publishable(Some(Vec3::ZERO), Vec3::X * 0.09));
        assert!(!map_publishable(Some(Vec3::ZERO), Vec3::X * 0.2));
        assert!(!map_publishable(Some(Vec3::ZERO), Vec3::splat(10.0)));
    }

    // MONKEY (torch lane perf): the moving-caster gather is sized off each fixture's OWN reach.
    // The margin covers the part's extent (the test is on its ORIGIN), the clamp keeps the radius
    // inside the cube projection that has to record it, and a degenerate reach can only ever widen
    // the window — losing a caster must never be the failure direction here.
    #[test]
    fn the_entity_gather_radius_is_the_fixtures_own_reach() {
        assert_eq!(entity_gather_radius(12.0), 12.0 + TORCH_ENTITY_REACH_MARGIN);
        assert!(
            entity_gather_radius(12.0) < TORCH_RANGE,
            "a candle sweeps far less than 48 yd"
        );
        assert_eq!(
            entity_gather_radius(TORCH_RANGE),
            TORCH_RANGE,
            "clamped to the cube range"
        );
        assert_eq!(entity_gather_radius(1e9), TORCH_RANGE);
        assert_eq!(entity_gather_radius(0.0), TORCH_ENTITY_REACH_MARGIN);
        assert_eq!(entity_gather_radius(-5.0), TORCH_ENTITY_REACH_MARGIN);
        assert_eq!(
            entity_gather_radius(f32::NAN),
            TORCH_RANGE,
            "never a silent zero radius"
        );
    }

    // …and the gather admits the UNION of those radii, not one shared radius: a tight candle and a
    // wide hearth in the same dynamic set each keep their own window, and a part inside either is
    // in. The reach that matters is the fixture's, so a body 20 yd from the candle and 20 yd from
    // the hearth is a caster for the hearth alone.
    #[test]
    fn the_gather_admits_the_union_of_the_fixture_reaches() {
        let candle = entity_gather_radius(8.0);
        let hearth = entity_gather_radius(30.0);
        let set = [
            (0usize, Vec3::ZERO, candle, None),
            (1usize, Vec3::X * 60.0, hearth, None),
        ];
        assert!(within_any_reach(&set, Vec3::X * 5.0), "inside the candle");
        assert!(
            within_any_reach(&set, Vec3::X * 40.0),
            "inside the hearth, not the candle"
        );
        assert!(
            !within_any_reach(&set, Vec3::X * 20.0),
            "between the two, lit by neither"
        );
        assert!(
            !within_any_reach(&[], Vec3::ZERO),
            "an empty dynamic set admits nothing"
        );
        // The margin is what keeps a body whose ORIGIN sits just outside the pool casting.
        assert!(within_any_reach(&set, Vec3::X * (8.0 + 1.0)));
    }

    // MONKEY (torch lane perf): the regather cadence. `0` is the every-frame escape hatch, a
    // changed dynamic set always overrides the clock (the mesh is only valid for the fixtures it
    // was gathered around), and the tolerance stops a 30 Hz cadence from beating against a 60 fps
    // frame into an alternating 1/3-frame stutter.
    // MONKEY (moving fixture): a slot for the motion tests — everything but the four fields the
    // verdict reads is inert.
    fn moving_slot(
        owner: Option<LightOwner>,
        built_at: Vec3,
        pos: Vec3,
        still_since: f64,
    ) -> TorchSlot {
        TorchSlot {
            cache_slot: 0,
            mesh: None,
            geometry_key: None,
            key_parts: [0; 2],
            built_at: Some(built_at),
            fixture: Entity::PLACEHOLDER,
            pos,
            score: 1.0,
            reach: 10.0,
            checked: None,
            owner,
            trace_excluded: (0, 0),
            last_pos: pos,
            still_since,
            moving_live: false,
            fast_fade: false,
            w: 1.0,
            evicting: false,
            size: 0,
        }
    }

    // MONKEY (moving fixture): WHO may be re-rendered every frame, and for HOW LONG after it stops.
    #[test]
    fn a_fixture_is_moving_only_while_it_is_actually_moving() {
        let pet = Some(LightOwner::Instance(Entity::PLACEHOLDER));
        let wall = Some(LightOwner::Placement {
            kind: ModelKind::Wmo,
            id: 7,
            label: 0,
        });
        let now = 100.0;
        // A pet's flame that moved this frame: live.
        assert!(moving_slot(pet, Vec3::ZERO, Vec3::ZERO, now).moving(now));
        // …still live a moment later (a walk cycle pauses; the map must not thrash back and forth).
        assert!(moving_slot(pet, Vec3::ZERO, Vec3::ZERO, now - 0.5).moving(now));
        // …and settled once it has held still past the threshold — back on the cached path.
        assert!(!moving_slot(pet, Vec3::ZERO, Vec3::ZERO, now - 1.0).moving(now));
        // A placed brazier that has never moved is never live, however recently it was promoted.
        assert!(!moving_slot(wall, Vec3::ZERO, Vec3::ZERO, now).moving(now));
        // …unless it has physically drifted off its own baked map, which IS proof of motion:
        // exactly TORCH_STALE_DRIFT_SQ (0.1 yd) worth, the same threshold `map_publishable` uses.
        assert!(!moving_slot(wall, Vec3::ZERO, Vec3::X * 0.09, now).moving(now));
        assert!(moving_slot(wall, Vec3::ZERO, Vec3::X * 0.2, now).moving(now));
        // A slot with no map yet is NEW, not drifted — it belongs to the promotion path.
        let mut fresh = moving_slot(wall, Vec3::ZERO, Vec3::splat(50.0), now);
        fresh.built_at = None;
        assert!(!fresh.drifted());
        assert!(!fresh.moving(now));
    }

    // MONKEY (moving fixture): the budget is by contribution, capped, and deterministic.
    #[test]
    fn the_moving_budget_keeps_the_best_two_and_drops_the_rest() {
        assert_eq!(moving_budget(vec![]), (vec![], vec![]));
        assert_eq!(moving_budget(vec![(3, 0.5)]), (vec![3], vec![]));
        let (live, dropped) = moving_budget(vec![(0, 0.1), (1, 9.0), (2, 4.0), (3, 0.2)]);
        assert_eq!(live, vec![1, 2]);
        assert_eq!(dropped, vec![3, 0]);
        // Equal scores resolve by slot order, both ways round, so the set cannot alternate.
        let tied = vec![(5, 1.0), (2, 1.0), (9, 1.0)];
        assert_eq!(moving_budget(tied.clone()).0, vec![2, 5]);
        assert_eq!(
            moving_budget(tied.into_iter().rev().collect()).0,
            vec![2, 5]
        );
        assert_eq!(TORCH_MOVING_MAX, 2, "the cap the render plan budgets for");
    }

    #[test]
    fn the_entity_gather_cadence_is_a_rate_not_a_gate() {
        assert!(entity_gather_due(0, 0.0, 1, 1), "rate 0 = every frame");
        assert!(
            !entity_gather_due(30, 0.0, 1, 1),
            "same set, no time passed"
        );
        assert!(!entity_gather_due(30, 0.02, 1, 1), "still inside 1/30 s");
        assert!(
            entity_gather_due(30, 1.0 / 30.0, 1, 1),
            "exactly on the tick"
        );
        assert!(
            entity_gather_due(30, 1.0 / 60.0 * 2.0, 1, 1),
            "two 60 fps frames make the tick"
        );
        assert!(
            entity_gather_due(30, 0.0, 0b11, 0b01),
            "a changed dynamic set overrides the clock"
        );
        assert!(entity_gather_due(15, 0.07, 1, 1));
        assert!(!entity_gather_due(15, 0.05, 1, 1));
        // A rate at or above the frame rate is "every frame" without being a special case.
        assert!(entity_gather_due(240, 1.0 / 46.0, 1, 1));
    }

    #[test]
    fn distant_scores_stay_positive_and_ordered() {
        let r = 10.0;
        let near = light_score(1.0, r, r);
        let far = light_score(1.0, 3.0 * r, r);
        let farther = light_score(1.0, 3.5 * r, r);
        let slack = light_score(1.0, 4.0 * r + 2.0, r);
        assert!(near > far && far > farther && farther > slack && slack > 0.0);
        assert!(far < near * 0.2);
        assert_eq!(light_score(0.0, 3.0 * r, r), 0.0);
        assert_eq!(light_score(1.0, 4.0 * r + 3.0, r), 0.0);
        assert!(light_score(2.0, 3.0 * r, r) > far);
    }

    // MODERN (lighting, step B2): a near light gets the biggest faces, a far one small ones, a
    // small move keeps the size, and a crowd is fitted into the atlas without losing anyone.
    #[test]
    fn face_sizes_follow_the_screen_and_fit_the_atlas() {
        let screen = ScreenFit {
            height: 1080.0,
            tan_half_fov: 1.0,
        };
        let slot = |i: usize, pos: Vec3, score: f32| {
            let mut s = moving_slot(None, pos, pos, 0.0);
            s.cache_slot = i;
            s.score = score;
            s
        };
        let mut slots = vec![slot(0, Vec3::new(5.0, 0.0, 0.0), 1.0)];
        slots[0].reach = 10.0;
        fit_sizes(&mut slots, Vec3::ZERO, &screen);
        assert_eq!(slots[0].size, 1024, "inside its pool");
        slots[0].pos = Vec3::new(200.0, 0.0, 0.0);
        fit_sizes(&mut slots, Vec3::ZERO, &screen);
        assert_eq!(slots[0].size, 64, "190 yd away: 57 px");
        // 57 px -> 64; at 70 px it keeps 64 (inside 0.6..2.4 of it).
        slots[0].pos = Vec3::new(10.0 + 10.0 * 1080.0 / 70.0, 0.0, 0.0);
        fit_sizes(&mut slots, Vec3::ZERO, &screen);
        assert_eq!(slots[0].size, 64);
        // 128 lights all inside their pools: everyone keeps at least the minimum.
        let mut crowd: Vec<TorchSlot> = (0..128)
            .map(|i| {
                let mut s = slot(i, Vec3::ZERO, i as f32);
                s.reach = 10.0;
                s
            })
            .collect();
        fit_sizes(&mut crowd, Vec3::ZERO, &screen);
        let used: u64 = crowd.iter().map(|s| 6 * u64::from(s.size).pow(2)).sum();
        assert!(used <= ATLAS_BUDGET_TEXELS, "{used}");
        assert!(crowd.iter().all(|s| s.size >= FACE_MIN));
        let best = crowd
            .iter()
            .max_by(|a, b| a.score.total_cmp(&b.score))
            .unwrap();
        assert_eq!(best.size, 1024, "the strongest light is fitted first");
    }
}

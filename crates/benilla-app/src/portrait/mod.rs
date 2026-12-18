//! Unit-frame portraits and the full-body model panes, baked off-screen.
//!
//! The 1.12 client renders a unit's model once into a 64² texture, frozen until the model
//! changes, and stamps a round stencil into it (`0x524f60`). A booth here bakes the same still and
//! the UI cuts the circle at draw time. The body panes run the same pipeline, square at 512²,
//! framed through the model's `<PlayerModel>` camera ([`framing::body_frame`]) and spun to a yaw.
//!
//! A booth mirrors the unit's live dressed look ([`PortraitPart`]), so a gear change re-bakes;
//! until the model loads the slot shows a 2D stand-in, where the reference leaves it blank
//! (`0x519fcc`) and loads a stand-in only for a unit it holds no object for (`0x525ba0`).
//! Framing is the model's
//! authored portrait camera, the one `cameraLookup[0]` selects (`0x713540`), through the
//! diagonal-FOV projection ([`WowPortraitProjection`]); a camera-less model falls back to
//! [`frame`]. The bake is a fresh instance frozen at Stand (`0x707400`, `0x7121a0`).
//!
//! Deviation: the round portraits bake at 256², not 64², because the 64² still is a resolution
//! limit, not a look; and under a fixed studio light, not the ambient state, because that neutral
//! light is the chosen portrait look (`light::BoothLight`).
//!
//! The frozen Stand phase is t=0; the reference's sampling clock is untraced.
//!
//! `WOW_PORTRAIT_TEST=<Model\Path.mdx>` (with `WOW_PORTRAIT_TEST_SKIN=<blp>`) bakes that model into
//! every slot without a server.

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::RenderLayers;
use bevy::camera::visibility::Visibility;
use bevy::camera::Camera;
use bevy::camera::ClearColorConfig;
use bevy::camera::PerspectiveProjection;
use bevy::camera::Projection;
use bevy::camera::RenderTarget;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::ecs::system::SystemParam;
use bevy::image::Image;
use bevy::mesh::Mesh;
use bevy::prelude::Camera3d;
use bevy::prelude::*;
use bevy::render::render_resource::Extent3d;
use bevy::render::render_resource::TextureDimension;
use bevy::render::render_resource::TextureFormat;
use bevy::render::render_resource::TextureUsages;
use bevy::render::view::Msaa;

use crate::entities::Creatures;
use crate::net::{NetEntity, SelfPlayer};
use crate::target::Selection;
use benilla_assets::materials::WowModelMaterial;

mod framing;
pub(crate) use framing::{
    attachment_point, glue_box_aspect, glue_canvas_bars, head_anchor, pane_projection,
    PortraitAnchors, WowPortraitProjection,
};
use framing::{body_frame, frame, PORTRAIT_FOV};
mod booth;
/// Translucency twins, one type for the preview and booth halves of a batch so they agree.
pub(crate) use booth::BoothTwins;
use booth::{
    clear_booth_rig, spawn_booth_effects, spawn_booth_model, spawn_booth_own_emitters,
    BoothBillboardSpec, BoothEffects, BoothInstance, BoothMotion, BoothPart, BoothRider,
};
mod dressup;
pub(crate) use dressup::{DressUpBake, DressUpBakes, DressUpLook, DressUpPreview};
mod glue_booth;
pub(crate) use glue_booth::{
    CreateLook, GhostKit, GlueLook, GluePetBake, GluePreview, GluePreviewBake, GlueScene, PetLook,
    PreviewBillboard, PreviewEffects, PreviewPart, PreviewRider, SelectLook, GLUE_SLOT,
};
mod light;
pub(crate) use light::{material_variant, VariantFog};
use light::{model_pane_light, studio_light, BoothLight};
pub(crate) mod test_bake;

/// The round portrait slots, each with its own layer and camera. `"npc"` is an interaction
/// window's NPC ([`crate::ui_session::InteractNpc`]); `"targettarget"` resolves only while drawn.
const SLOTS: [&str; 9] = [
    "player",
    "target",
    "targettarget",
    "pet",
    "npc",
    "party1",
    "party2",
    "party3",
    "party4",
];
/// The character window's full-body pane: the dressed player, sampled square.
const PAPERDOLL_SLOT: &str = "paperdoll";
/// The inspect window's full-body pane: the paper doll's bake pointed at another player.
const INSPECT_SLOT: &str = "inspect";
/// The pet paper doll's full-body pane, a booth of its own because the `"pet"` slot is a 256²
/// bust with no yaw.
const PETDOLL_SLOT: &str = "petdoll";
/// The stable window's pane (`0x4cb870`), whose subject may be a stabled pet with no world object
/// ([`StableBooth`]).
const STABLE_SLOT: &str = "stable";

/// Which booth a `<Model>`/`<PlayerModel>` pane samples, keyed by the pane's global name from the
/// stock file (`PaperDollFrame.xml`, `TabardFrame.xml`, `PetPaperDollFrame.xml`,
/// `InspectPaperDollFrame.xml`, `PetStable.xml`, `DressUpFrame.xml`,
/// `Blizzard_AuctionDressUp.xml`). Each of these has a window feeding it a subject and a yaw; a
/// pane outside the table asks for its unit through `SetUnit` alone and takes a pooled dynamic
/// booth instead ([`UnitPaneBooths`]).
const MODEL_PANE_BOOTHS: [(&str, &str); 7] = [
    ("CharacterModelFrame", PAPERDOLL_SLOT),
    // The tabard designer's pane: the paper doll's bake, wearing the design under preview.
    ("TabardModel", PAPERDOLL_SLOT),
    ("PetModelFrame", PETDOLL_SLOT),
    ("InspectModelFrame", INSPECT_SLOT),
    ("PetStableModel", STABLE_SLOT),
    ("DressUpModel", dressup::DRESSUP_SLOT),
    // Deviation: the auction house's dressing room shares the one dressing-room booth, because the
    // app's `TryOn`/`Dress` intents are not per-widget; the reference's two widgets each clone
    // their own model.
    ("AuctionDressUpModel", dressup::DRESSUP_SLOT),
];

/// The booth a named model pane samples, or `None` for a pane no window has claimed.
pub(crate) fn model_pane_booth(name: &str) -> Option<&'static str> {
    MODEL_PANE_BOOTHS
        .iter()
        .find(|(pane, _)| *pane == name)
        .map(|(_, slot)| *slot)
}

/// World is layer 0, the UI pass layer 1; each portrait slot gets its own layer from here up.
const PORTRAIT_LAYER_BASE: usize = 2;
/// The paper-doll booth's layer, the first past the portrait slots.
const PAPERDOLL_LAYER: usize = PORTRAIT_LAYER_BASE + SLOTS.len();
const INSPECT_LAYER: usize = PAPERDOLL_LAYER + 1;
const PETDOLL_LAYER: usize = INSPECT_LAYER + 1;
const STABLE_LAYER: usize = PETDOLL_LAYER + 1;
/// The glue booth's layer. Every booth layer is computed in this one ladder: two cameras on one
/// layer collide silently, in rendering and in the emitter-to-camera match (`particles::sim` takes
/// the first camera whose layers intersect).
pub(super) const GLUE_LAYER: usize = STABLE_LAYER + 1;
/// The dressing room's layer.
pub(super) const DRESSUP_LAYER: usize = GLUE_LAYER + 1;
/// The warm pass's twin booth layer; only the warm menagerie rides it, only while the pass runs
/// ([`spawn_warm_booth`]).
pub(crate) const WARM_BOOTH_LAYER: usize = DRESSUP_LAYER + 1;
/// The warm pass's orthographic twin camera layer: bevy_pbr keys pipelines on the projection
/// class, and the tile atlas camera is a third class.
pub(crate) const WARM_ORTHO_LAYER: usize = WARM_BOOTH_LAYER + 1;
/// The minimap interior composite's layer: not a booth, but an offscreen camera on the ladder.
pub(crate) const MINIMAP_COMPOSITE_LAYER: usize = WARM_ORTHO_LAYER + 1;
/// The UI model tiles' layer (`crate::ui_models`): every `<Model>` widget's M2 renders into one
/// atlas through one camera on it.
pub(crate) const UI_MODELS_LAYER: usize = MINIMAP_COMPOSITE_LAYER + 1;
/// The pipe_warm warm mirror's layer, next past the UI model tiles'.
pub(crate) const WARM_MIRROR_LAYER: usize = UI_MODELS_LAYER + 1;
/// The first perspective model pane layer: a `<Model>` framed by its own camera needs a camera,
/// and so a layer, of its own.
pub(crate) const UI_MODEL_CAM_LAYER_BASE: usize = UI_MODELS_LAYER + 1;
/// How many perspective model panes draw at once; a ninth draws nothing.
pub(crate) const UI_MODEL_CAM_LAYERS: usize = 8;
/// The first dynamic unit-pane booth layer ([`UnitPaneBooths`]). The block tops the ladder so it
/// can widen, and it starts **past the liquid render layers**: the water claims 30 and 31 (see
/// `benilla_world::liquid::hooks`), and a booth sharing one would draw lakes into a portrait and
/// take the water out of the mirror's exclusion at the same time. The assert below is the whole
/// reason this ladder is written as constants.
const UNIT_PANE_LAYER_BASE: usize = benilla_world::liquid::WATER_RENDER_LAYER + 1;

// A booth camera's layer is its identity, for rendering and for the emitter-to-camera match.
const _: () = assert!(
    PAPERDOLL_LAYER != INSPECT_LAYER
        && INSPECT_LAYER != PETDOLL_LAYER
        && PETDOLL_LAYER != STABLE_LAYER
        && STABLE_LAYER != GLUE_LAYER
        && PAPERDOLL_LAYER != STABLE_LAYER
        && INSPECT_LAYER != STABLE_LAYER
        && PETDOLL_LAYER != GLUE_LAYER
        && PAPERDOLL_LAYER != PETDOLL_LAYER
        && PAPERDOLL_LAYER != GLUE_LAYER
        && INSPECT_LAYER != GLUE_LAYER
        && DRESSUP_LAYER > GLUE_LAYER
        && WARM_BOOTH_LAYER > DRESSUP_LAYER
        && WARM_ORTHO_LAYER > WARM_BOOTH_LAYER
        && MINIMAP_COMPOSITE_LAYER > WARM_ORTHO_LAYER
        && UI_MODELS_LAYER > MINIMAP_COMPOSITE_LAYER
        && UI_MODEL_CAM_LAYER_BASE > UI_MODELS_LAYER
        && UNIT_PANE_LAYER_BASE >= UI_MODEL_CAM_LAYER_BASE + UI_MODEL_CAM_LAYERS,
    "booth render layers must be distinct — see GLUE_LAYER"
);
// `RenderLayers` grows past 64, but a camera whose layers spill into a second word pays a wider
// intersect on every view; the whole ladder is meant to stay in the first.
const _: () = assert!(
    UNIT_PANE_LAYER_BASE + UNIT_PANE_SLOTS.len() < 64,
    "the booth layer ladder must fit one RenderLayers word"
);
const _: () = assert!(
    PAPERDOLL_LAYER > PORTRAIT_LAYER_BASE + SLOTS.len() - 1,
    "booth layers must not overlap the per-slot portrait layers"
);
// The liquid render layers sit between this ladder's fixed block and the growing pane block, and
// must stay there: a booth on water's layer would draw lakes into a portrait and take water out of
// the mirror's exclusion, and the world camera would draw the booth.
const _: () = assert!(
    UI_MODEL_CAM_LAYER_BASE + UI_MODEL_CAM_LAYERS - 1
        < benilla_world::liquid::UNMIRRORED_RENDER_LAYER
        && benilla_world::liquid::UNMIRRORED_RENDER_LAYER
            < benilla_world::liquid::WATER_RENDER_LAYER
        && UNIT_PANE_LAYER_BASE > benilla_world::liquid::WATER_RENDER_LAYER,
    "the booth ladder must stay clear of the liquid render layers"
);
/// The round portraits' bake size, square (the reference bakes 64²); `ui_quad.wgsl`'s `circular`
/// cuts the circle at draw time.
const PORTRAIT_SIZE: u32 = 256;
/// The body panes' bake size: covers the ~233×224-point pane at 2× hidpi.
const PAPERDOLL_SIZE: u32 = 512;
/// Stamped by the attach path on every unit-model part child: the part's skinned and static
/// bind-pose mesh twins and its steady exterior material, which a booth mirrors.
#[derive(Component)]
pub(crate) struct PortraitPart {
    pub(crate) static_mesh: Handle<Mesh>,
    /// `None` for a WMO-display part, which never skins; the booth draws the static twin.
    pub(crate) skinned_mesh: Option<Handle<Mesh>>,
    pub(crate) material: Handle<WowModelMaterial>,
}

/// Stamped on every bone-rider mesh child (helm, shoulder, held item). A booth seats it under its
/// own skeleton's joint, as the reference resets the attach sockets (`0x47a230`).
#[derive(Component)]
pub(crate) struct PortraitRider {
    pub(crate) static_mesh: Handle<Mesh>,
    pub(crate) material: Handle<WowModelMaterial>,
    /// The body-skeleton bone the rider's joint entity belongs to.
    pub(crate) bone: u16,
    /// The attach point's Bevy-space offset under that bone ([`crate::entities::BoneAttach`]).
    pub(crate) offset: Vec3,
    /// The M2 attachment id the rider hangs from, for [`attach_reset`]; `None` for the host
    /// model's own geometry, which sits in no attachment node.
    pub(crate) attach: Option<u16>,
}

/// Stamped on an anchor child for each camera-facing batch a unit wears (the eye-glow, an item's
/// gem or halo, an item glow), so a booth can rebuild it: the world card is root-spawned.
#[derive(Component)]
pub(crate) struct PortraitBillboard {
    pub(crate) mesh: Handle<Mesh>,
    pub(crate) material: Handle<WowModelMaterial>,
    /// The body bone whose booth joint the card seats on: the eye bone, or the item's attach bone.
    pub(crate) bone: u16,
    pub(crate) seat: PortraitSeat,
    pub(crate) kind: formats::BillboardKind,
    /// The M2 attachment id, for [`attach_reset`]; `None` for the host model's own batch (the
    /// eye-glow), which the reset's attachment walk never reaches.
    pub(crate) attach: Option<u16>,
}

/// Whose model a mirrored camera-facing batch belongs to, which decides its pivot and whether a
/// mounted unit's booth keeps it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum PortraitSeat {
    /// A batch of the rigged host model (the eye-glow): its joint frame already bakes the pivot,
    /// and a mount's own card prunes with the mount.
    Body,
    /// A batch of a rig-less rider (an item, an item glow), at the attach point plus its own
    /// pivot. Kept whatever the mount state: mounted, the character's joints re-root inside the
    /// mount.
    Rider(Vec3),
}

impl PortraitSeat {
    /// The offset a booth seats this batch at under its bone's joint.
    pub(crate) fn offset(self) -> Vec3 {
        match self {
            PortraitSeat::Body => Vec3::ZERO,
            PortraitSeat::Rider(at) => at,
        }
    }
}

/// Stamped on an effect-bearing model riding a unit (an item's emitters, a weapon's `ItemVisuals`
/// glow), carrying the emitter records for a body booth to spawn its own copies.
#[derive(Component)]
pub(crate) struct PortraitEffects {
    /// The body bone whose booth joint the effect model's host seats on.
    pub(crate) bone: u16,
    /// The M2 attachment id, for [`attach_reset`]; always `Some`, as every publisher is an item.
    pub(crate) attach: Option<u16>,
    /// The host's offset in the bone's joint frame: the attach point, plus the glow slot's offset.
    pub(crate) offset: Vec3,
    pub(crate) emitters: Vec<benilla_assets::ModelEmitter>,
}

/// A bodiless subject built from the display cache only to be mirrored: how a body booth draws a
/// stabled pet, which has no world object. Carries the display id a unit reads off its wire record.
#[derive(Component)]
pub(crate) struct PortraitStandIn(pub(crate) u32);

/// What a portrait slot shows: the booth's bake, or a 2D stand-in file, for a unit with no object
/// (`0x525ba0`) and while a unit's model streams in (the reference shows blank then, `0x519fcc`).
#[derive(Clone, PartialEq)]
pub(crate) enum PortraitSource {
    /// The slot's off-screen render target (the model bake).
    Live(Handle<Image>),
    /// A flat portrait BLP (`Interface\CharacterFrame\TemporaryPortrait-…`), resolved by the UI
    /// extract through the standard sprite path.
    File(String),
}

/// The GUID-keyed bake cache (`0xc0ce7c`): `SetPortraitTexture` on a player the client does not
/// hold binds the cached bake on a hit (`0x525c36` → `0x770300`) and loads the stand-in only on a
/// miss, so a party member who walks out of range keeps their face. A booth losing its member
/// hands its target in here ([`sync_portraits`]).
///
/// Deviation: only the four party slots hand over, capped at [`Self::CAP`], instead of every
/// portrait until `ClientDestroyGame` (`0x401ee0`), because a general cache would pay a texture
/// per unit ever seen.
#[derive(Resource, Default)]
pub(crate) struct PortraitBakes {
    faces: HashMap<u64, Handle<Image>>,
    order: Vec<u64>,
}

impl PortraitBakes {
    /// A full party, plus slack for a churning roster.
    const CAP: usize = 8;

    /// The bake standing for `guid`: the probe `0x525ba0` makes before the stand-in.
    fn get(&self, guid: u64) -> Option<Handle<Image>> {
        self.faces.get(&guid).cloned()
    }

    /// Take a booth's target as `guid`'s face. A re-bake replaces in place, as the reference
    /// re-stores the handle at `+0x24`; only a new guid can evict.
    fn store(&mut self, guid: u64, face: Handle<Image>) {
        if self.faces.insert(guid, face).is_none() {
            self.order.push(guid);
            if self.order.len() > Self::CAP {
                let oldest = self.order.remove(0);
                self.faces.remove(&oldest);
            }
        }
    }
}

/// Unit token to what its portrait region shows: the booth writes it, and the UI extract
/// ([`crate::ui_script`]) reads it for a `SetPortraitTexture`-bound region.
#[derive(Resource, Default)]
pub(crate) struct PortraitImages(pub(crate) HashMap<String, PortraitSource>);

/// The paper-doll pane's yaw in radians, `Model:SetRotation`'s convention (rotate-left decrements;
/// `0.61` is `Model_OnLoad`'s default, `UIParent.lua:1422`). The booth re-poses only on a change.
#[derive(Resource)]
pub(crate) struct PaperDollBooth {
    pub(crate) yaw: f32,
}

impl Default for PaperDollBooth {
    fn default() -> Self {
        Self { yaw: 0.61 }
    }
}

/// The inspect pane's yaw and unit ([`crate::ui_inspect`]'s resolve); `None` empties the booth.
#[derive(Resource)]
pub(crate) struct InspectBooth {
    pub(crate) yaw: f32,
    pub(crate) unit: Option<Entity>,
}

impl Default for InspectBooth {
    fn default() -> Self {
        Self {
            yaw: 0.61,
            unit: None,
        }
    }
}

/// The pet paper doll's yaw and unit ([`crate::ui_pet_doll`]'s resolve); `None` empties the booth.
#[derive(Resource)]
pub(crate) struct PetDollBooth {
    pub(crate) yaw: f32,
    pub(crate) unit: Option<Entity>,
}

impl Default for PetDollBooth {
    fn default() -> Self {
        Self {
            yaw: 0.61,
            unit: None,
        }
    }
}

/// The stable pane's input. `SetPetStablePaperdoll` resolves the summoned pet by GUID (`unit`,
/// when out and streamed) and any other through the creature cache (`display_id`; a dismissed pet
/// falls to `0xb72060`, the summoned record's entry). Both `None` empties the booth. No size ramp:
/// `0x4cb870` and `0x505cb0` write no scale, and `0x505a70` applies only the texture variation
/// (`0x4797b0`).
#[derive(Resource)]
pub(crate) struct StableBooth {
    pub(crate) yaw: f32,
    pub(crate) unit: Option<Entity>,
    pub(crate) display_id: Option<u32>,
}

impl Default for StableBooth {
    fn default() -> Self {
        Self {
            // `Model_OnLoad`'s default facing (`UIParent.lua:1422`).
            yaw: 0.61,
            unit: None,
            display_id: None,
        }
    }
}

/// What a booth has baked; any change to the unit's dressed look re-bakes.
#[derive(PartialEq)]
struct LookKey {
    draws: Vec<(AssetId<Mesh>, AssetId<WowModelMaterial>)>,
    /// Per mirrored effect: bone, offset bits, emitter count. An item glow lands after its meshes.
    effects: Vec<(u16, [u32; 3], usize)>,
}

impl LookKey {
    /// The key for one mirrored dressed look, in the order [`DressedLook::collect`] returns it.
    fn build(
        parts: &[&PortraitPart],
        riders: &[&PortraitRider],
        billboards: &[&PortraitBillboard],
        effects: &[&PortraitEffects],
    ) -> Self {
        LookKey {
            draws: parts
                .iter()
                .map(|p| (p.static_mesh.id(), p.material.id()))
                .chain(riders.iter().map(|r| (r.static_mesh.id(), r.material.id())))
                .chain(billboards.iter().map(|b| (b.mesh.id(), b.material.id())))
                .collect(),
            effects: effects
                .iter()
                .map(|e| {
                    (
                        e.bone,
                        e.offset.to_array().map(f32::to_bits),
                        e.emitters.len(),
                    )
                })
                .collect(),
        }
    }
}

/// One booth: its render layer, model root, render target and the look it has baked.
struct Booth {
    layer: RenderLayers,
    root: Entity,
    target: Handle<Image>,
    baked: Option<LookKey>,
    /// Whose face the bake is, for the handover into [`PortraitBakes`] (party slots only).
    baked_guid: Option<u64>,
    /// Which pane's assembled look stands in this booth, and at which
    /// [`dressup::DressUpBake::revision`]; `None` means the booth holds a mirror (or nothing).
    ///
    /// **The pane is half the key, and leaving it out was a bug.** Each pane's bake numbers its
    /// own revisions from 1, so a slot reassigned from one pane to another — which is what paging
    /// a shop or a transmog grid does — met a fresh pane at revision 1 while the booth still said
    /// 1, read that as "already current", and kept the previous pane's character. A page of cards
    /// then showed one look wearing everything.
    ///
    /// The two paths hand the booth back and forth through this: staging an assembled look clears
    /// [`Self::snap`] so a later mirror pass rebuilds, and mirroring clears this so a later
    /// try-on restages.
    staged: Option<(benilla_ui::widget::FrameHandle, u64)>,
    /// Fresh bakes since the booth was made, for `WOW_FLASH_TRACE`'s churn report. A booth that
    /// re-bakes dozens of times a second is rebuilding its contents instead of holding them, which
    /// is what a pane "flashing" looks like from the renderer's side.
    bakes: u32,
    /// Body panes only: the last snapshot, in place of `baked` ([`SnapKey`]).
    snap: Option<SnapKey>,
    /// The pane was drawn last frame: the edge detector for the show override (`0x505d00`).
    shown: bool,
    show_rev: u32,
    /// Frames the camera stays active after a content edge; at 0 with nothing pending it sleeps
    /// and the target keeps the last render.
    wake: u32,
    /// A live widget (a body pane): it renders every frame its pane is drawn ([`BoothPanes`]).
    live: bool,
    /// An animating widget rendered at the pool's shared rate instead of every frame
    /// ([`PaneLife::Paced`]): a pooled unit pane with a rig standing in it. Never set beside
    /// `live`, and cleared when the booth empties or the bake turns out to be rig-less — a
    /// rig-less bake cannot move, so waking its camera on a cadence would buy nothing.
    pool_paced: bool,
    /// Wall second the pacer last tested this booth, so a cadence crossing is read as an edge
    /// ([`pace_due`]).
    pace_seen: f64,
    /// Textures the bake referenced that were not yet resident; the camera waits for each.
    pending: Vec<Handle<Image>>,
    /// When the `pending` hold began (wall secs), released at [`PENDING_LANDING_SECS`].
    pending_since: Option<f64>,
    /// The bake has not yet drawn with every pipeline compiled: off macOS a batch whose variant
    /// is still building is skipped silently, and a still that slept then would keep the hole.
    pipes_settling: bool,
    /// When the `pipes_settling` hold began (wall secs), bounded at [`PIPELINE_SETTLING_SECS`].
    pipes_since: Option<f64>,
    /// The pane aspect the camera is framed for: 1.0 until first drawn, then sticky.
    aspect: f32,
    /// A rig stands in this booth, for the park gate.
    rigged: bool,
    turn: Turn,
    /// The scene is parked: its camera sleeps and [`benilla_world::rig_anim::AnimParked`] holds
    /// the pose; its emitters freeze, as the reference ticks only an emitter its frame draws.
    parked: bool,
}

/// A body pane's turn animation. `PlayerModel:SetRotation` (`0x505bb0`) picks a turn-in-place
/// shuffle by direction, queues it with a 100 ms expiry, then writes the facing.
#[derive(Default)]
struct Turn {
    /// The facing the root is posed at (`[+0x39c]`); `None` until the first pose, so a fresh bake
    /// does not step.
    faced: Option<f32>,
    /// This frame's rotation: the id [`booth::turn_shuffle`] picked, taken by the driver.
    spun: Option<u16>,
    /// The shuffle stepping and the wall-clock second it expires; `None` on Stand.
    shuffle: Option<(u16, f64)>,
    /// The node the primary runs: every arm rolls a weighted variation (`0x7121a0`'s `-1`).
    playing: Option<bevy::animation::graph::AnimationNodeIndex>,
    fade: Option<Fade>,
}

impl Turn {
    /// The bake replaced the `AnimationPlayer`: drop its node references. [`Self::faced`]
    /// survives, since a re-bake is `RefreshUnit`, which never calls `SetRotation`.
    fn rebaked(&mut self) {
        *self = Turn {
            faced: self.faced,
            ..Default::default()
        };
    }
}

/// The cross-fade out of the pose an arm replaced, the reference's secondary blend slot. Both
/// turn call sites (`0x505c23`, `0x505c98`) arm it through `0x7121a0`, and `0x7125d6` copies the
/// live primary track, still on its own clock, into `[blk+0xc4]`; `0x714880` blends by a
/// smoothstep λ. One slot: a new arm overwrites it.
#[derive(Clone, Copy)]
struct Fade {
    node: bevy::animation::graph::AnimationNodeIndex,
    /// The wall-clock second λ reaches 0 (`[blk+0x100]`).
    until: f64,
    /// The window width: the incoming clip's `M2Sequence.blendTime` (`0x7125f2`).
    span: f32,
}

/// Frames a content edge keeps a booth camera rendering (spawn, re-face lag, upload).
const BOOTH_SETTLE_FRAMES: u32 = 4;

/// A rig on a booth stage: its `AnimParked` marker belongs to [`gate_booth_cameras`] alone, and
/// the world-view parker skips it, since a stage is outside every world frustum.
#[derive(bevy::prelude::Component)]
pub(crate) struct StageRig;

/// How long a [`Booth::pending`] hold may keep the camera awake (wall secs).
const PENDING_LANDING_SECS: f64 = 10.0;

/// How long a [`Booth::pipes_settling`] hold may keep the camera awake (wall secs).
const PIPELINE_SETTLING_SECS: f64 = 15.0;

/// `WOW_BOOTH_LOG=1`: is the booth instrument armed (read once)?
fn booth_log() -> bool {
    static LOG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LOG.get_or_init(|| std::env::var_os("WOW_BOOTH_LOG").is_some())
}

/// `WOW_BOOTH_LOG=1`: one line per bake decision, with the counts and attach ids it saw.
fn log_bake(
    token: &str,
    verb: &str,
    parts: &[&PortraitPart],
    riders: &[&PortraitRider],
    billboards: &[&PortraitBillboard],
    effects: &[&PortraitEffects],
) {
    if booth_log() {
        // The attach ids the bake is dressed at: no id `attach_reset` cuts may appear.
        let mut at: Vec<u16> = riders
            .iter()
            .filter_map(|r| r.attach)
            .chain(billboards.iter().filter_map(|b| b.attach))
            .chain(effects.iter().filter_map(|f| f.attach))
            .collect();
        at.sort_unstable();
        at.dedup();
        eprintln!(
            "[booth] {token} {verb} parts={} riders={} billboards={} fx={}/{} at={at:?} grip={:?}",
            parts.len(),
            riders.len(),
            billboards.len(),
            effects.len(),
            effects.iter().map(|e| e.emitters.len()).sum::<usize>(),
            hand_grip(riders, billboards, effects),
        );
    }
}

/// The framing anchors for a bake; `None` means the display is still loading, retry next frame.
/// A bake on made-up zero anchors would aim wrong and latch.
fn booth_anchors(
    creatures: Option<&Creatures>,
    display_id: Option<u32>,
) -> Option<PortraitAnchors> {
    let Some(display_id) = display_id else {
        return Some(PortraitAnchors {
            camera: None,
            pane_camera: None,
            bbox_center: Vec3::ZERO,
            head: None,
            pivot_height: 0.0,
            ground_radius: 0.0,
        });
    };
    creatures?.display_anchors(display_id)
}

/// `WOW_BOOTH_LOG=1`: the resolved framing for a bake and where the camera ended up.
fn log_frame(token: &str, a: &PortraitAnchors, cam: &Transform) {
    if booth_log() {
        eprintln!(
            "[booth] {token} frame eye=({:.3},{:.3},{:.3}) authored_cam={} pivot={:.3} head_y={:.3} gr={:.3}",
            cam.translation.x,
            cam.translation.y,
            cam.translation.z,
            a.camera.is_some(),
            a.pivot_height,
            a.head.map_or(f32::NAN, |h| h.y),
            a.ground_radius,
        );
    }
}

/// `WOW_BOOTH_LOG=1`: each booth's posed skeleton extent, logged when it moves.
fn log_booth_pose(
    booths: Res<Booths>,
    rigs: Query<&benilla_world::rig_anim::RigPose>,
    mut last: Local<HashMap<String, [i32; 6]>>,
) {
    if !booth_log() {
        return;
    }
    for (token, booth) in &booths.0 {
        let Ok(pose) = rigs.get(booth.root) else {
            last.remove(token);
            continue;
        };
        let (mut mn, mut mx) = (Vec3::MAX, Vec3::MIN);
        for m in &pose.model {
            let t = Vec3::from(m.translation);
            mn = mn.min(t);
            mx = mx.max(t);
        }
        let cm = |v: Vec3| [v.x, v.y, v.z].map(|c| (c * 100.0).round() as i32);
        let ([a, b, c], [d, e, f]) = (cm(mn), cm(mx));
        let key = [a, b, c, d, e, f];
        if last.insert(token.clone(), key) == Some(key) {
            continue;
        }
        eprintln!(
            "[booth] {token} posed-bones n={} min=({:.3},{:.3},{:.3}) max=({:.3},{:.3},{:.3})",
            pose.model.len(),
            mn.x,
            mn.y,
            mn.z,
            mx.x,
            mx.y,
            mx.z,
        );
    }
}

/// Arm `booth` after a content edge: the settle window, plus every frame until each of `twins`'s
/// textures is resident.
fn wake_booth<'a>(
    booth: &mut Booth,
    mats: &Assets<WowModelMaterial>,
    twins: impl Iterator<Item = &'a Handle<WowModelMaterial>>,
) {
    booth.wake = BOOTH_SETTLE_FRAMES;
    booth.pending = twins
        .filter_map(|h| mats.get(h))
        .filter_map(|m| m.base.base_color_texture.clone())
        .collect();
    booth.pending_since = None;
    // A fresh bake owes a pipeline settle, judged once the settle window drains.
    booth.pipes_settling = true;
    booth.pipes_since = None;
    booth.bakes = booth.bakes.saturating_add(1);
}

#[derive(Resource, Default)]
struct Booths(HashMap<String, Booth>);

/// `WOW_FLASH_TRACE=1`: name the booths that re-bake instead of holding their picture.
///
/// A model pane that "flashes" is almost always one whose booth is rebuilding its contents over
/// and over — the UI's own visibility is steady, which `flash_trace` reports on, so a silent run
/// there and a loud one here says the fault is in the render and not in the window. A booth that
/// settles bakes a handful of times and then holds; one baking tens of times a second is thrashing.
fn trace_booth_churn(
    booths: Res<Booths>,
    time: Res<Time>,
    mut last: Local<HashMap<String, u32>>,
    mut window_start: Local<Option<f64>>,
    mut armed: Local<Option<bool>>,
) {
    if !*armed.get_or_insert_with(|| std::env::var_os("WOW_FLASH_TRACE").is_some()) {
        return;
    }
    let now = f64::from(time.elapsed_secs());
    let start = *window_start.get_or_insert(now);
    if now - start < 1.0 {
        return;
    }
    *window_start = Some(now);
    let mut loud: Vec<(String, u32)> = Vec::new();
    for (slot, booth) in &booths.0 {
        let was = last
            .insert(slot.clone(), booth.bakes)
            .unwrap_or(booth.bakes);
        let grew = booth.bakes.saturating_sub(was);
        // **Any** bake is worth naming, not just a storm of them. The first cut asked for ten a
        // second, which hid the case that matters: assembling one character costs tens of
        // milliseconds, so a *single* bake in a frame is a visible lurch at 55 fps and eight of
        // them across a shop page is a stutter. A quiet booth prints nothing, so this stays silent
        // when it should.
        if grew >= 1 {
            loud.push((slot.clone(), grew));
        }
    }
    if loud.is_empty() {
        return;
    }
    loud.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let list = loud
        .iter()
        .map(|(s, n)| format!("{s} {n}"))
        .collect::<Vec<_>>()
        .join(", ");
    warn!("flash: booths baked in the last second — {list}");
}

/// Where each booth is sampled on screen this frame: slot token to the region's aspect, from the
/// UI extract. A body pane frames at that aspect and renders only while drawn; one frame stale,
/// so the aspect latches into [`Booth::aspect`].
#[derive(Resource, Default)]
pub(crate) struct BoothPanes(pub(crate) HashMap<String, f32>);

/// The bake a pane larger than [`UNIT_PANE_SIZE`] gets instead.
///
/// The pool was built for unit-frame portrait boxes, where 256² is generous. It now also serves
/// whole windows: Tmog's full-body preview is ~500 physical pixels tall, and drawn from a 256²
/// bake it is visibly soft beside its own grid of cards — which 256² oversamples. One size cannot
/// serve both. 512² is one step, taken only by panes big enough to show it, so a page of fifteen
/// cards plus one large preview pays for a single upgrade (2 MB), not sixteen.
const UNIT_PANE_MAX_SIZE: u32 = 512;

/// The bake size a pane `longest_px` physical pixels along its longest side deserves.
///
/// A step rather than a fit, so dragging a window or moving the UI-scale slider cannot reallocate
/// a render target every frame.
pub(crate) fn pane_bake_size(longest_px: u32) -> u32 {
    if longest_px > UNIT_PANE_SIZE {
        UNIT_PANE_MAX_SIZE
    } else {
        UNIT_PANE_SIZE
    }
}

/// The bake size each **drawn** pooled pane asks for, written by the UI extract and read by
/// [`resize_pane_targets`] alone.
///
/// A channel of its own rather than a field on [`BoothPanes`], deliberately. The first attempt at
/// this widened `BoothPanes`' value type, which `sync_body_booth` and the dressing room read to
/// frame their cameras — so a change meant for resolution reached into the path that decides what
/// a pane *shows*, and a page of previews stopped showing their own looks. What size a booth bakes
/// at is nobody's business but the booth's.
///
/// Only drawn panes appear: an absent entry means "not on screen this frame", never "wants the
/// default", so a paced pane cannot shrink its own target between renders.
#[derive(Resource, Default)]
pub(crate) struct PaneBakeSizes(pub(crate) HashMap<String, u32>);

/// Model units per `SetPosition` unit on the booth path, **measured** rather than traced.
///
/// The measurement, off one `WOW_BOOTH_LOG` run with Tmog open, because every term in it is a
/// number this client printed:
///
/// - Tmog's browse cards frame on the slot being browsed, so its per-race head row is a request
///   to put that race's head on the pane camera's axis. For a dwarf that row's vertical is
///   `-1.2` (`Tmog.lua:248`).
/// - The cards draw through the paper-doll camera, logged as `eye=(0.003, 1.103, -2.919)`, and
///   the same run logged the subject's `head_y=1.364`.
/// - So the displacement that centres the head is `1.364 - 1.103 = 0.261` model units, against a
///   request of `1.2`: **0.2175**, rounded here.
///
/// It cross-checks on depth. At this factor the head row's `6.3` moves the model 1.37 of its
/// 2.92 standoff, leaving it 1.55 out — a view about 0.75 units tall around a head of roughly
/// 0.35, which is a head filling half a card. The two previous values are what make the
/// arithmetic worth trusting over a guess: 1.0 put every card *behind* its camera (the grid drew
/// empty) and `G48` ≈ 0.49 left them at 1.06, the extreme close-up grom photographed.
///
/// Still a measurement of an addon's table against this client, not of the reference's own root;
/// a capture of `0x76d1a0` would supersede it. The extract's `ModelPane` arm says why the
/// reference's `· layoutScale` is left off entirely.
pub(crate) const SET_POSITION_UNIT: f32 = 0.22;

/// Each drawn pane's `Model:SetPosition`, as the translation its booth's model root carries:
/// [`SET_POSITION_UNIT`] model units per unit, in bevy's axes, converted at the publish so no
/// booth has to know the widget's coordinate order.
///
/// A channel of its own, keyed by slot, for the reason [`PaneBakeSizes`] gives and one more: it
/// serves the four stock window panes as well as the pool, and only the extract can see a pane's
/// effective scale. Written where the aspect is and cleared with it; an absent entry means "not
/// drawn this frame", which keeps the translation already applied rather than snapping the model
/// back to the origin ([`pane_position`]).
///
/// It shows at all because `<PlayerModel>`'s camera is frozen (`0x7acf10`). A plain `<Model>`'s
/// perspective leg publishes its authored camera through this very root (`0x718960`), so there
/// the translate cancels and moves nothing — which is what
/// [`crate::capture::probe_model_camera`]'s `position` leg pins. On a `<PlayerModel>` it is how
/// Tmog zooms its preview with the wheel, pans it with a right-drag, and frames each browse card
/// on the slot being browsed (`Tmog.lua`'s `Positions[slot][race][sex]`).
#[derive(Resource, Default)]
pub(crate) struct PanePositions(pub(crate) HashMap<String, Vec3>);

/// The dynamic unit-pane booths' slot names, one per pool slot. Fixed strings, not minted per
/// pane, so the whole String-keyed booth machinery ([`Booths`], [`BoothCam`], [`PortraitImages`],
/// [`BoothPanes`]) carries them with no second rendering path: a slot is a booth like any other,
/// it is only *who stands in it* that moves.
///
/// **Sized for a grid of them, not a handful of portraits.** This was 8, which covers unit-frame
/// portraits and nothing else: Tmog browses transmog with a page of **15** `DressUpModel` cells
/// (`Tmog.itemsPerPage`) plus its own full-body pane, so with 8 slots its grid drew seven models
/// and then a page of empty squares, and the log said so once per session ("all 8 dynamic
/// unit-pane booths are taken"). 24 covers that page, its own pane, and the unit frames' own
/// portraits at the same time.
///
/// The ceiling is the `RenderLayers` word: `UNIT_PANE_LAYER_BASE` is 29, so 34 is the most that
/// fits and the assert below holds the line. The cost of an unclaimed slot is its render target
/// alone — the booths are spawned **inactive** and only a claimed one renders — so this trades
/// VRAM (24 × 256² ≈ 12 MB) for grids that fill, not per-frame work.
pub(crate) const UNIT_PANE_SLOTS: [&str; 24] = [
    "unitpane0",
    "unitpane1",
    "unitpane2",
    "unitpane3",
    "unitpane4",
    "unitpane5",
    "unitpane6",
    "unitpane7",
    "unitpane8",
    "unitpane9",
    "unitpane10",
    "unitpane11",
    "unitpane12",
    "unitpane13",
    "unitpane14",
    "unitpane15",
    "unitpane16",
    "unitpane17",
    "unitpane18",
    "unitpane19",
    "unitpane20",
    "unitpane21",
    "unitpane22",
    "unitpane23",
];

/// A booth standing on `target` and nothing else, for the resize tests.
#[cfg(test)]
fn test_booth(world: &mut World, target: Handle<Image>) -> Booth {
    Booth {
        layer: renderer_feeder::RendererFeeder::render_layers_layer(0),
        root: world.spawn_empty().id(),
        target,
        baked: None,
        baked_guid: None,
        staged: None,
        bakes: 0,
        snap: None,
        shown: false,
        show_rev: 0,
        wake: 0,
        live: false,
        pool_paced: false,
        pace_seen: 0.0,
        pending: Vec::new(),
        pending_since: None,
        pipes_settling: false,
        pipes_since: None,
        aspect: 1.0,
        rigged: false,
        turn: Turn::default(),
        parked: false,
    }
}

/// Size each pooled pane's bake to the pane that draws it.
///
/// **The size is probed read-only and `get_mut` is reached for only when it must change.** That is
/// the whole trick, and getting it wrong is what sank the first attempt: `Assets::get_mut` marks
/// the asset modified, a modified `Image` is re-uploaded from its CPU pixels, and those pixels are
/// the zero-fill the target was created with — so calling it every frame quietly wiped whatever
/// the booth had just rendered into the target, and every pane showed the same nothing.
///
/// A resize does drop what the target held, which is why the booth is woken after one: otherwise a
/// paced pane would sit on an empty box until its next cadence tick.
fn resize_pane_targets(
    sizes: Res<PaneBakeSizes>,
    mut booths: ResMut<Booths>,
    mut images: ResMut<Assets<Image>>,
    // The last `(aspect, want, have)` logged per slot, so `WOW_BOOTH_LOG` prints a line per
    // change rather than one a frame.
    mut geom: Local<HashMap<&'static str, (u32, u32, u32)>>,
) {
    for slot in UNIT_PANE_SLOTS {
        // Only a pane that is on screen may size its bake.
        let Some(&want) = sizes.0.get(slot) else {
            continue;
        };
        let Some(booth) = booths.0.get_mut(slot) else {
            continue;
        };
        let have = images
            .get(&booth.target)
            .map(|image| image.texture_descriptor.size.width);
        // The three numbers that decide whether a pane is drawn un-stretched: the aspect the
        // camera is framed through, the square bake it renders into, and the square the UI
        // actually samples. A model that looks stretched or over-zoomed in a pane whose content
        // and framing both check out is these disagreeing.
        if booth_log() {
            let seen = (booth.aspect.to_bits(), want, have.unwrap_or(0));
            if geom.insert(slot, seen) != Some(seen) {
                eprintln!(
                    "[booth] pane geom slot={slot} aspect={:.4} want={want} have={have:?}",
                    booth.aspect,
                );
            }
        }
        if have.is_none_or(|have| have == want) {
            continue;
        }
        let Some(image) = images.get_mut(&booth.target) else {
            continue;
        };
        renderer_feeder::RendererFeeder::image_resize(
            &mut *image,
            Extent3d {
                width: want,
                height: want,
                depth_or_array_layers: 1,
            },
        );
        booth.wake = booth.wake.max(BOOTH_SETTLE_FRAMES);
        if booth_log() {
            eprintln!("[booth] pane target slot={slot} resized {have:?} -> {want}");
        }
    }
}

/// The dynamic unit-pane bake size, square. Deviation: the reference draws a `<PlayerModel>`
/// straight into the back buffer at the pane's own rect (`0x76d240`), so it has no bake size at
/// all; here a pane needs a render target, and 256² is the round portraits' size rather than the
/// body panes' 512² because the panes this pool serves are unit-frame portrait boxes a few dozen
/// points across — eight 512² float targets would be 16 MB of VRAM for pixels nothing samples.
/// The pane's own aspect still frames the camera ([`framing::pane_frame_at`]), so a non-square
/// box is drawn un-stretched; only its resolution is capped.
const UNIT_PANE_SIZE: u32 = 256;

/// Which pane holds a pool slot, and what it asked for.
#[derive(Clone, Copy, PartialEq)]
struct UnitPaneClaim {
    /// The pane that holds the slot. The claim key is the `FrameHandle`, not the frame's name:
    /// `pfPortraitModelplayer` and an anonymous `CreateFrame("PlayerModel")` are the same kind of
    /// caller, and a name is not a thing the renderer should have an opinion about.
    pane: benilla_ui::widget::FrameHandle,
    /// The GUID and camera index the pane published this frame.
    subject: benilla_ui::script::UnitPaneSubject,
    /// `SetFacing`/`SetRotation`'s yaw, spent on the booth's model root.
    facing: f32,
    /// The pane asked again this sweep; a slot that did not is released.
    asked: bool,
}

/// The pooled dynamic booths behind `PlayerModel:SetUnit` on a pane no stock window claims
/// ([`MODEL_PANE_BOOTHS`]).
///
/// pfUI alone creates one pane per unit frame — player, target, targettarget, pet, party1-4 and
/// raid1-40, up to ~48 — and only the drawn ones need a booth, so the booths are pooled and
/// capped exactly as the file panes' perspective cameras are ([`UI_MODEL_CAM_LAYERS`], whose doc
/// says "a ninth draws nothing"). Past the cap a pane draws nothing: **not** the round 2D bust
/// bake `SetPortraitTexture` produces, which would look plausible in a square portrait box while
/// being a different thing entirely — a `<PlayerModel>` is a live model through a model camera.
///
/// Liveness comes from the UI extract, which claims a slot for every unit pane it *draws*; a
/// claim that goes unrenewed through a full conversion is released ([`Self::sweep_begin`]). That
/// is why a pane with no rect — pfUI's parentless `model.next`, a `SetUnit` change detector
/// (`api/unitframes.lua:1456`) — never costs a slot: it is never drawn.
#[derive(Resource, Default)]
pub(crate) struct UnitPaneBooths {
    /// One entry per [`UNIT_PANE_SLOTS`] index; `None` is free.
    slots: [Option<UnitPaneClaim>; UNIT_PANE_SLOTS.len()],
    /// The cap was refused at least once since the last frame it was not: one warning per edge,
    /// never one a frame.
    over_cap: bool,
    /// A pane was refused during the sweep now open.
    denied: bool,
    /// The sweep that just closed both refused a pane and freed a slot, so the extract owes one
    /// more full conversion for the claim to move across ([`Self::take_handover`]).
    handover: bool,
}

impl UnitPaneBooths {
    /// The panes currently holding a pool slot.
    ///
    /// The assembler ([`crate::entities::attach::build_pane_previews`]) uses this to spend its
    /// per-frame assembly on panes that can actually be drawn: [`DressUpPreview::panes`] carries a
    /// look for every open room, the stock dressing room's included, and that one has a booth of
    /// its own.
    pub(crate) fn pooled_panes(
        &self,
    ) -> impl Iterator<Item = benilla_ui::widget::FrameHandle> + '_ {
        self.slots.iter().flatten().map(|claim| claim.pane)
    }

    /// The slot `pane` draws through, taking a free one if it holds none; `None` past the cap.
    ///
    /// A held slot stays held, so the first panes to ask keep their booths instead of the pool
    /// thrashing between them — the policy `ui_models`' camera pool already runs ("Held slots stay
    /// put so no tile rebuilds for its layer").
    fn claim(
        &mut self,
        pane: benilla_ui::widget::FrameHandle,
        subject: benilla_ui::script::UnitPaneSubject,
        facing: f32,
    ) -> Option<&'static str> {
        let fresh = UnitPaneClaim {
            pane,
            subject,
            facing,
            asked: true,
        };
        if let Some(i) = self
            .slots
            .iter()
            .position(|s| s.is_some_and(|c| c.pane == pane))
        {
            self.slots[i] = Some(fresh);
            return Some(UNIT_PANE_SLOTS[i]);
        }
        match self.slots.iter().position(Option::is_none) {
            Some(i) => {
                self.slots[i] = Some(fresh);
                self.over_cap = false;
                Some(UNIT_PANE_SLOTS[i])
            }
            None => {
                self.denied = true;
                if !self.over_cap {
                    self.over_cap = true;
                    warn!(
                        "portrait: all {} dynamic unit-pane booths are taken — a further \
                         PlayerModel:SetUnit pane draws nothing until one frees",
                        UNIT_PANE_SLOTS.len()
                    );
                }
                None
            }
        }
    }

    /// Open a liveness sweep: every claim must be renewed by a [`Self::claim`] before
    /// [`Self::sweep_end`] or it is dropped. Called only where the extract rebuilds its whole
    /// pane map, so a settled or spliced frame — which re-converts no unchanged entry — cannot
    /// evict a pane that is still on screen.
    pub(crate) fn sweep_begin(&mut self) {
        self.denied = false;
        for slot in self.slots.iter_mut().flatten() {
            slot.asked = false;
        }
    }

    /// Close the sweep: release every slot whose pane did not ask again.
    ///
    /// A slot frees *after* the claims, so a pane refused during this sweep cannot take the slot
    /// a pane that left this frame was still holding when it asked. That is what
    /// [`Self::take_handover`] is for: the one extra conversion that moves the claim across.
    /// Releasing at the top of the sweep instead would let an early new pane evict a slot a
    /// later-drawn pane was about to renew, and a target frame hiding — pfUI hides it whenever
    /// there is no target — would reshuffle every pane's slot and re-bake all eight.
    pub(crate) fn sweep_end(&mut self) {
        let mut freed = false;
        for slot in self.slots.iter_mut() {
            if slot.is_some_and(|c| !c.asked) {
                *slot = None;
                freed = true;
            }
        }
        self.handover = self.denied && freed;
        // A freed slot ends this exhaustion episode: the next one warns again, so a pool that
        // fills, drains and fills again is two lines, not one followed by silence.
        self.over_cap &= !freed;
    }

    /// Does the extract owe one full conversion so a refused pane can take a slot that just
    /// freed? Clears on read.
    ///
    /// Gated on a slot actually freeing, not merely on a refusal: nine permanently drawn panes
    /// refuse one pane every sweep, and asking for a conversion on that alone would pin the UI's
    /// full-conversion path on forever.
    pub(crate) fn take_handover(&mut self) -> bool {
        std::mem::take(&mut self.handover)
    }

    /// Whether `pane` holds a slot now: its next claim re-takes that slot and allocates nothing.
    pub(crate) fn holds(&self, pane: benilla_ui::widget::FrameHandle) -> bool {
        self.slots.iter().flatten().any(|c| c.pane == pane)
    }

    /// Release every slot: no VM or no window, so no pane is drawing.
    pub(crate) fn release_all(&mut self) {
        self.slots = Default::default();
    }
}

/// Both directions of the booth-UI bridge: the bake a region samples and the pane geometry the
/// extract publishes.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct BoothBridge<'w> {
    pub(crate) images: Res<'w, PortraitImages>,
    pub(crate) panes: ResMut<'w, BoothPanes>,
    /// The file panes' half: a tile request per pane, sampled back from the atlas.
    pub(crate) tiles: ResMut<'w, crate::ui_models::UiModelTiles>,
    /// The unit panes' half: which pooled booth each drawn `SetUnit` pane samples.
    pub(crate) unit_panes: ResMut<'w, UnitPaneBooths>,
    /// How big a bake each drawn pooled pane wants ([`PaneBakeSizes`]).
    pub(crate) bake_sizes: ResMut<'w, PaneBakeSizes>,
    /// Where each drawn pane puts its model ([`PanePositions`]).
    pub(crate) positions: ResMut<'w, PanePositions>,
}

impl BoothBridge<'_> {
    /// The booth a `<Model>`/`<PlayerModel>` pane samples: the stock window's, by the pane's
    /// global name, else a pooled dynamic one for a pane that named a unit. `None` draws nothing —
    /// an unclaimed pane with no unit, or one past the pool's cap.
    ///
    /// The stock table is tried first and unconditionally, so the seven window panes keep the
    /// booths their windows feed even though they also call `SetUnit`.
    pub(crate) fn model_pane_slot(
        &mut self,
        name: Option<&str>,
        handle: benilla_ui::widget::FrameHandle,
        unit: Option<benilla_ui::script::UnitPaneSubject>,
        facing: f32,
    ) -> Option<&'static str> {
        if let Some(stock) = name.and_then(model_pane_booth) {
            return Some(stock);
        }
        // A pane whose token names nothing right now draws nothing and lets its slot go at the
        // sweep, where the reference's widget would keep the duplicate it last loaded. The slot
        // is the scarce thing: pfUI has more panes than the pool has booths, and holding one for
        // a frame with no target would starve a pane that has one.
        self.unit_panes.claim(handle, unit?, facing)
    }
}

/// [`sync_portraits`]'s group inputs and overflow (it sits at Bevy's 16-parameter limit). The name
/// cache is the only race and sex for a member we hold no object for.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct PartyBooths<'w, 's> {
    roster: Res<'w, crate::ui_party::GroupState>,
    index: Res<'w, crate::net::GuidIndex>,
    palettes: ResMut<'w, benilla_world::rig_palette::RigPalettes>,
    pet_bar: Res<'w, crate::ui_pet::PetBar>,
    names: Res<'w, crate::names::NameCache>,
    /// What the UI drew last frame, read by `"targettarget"` alone.
    panes: Res<'w, BoothPanes>,
    /// The guid-keyed bake cache, and a fresh target plus the camera's [`RenderTarget`] for the
    /// handover.
    bakes: ResMut<'w, PortraitBakes>,
    images: ResMut<'w, Assets<Image>>,
    targets: Query<'w, 's, (&'static BoothCam, &'static mut RenderTarget)>,
}

/// Tags a booth camera with its slot token (not the M2 rig, `benilla_assets::PortraitCamera`).
#[derive(Component)]
pub(crate) struct BoothCam(pub(crate) String);

/// The display aspect the client's `screencoord` scale uses: `gxResolution`'s width/height with
/// `widescreen` on (its default), `4/3` off. Read by [`framing::pane_model_scale`].
///
/// Deviation: this reads the window's aspect, not `gxResolution` (here only the windowed size)
/// under `widescreen` (not registered), because fullscreen is the monitor's own size with no mode
/// list, where the two agree. Defaults to `4/3`, where the factor is 1.0.
#[derive(Resource)]
pub(crate) struct GxAspect(pub(crate) f32);

impl Default for GxAspect {
    fn default() -> Self {
        Self(4.0 / 3.0)
    }
}

/// Track the primary window's aspect into [`GxAspect`].
fn feed_gx_aspect(
    mut gx: ResMut<GxAspect>,
    window: Query<&Window, With<bevy::window::PrimaryWindow>>,
) {
    let Ok(w) = window.single() else {
        return;
    };
    let (px_w, px_h) = (w.resolution.width(), w.resolution.height());
    if px_h > 0.0 {
        let a = px_w / px_h;
        if (a - gx.0).abs() > 1e-4 {
            gx.0 = a;
        }
    }
}

/// Renders a second the whole pooled unit-pane pool shares ([`PaneLife::Paced`]), the registered
/// default of `boothPaneRate`. It is the same budget whatever the frame rate, which is the
/// property that makes the feature affordable at all; the panes divide it between them.
///
/// **240, raised from 60.** The original 60 was sized against a pool of eight — the player, the
/// target and a party — where it bought 7.5 Hz each, and against a camera-frame measured at 462 µs
/// of process CPU. Both premises moved: [`UNIT_PANE_SLOTS`] grew to 24 to seat a shop page of
/// previews, which cut a drawn pane to ~3.5 Hz and read as a slideshow rather than an animation;
/// and booth geometry no longer enters the sun's shadow cascades
/// ([`booth::NO_BOOTH_SHADOW`]), so a camera-frame costs materially less than that measurement
/// included.
///
/// At 240 a lone pane is display-smooth, two run at 120, eight at 30, a full shop page of
/// seventeen at ~14 Hz and all 24 at 10 — coarse, but a portrait's idle breathing reads fine at
/// 14 Hz where it does not at 3.5. The shared-budget property is untouched: a 40-man raid's
/// portraits still cost exactly what one player's does.
const PANE_POOL_RENDERS_PER_SEC: f32 = 240.0;

/// The body panes' render rate: with `boothHalfRate` on (the default), a pane's camera renders
/// every other frame while nothing else keeps it awake; the pose and item effects run at full
/// rate ([`benilla_world::particles::ViewThrottled`]). The glue screens are exempt. The pooled
/// unit panes run on [`Self::pool_per_sec`] instead, a rate rather than a frame divisor.
///
/// Deviation: both CVars are benilla's own, because the reference draws its doll in the main pass
/// and has no second view; a full-rate pass costs up to 7.6 ms a frame at 4K.
#[derive(Resource, Clone, Copy, PartialEq, Debug)]
pub(crate) struct PaneRate {
    /// Welded to the registered CVar's default in `cvars::tests`.
    pub(crate) half: bool,
    /// `boothPaneRate`: pooled unit-pane renders a second, shared between the drawn panes. 0
    /// freezes the pool at its last render (the pre-animation behaviour, kept reachable as the
    /// one knob that costs nothing). Welded to the registered default in `cvars::tests`.
    pub(crate) pool_per_sec: f32,
}

impl Default for PaneRate {
    /// Half-rate, hand-written so the default is not silently `false`.
    fn default() -> Self {
        Self {
            half: true,
            pool_per_sec: PANE_POOL_RENDERS_PER_SEC,
        }
    }
}

impl PaneRate {
    /// Seconds between one pooled pane's renders with `drawn` of them on screen sharing the
    /// budget; `None` renders none at all — the rate is off, or no pane is drawn.
    ///
    /// Sharing rather than paying per pane is the point: a 40-man raid's portraits cost exactly
    /// what the player's own costs, they just each animate more coarsely.
    fn pool_period(self, drawn: usize) -> Option<f64> {
        (self.pool_per_sec > 0.0 && drawn > 0).then(|| drawn as f64 / f64::from(self.pool_per_sec))
    }
}

/// Does a paced pane owe a render on the frame spanning `(prev, now)`? A cadence phase-locked to
/// the wall clock, `phase` of a period in: the drawn pool slots sit a slice apart
/// ([`pool_pace_phases`]), so their renders land on different frames instead of all eight on one
/// frame and none on the next five.
///
/// Phase-locked rather than "one period on from the last render" so a frame-rate change, a hitch
/// or a pane joining the pool cannot collapse the eight phases onto each other, and a stall is
/// never paid back as a burst.
fn pace_due(prev: f64, now: f64, period: f64, phase: f64) -> bool {
    let tick = |t: f64| (t / period - phase).floor();
    tick(now) > tick(prev)
}

/// Each pooled slot's slice of the shared cadence, in periods (`0..1`), and how many panes
/// `drawn` says are on screen. An undrawn slot's phase is meaningless and reads 0.
///
/// The slice is the pane's **rank among the drawn panes**, not its index in [`UNIT_PANE_SLOTS`],
/// because the period shrinks with the pane count: with three panes up, a fixed eighth-of-a-period
/// stagger would land all three ticks inside one frame and leave the next five idle — the periodic
/// hitch the stagger exists to prevent. Ranked in slot order, which is stable while the claims
/// are, so a pane keeps its slice frame to frame.
fn pool_pace_phases(drawn: [bool; UNIT_PANE_SLOTS.len()]) -> ([f64; UNIT_PANE_SLOTS.len()], usize) {
    let mut phases = [0.0f64; UNIT_PANE_SLOTS.len()];
    let mut n = 0usize;
    for (phase, on_screen) in phases.iter_mut().zip(drawn) {
        if on_screen {
            *phase = n as f64;
            n += 1;
        }
    }
    for phase in &mut phases {
        *phase /= n.max(1) as f64;
    }
    (phases, n)
}

/// A body booth's framing inputs: the pane geometry and the display aspect.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct BoothFraming<'w> {
    pub(crate) panes: Res<'w, BoothPanes>,
    /// `Model:SetPosition`, the model root's translate ([`PanePositions`]).
    pub(crate) positions: Res<'w, PanePositions>,
    pub(crate) gx: Res<'w, GxAspect>,
}

/// Owns the portrait bake pipeline: the [`PortraitImages`] bridge and the per-slot booths.
pub(crate) struct PortraitPlugin;

/// `boothHalfRate`'s and `boothPaneRate`'s change callback.
pub(crate) fn on_cvar(ev: On<crate::cvars::CvarChanged>, mut rate: ResMut<PaneRate>) {
    if ev.is("boothHalfRate") {
        rate.half = ev.flag();
    }
    if ev.is("boothPaneRate") {
        // Negative is nonsense and would read as "off" through `pool_period`'s `> 0.0`; clamp so
        // it reads as off deliberately rather than by accident.
        rate.pool_per_sec = ev.num().max(0.0);
    }
}

impl Plugin for PortraitPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PortraitImages>()
            .init_resource::<PortraitBakes>()
            .init_resource::<PaneRate>()
            // `WOW_FLASH_TRACE=1` only; a no-op otherwise. In `Last` rather than `Update`: it
            // reads `Booths` once a second against systems that write it all frame, which in
            // `Update` is nine undeclared orders for an observer — and reading after the frame's
            // booth work is what it means anyway.
            .add_systems(Last, trace_booth_churn)
            .add_observer(on_cvar)
            .init_resource::<PaperDollBooth>()
            .init_resource::<InspectBooth>()
            .init_resource::<PetDollBooth>()
            .init_resource::<StableBooth>()
            .init_resource::<StableStandIn>()
            .init_resource::<glue_booth::GluePreview>()
            .init_resource::<glue_booth::GluePreviewBake>()
            .init_resource::<glue_booth::GluePetBake>()
            .init_resource::<dressup::DressUpPreview>()
            .init_resource::<dressup::DressUpBake>()
            .init_resource::<dressup::DressUpBakes>()
            .init_resource::<Booths>()
            .init_resource::<BoothPanes>()
            .init_resource::<PaneBakeSizes>()
            .init_resource::<PanePositions>()
            .init_resource::<UnitPaneBooths>()
            .init_resource::<GxAspect>()
            .init_resource::<BoothLight>()
            .add_systems(Startup, setup_booths)
            // The variant-cache reaper: booth twins die with their world source material.
            .add_systems(Update, (light::reap_dead_variants, feed_gx_aspect))
            // The test bake owns the booths when its env is set; the chain orders the shared
            // camera, booth and image access.
            .add_systems(
                Update,
                (
                    // First, so every pane reads one revision. A bump lands next frame, the
                    // reference's own latency (an event queued into `0x524cd0`'s per-frame drain).
                    bump_model_revision,
                    test_bake::sync_test_portraits,
                    sync_portraits,
                    // The stand-in must exist before the booth mirrors it.
                    sync_stable_standin,
                    // Every `<PlayerModel>` pane in one system: the four window panes and the
                    // dynamic pool ([`sync_body_booths`]).
                    // After the assembler that fills `DressUpBakes`: a pane's own look should
                    // reach its booth the frame it is assembled, not the frame after.
                    sync_body_booths.after(crate::entities::PaneLooksSet),
                    // The scene before the character standing in it: they commit as one pair
                    // (`glue_booth::PendingSwap`), and the booth reads the stage off the scene.
                    glue_booth::sync_glue_scene,
                    glue_booth::sync_glue_booth,
                    // The glue screens' FFX state, off the same look every screen already writes.
                    glue_booth::sync_glue_ffx,
                    // After the scene's framing: the viewport and clear it decided.
                    glue_booth::pillarbox_glue_scene,
                    // After the scene: the pet's seat and its light are the scene's to publish.
                    glue_booth::sync_glue_pet,
                    dressup::sync_dressup_booth,
                    // After the syncs, the only writers of the yaw it spends.
                    booth::drive_booth_turn,
                    // Last: it reads the wake/pending state every sync above may have armed.
                    // Before the gate, so a pane that just changed size is repainted on the
                    // same frame its booth is woken for it.
                    resize_pane_targets,
                    gate_booth_cameras,
                )
                    .chain(),
            )
            // Re-face each booth's eye-glow cards to its own camera.
            .add_systems(Update, booth::face_booth_billboards)
            // Push each booth part's sampled `MatAnim` alpha, after the sampler.
            .add_systems(
                Update,
                booth::push_booth_mat_alpha.after(benilla_world::doodad_anim::sample_mat_anim),
            )
            // `WOW_CREATE_TEST`: the create-screen preview instrument.
            .add_systems(Update, glue_booth::drive_create_test)
            // `WOW_BOOTH_DUMP=<token>:<path>:<secs>`: write a booth's target to disk.
            .add_systems(Update, test_bake::dump_booth_target)
            // `WOW_BOOTH_LOG=1`: the model half of the framing instrument.
            .add_systems(Update, log_booth_pose);
    }
}

/// A fresh transparent render-target image of `size²`: a camera target the UI samples.
fn new_target_image(size: u32) -> Image {
    new_target_image_sized(size, size)
}

/// [`new_target_image`] at any size, for the UI model tiles' atlas (`crate::ui_models`).
pub(crate) fn new_target_image_sized(width: u32, height: u32) -> Image {
    let mut image = renderer_feeder::RendererFeeder::image_new_fill(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0; 8],
        // Un-encoded: the UI composites in gamma bytes and decodes once at the end (`ui_gamma`),
        // so an `…Srgb` target would decode twice. Float: 8-bit un-encoded values band visibly.
        TextureFormat::Rgba16Float,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::RENDER_ATTACHMENT;
    image
}

/// The booth view shape, which sets a booth camera's pipeline key space. Every booth camera
/// spawns it, because the warm pass compiles against exactly this shape.
pub(crate) fn booth_view_shape() -> impl Bundle {
    (
        Camera3d::default(),
        bevy::render::view::Hdr,
        Tonemapping::None,
        Msaa::Off,
        // No Bevy light reaches a booth, so skip the per-view cluster rebuild.
        bevy::light::cluster::ClusterConfig::None,
    )
}

/// The warm pass's twin booth: the booth view shape with the custom projection class real bakes
/// install, a pipeline key space of its own. Real booths are never stamped for warming.
pub(crate) fn spawn_warm_booth(
    commands: &mut Commands,
    images: &mut Assets<Image>,
) -> (Entity, RenderLayers) {
    let layer = renderer_feeder::RendererFeeder::render_layers_layer(WARM_BOOTH_LAYER);
    let image = images.add(new_target_image(PORTRAIT_SIZE));
    let cam = commands
        .spawn((
            booth_view_shape(),
            Camera {
                order: -100 + WARM_BOOTH_LAYER as isize,
                clear_color: ClearColorConfig::Custom(Color::srgb(0.055, 0.045, 0.04)),
                ..default()
            },
            RenderTarget::Image(image.into()),
            benilla_world::ffx_glow::FfxGlow::BOOTH,
            renderer_feeder::RendererFeeder::projection_custom(framing::WowPortraitProjection {
                fov: framing::PANE_FIXED_FOV,
                near: 0.02,
                far: 100.0,
                // The warm pass compiles pipelines, which the aspect does not key.
                aspect: 1.0,
            }),
            layer.clone(),
        ))
        .id();
    (cam, layer)
}

/// What the portrait and body-pane booths take from the world's uploads.
const BOOTH_REGIONS: benilla_world::lighting::OffWorldRegions = {
    use benilla_world::lighting::{OffWorldRegion as R, OffWorldRegions};
    OffWorldRegions::of(&[R::RigPalette, R::SceneLaw])
};

/// Startup: one booth per slot, with its image, a model root, and a camera rendering that slot's
/// layer before the world camera.
fn setup_booths(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut portraits: ResMut<PortraitImages>,
    mut booths: ResMut<Booths>,
    mut booth_light: ResMut<BoothLight>,
    mut off_world: ResMut<benilla_world::lighting::OffWorldLightBuffers>,
    device: Res<bevy::render::renderer::RenderDevice>,
    queue: Res<bevy::render::renderer::RenderQueue>,
) {
    // The studio-light buffer, written once. Sized to the full blob, which wgpu validates against
    // the shader's struct; the zeroed rest leaves `point_count = 0`.
    let light_buffer = |label: &'static str, blob: benilla_world::lighting::LightBlob| {
        let buffer = blob.create(&device, label);
        blob.write(&queue, &buffer);
        buffer
    };
    booth_light.studio.buffer = Some(light_buffer("wow_portrait_light", studio_light()));
    // The body panes' own light, the reference `<PlayerModel>` widget's.
    booth_light.pane.buffer = Some(light_buffer("wow_model_pane_light", model_pane_light()));
    // Booth rigs skin from the palette regions of these buffers, and the booths take the world's
    // surface and law rows. No tint (a portrait is baked untinted) and no mat-anim (a bake
    // photographs one instant: the zeroed region is the seed pose).
    for (key, buf) in [
        ("portrait", &booth_light.studio.buffer),
        ("pane", &booth_light.pane.buffer),
    ] {
        if let Some(b) = buf {
            off_world.register(key, b, BOOTH_REGIONS);
        }
    }

    for (i, token) in SLOTS.iter().enumerate() {
        let image = images.add(new_target_image(PORTRAIT_SIZE));
        portraits
            .0
            .insert((*token).to_string(), PortraitSource::Live(image.clone()));
        let layer = renderer_feeder::RendererFeeder::render_layers_layer(PORTRAIT_LAYER_BASE + i);
        let root = commands
            .spawn((Transform::IDENTITY, Visibility::Visible, layer.clone()))
            .id();
        commands.spawn((
            booth_view_shape(),
            Camera {
                // Booths render first (negative order), one order per slot.
                order: -100 + i as isize,
                // Deviation: the reference widget draws only its model; a body pane clears to
                // near-black, the chosen look where nothing sits behind the pane.
                clear_color: ClearColorConfig::Custom(Color::srgb(0.055, 0.045, 0.04)),
                ..default()
            },
            RenderTarget::Image(image.clone().into()),
            // The FFXGlow combine owns the one gamma decode, at world parity.
            benilla_world::ffx_glow::FfxGlow::BOOTH,
            renderer_feeder::RendererFeeder::projection_from_perspective_projection(
                PerspectiveProjection {
                    fov: PORTRAIT_FOV,
                    near: 0.02,
                    far: 100.0,
                    ..default()
                },
            ),
            layer.clone(),
            BoothCam((*token).to_string()),
        ));
        booths.0.insert(
            (*token).to_string(),
            Booth {
                layer,
                root,
                target: image,
                baked: None,
                baked_guid: None,
                bakes: 0,
                snap: None,
                staged: None,
                shown: false,
                show_rev: 0,
                wake: 0,
                live: false,
                pool_paced: false,
                pace_seen: 0.0,
                pending: Vec::new(),
                pending_since: None,
                pipes_settling: false,
                pipes_since: None,
                aspect: 1.0,
                rigged: false,
                parked: false,
                turn: Turn::default(),
            },
        );
    }

    // The four body booths: the paper doll, inspect, the pet paper doll and the stable
    // (`0x4cb870`), at 512², aimed per bake by `sync_body_booth`.
    for (slot, layer_index) in [
        (PAPERDOLL_SLOT, PAPERDOLL_LAYER),
        (INSPECT_SLOT, INSPECT_LAYER),
        (PETDOLL_SLOT, PETDOLL_LAYER),
        (STABLE_SLOT, STABLE_LAYER),
    ] {
        spawn_pane_booth(
            &mut commands,
            &mut images,
            &mut portraits,
            &mut booths,
            slot,
            layer_index,
            PAPERDOLL_SIZE,
        );
    }

    // The dynamic unit-pane pool ([`UnitPaneBooths`]): spawned up front, inactive, exactly as
    // `ui_models` spawns its perspective camera pool and for its reason — a camera spawned
    // mid-frame misses the render world's extract, so its pane would skip a frame.
    for (i, slot) in UNIT_PANE_SLOTS.iter().enumerate() {
        spawn_pane_booth(
            &mut commands,
            &mut images,
            &mut portraits,
            &mut booths,
            slot,
            UNIT_PANE_LAYER_BASE + i,
            UNIT_PANE_SIZE,
        );
    }

    // The glue booth: its own slot/layer/target, framed per-bake.
    glue_booth::spawn_glue_booth(&mut commands, &mut images, &mut portraits, &mut booths);
    // The dressing room: tuple-driven like the glue booth, lit like the paper doll.
    dressup::spawn_dressup_booth(&mut commands, &mut images, &mut portraits, &mut booths);
}

/// One `<PlayerModel>` pane booth: its render layer, model root, square render target and the
/// camera that renders that layer into it before the world camera. Aimed per bake by
/// [`sync_body_booth`], which is why the projection here is only a placeholder. The camera order
/// follows the layer, the ladder every booth camera's order is read off.
fn spawn_pane_booth(
    commands: &mut Commands,
    images: &mut Assets<Image>,
    portraits: &mut PortraitImages,
    booths: &mut Booths,
    slot: &str,
    layer_index: usize,
    size: u32,
) {
    let image = images.add(new_target_image(size));
    portraits
        .0
        .insert(slot.to_string(), PortraitSource::Live(image.clone()));
    let layer = renderer_feeder::RendererFeeder::render_layers_layer(layer_index);
    let root = commands
        .spawn((Transform::IDENTITY, Visibility::Visible, layer.clone()))
        .id();
    commands.spawn((
        booth_view_shape(),
        Camera {
            order: -100 + layer_index as isize,
            // Transparent: a `<PlayerModel>` has no backdrop; the page's art shows behind.
            clear_color: ClearColorConfig::Custom(Color::NONE),
            is_active: false,
            ..default()
        },
        RenderTarget::Image(image.clone().into()),
        // No glow: the reference paints `<PlayerModel>` widgets after the WorldFrame's FFX.
        benilla_world::ffx_glow::FfxGlow::UI_PANE,
        // A placeholder until the first bake.
        renderer_feeder::RendererFeeder::projection_from_perspective_projection(
            PerspectiveProjection {
                fov: PORTRAIT_FOV,
                near: 0.02,
                far: 100.0,
                ..default()
            },
        ),
        layer.clone(),
        BoothCam(slot.to_string()),
    ));
    booths.0.insert(
        slot.to_string(),
        Booth {
            layer,
            root,
            target: image,
            baked: None,
            baked_guid: None,
            bakes: 0,
            snap: None,
            staged: None,
            shown: false,
            show_rev: 0,
            wake: 0,
            live: false,
            pool_paced: false,
            pace_seen: 0.0,
            pending: Vec::new(),
            pending_since: None,
            pipes_settling: false,
            pipes_since: None,
            aspect: 1.0,
            rigged: false,
            parked: false,
            turn: Turn::default(),
        },
    );
}

/// `true` while the `WOW_PORTRAIT_TEST` debug bake owns the booths (read once).
fn test_mode(cached: &mut Option<bool>) -> bool {
    *cached.get_or_insert_with(|| std::env::var("WOW_PORTRAIT_TEST").is_ok_and(|s| !s.is_empty()))
}

/// Whether the debug bake hands the demand gate its say back (`WOW_PORTRAIT_TEST_GATE=1`).
///
/// By default the bake pins every booth camera on, because a bake exists to be looked at and the
/// gate would sleep most of the slots a frame after they land. That pinning also makes the bake
/// useless for measuring the gate itself: every camera renders every frame by construction, which
/// is the expensive case whatever the gate would have decided. Honouring the gate is how its real
/// behaviour gets measured with no server — the one load the gate is there to bound (a screenful
/// of baked panes) is exactly what this bake can build on the login screen.
fn test_gate_honored() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("WOW_PORTRAIT_TEST_GATE").is_some())
}

/// benilla's `UNIT_MODEL_CHANGED` for the producers that are not a change of dress; a body pane
/// re-takes its snapshot when it moves ([`SnapKey`]).
///
/// - The manual sheath ceremony: `ToggleSheath` passes `bInstant = 0`, and the clip's
///   `$SHL`/`$SHR` event marks the unit (`0x611b60` → `0x5ffb10`, mark at `0x5ffbbe`). A snap
///   sheath change (combat auto-draw) reaches the queue only through the enchant-gated `0x5eed50`.
/// - An item glow landing: not the reference's, whose widget duplicates a finished model.
#[derive(Component, Default, Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct ModelRevision(pub(crate) u32);

/// Bump [`ModelRevision`] for every unit one of its producers fired on this frame.
fn bump_model_revision(
    mut commands: Commands,
    mut swaps: MessageReader<crate::creature_anim::SheathSwapMessage>,
    glows: Query<&benilla_world::model_fade::ParentModel, Added<crate::entities::ItemGlowAttached>>,
    revs: Query<&ModelRevision>,
) {
    let mut bumped = <bevy::platform::collections::HashSet<Entity>>::default();
    let units = swaps
        .read()
        .map(|m| m.entity)
        // A glow's root is chained to its wearer, the unit that gained geometry.
        .chain(glows.iter().map(|p| p.0));
    for unit in units {
        if !bumped.insert(unit) {
            continue;
        }
        let next = revs.get(unit).map_or(0, |r| r.0).wrapping_add(1);
        commands.entity(unit).try_insert(ModelRevision(next));
    }
}

/// The attach ids the sheath lane owns: the shield's forearm, the hands, the sheath points and the
/// shield's back slot. A stowed ranged weapon (`0x611770`), a melee weapon with `SheatheType` 0 and
/// the worn quiver (`0x1a`) render nothing; [`SnapKey`] ignores the whole lane.
fn sheath_lane(attach: Option<u16>) -> bool {
    matches!(attach, Some(0..=2 | 26..=28 | 30..=33))
}

/// What a body pane re-takes its snapshot on. A `<PlayerModel>` duplicates the unit's `CM2Model`
/// once (`0x5059a0` → `0x707400`, which releases the source) and re-takes it on four things:
///
/// 1. The pane becoming visible ([`Self::show`]): the show override `0x505d00` re-duplicates on
///    every hidden-to-visible edge; `0x505ce0` destroys on hide.
/// 2. A change of dress ([`Self::dress`], [`Self::stable`]): `UNIT_MODEL_CHANGED`, fired only at
///    `0x524df1`, marked by equipping (`0x5e2810` → `0x5dee30`), a displayId change, a helm or
///    cloak toggle and an enchant; not by nocked ammo (`0x60ba30`) or combat.
/// 3. A model event ([`Self::rev`], [`ModelRevision`]).
/// 4. A resize ([`Self::aspect_bits`]): `DISPLAY_SIZE_CHANGED` → `RefreshUnit()`.
#[derive(PartialEq, Eq)]
struct SnapKey {
    /// A different body is a different `SetUnit`.
    unit: Entity,
    /// The mirrored geometry outside [`sheath_lane`]. The body's armour composite is shared by
    /// pointer in the reference, so a re-blit reaches an open doll.
    stable: Vec<(AssetId<Mesh>, AssetId<WowModelMaterial>)>,
    stable_fx: Vec<(u16, [u32; 3], usize)>,
    /// The weapon slots, resolved above the placement gate: sheath state can decide whether an
    /// item exists at all.
    dress: Option<crate::entities::DressKey>,
    rev: u32,
    show: u32,
    aspect_bits: u32,
    /// The raw camera index the pane frames through: `SetCamera` moves it (`0x76cec0` writes the
    /// same `+0x31c` slot `SetUnit`'s load did), and the aim happens inside the bake.
    camera: i32,
}

impl SnapKey {
    /// The key for `unit`'s pane this frame.
    #[allow(clippy::too_many_arguments)]
    fn build(
        unit: Entity,
        parts: &[&PortraitPart],
        riders: &[&PortraitRider],
        billboards: &[&PortraitBillboard],
        effects: &[&PortraitEffects],
        dress: Option<crate::entities::DressKey>,
        rev: u32,
        show: u32,
        aspect: f32,
        camera: i32,
    ) -> Self {
        // Sorted, so sibling order cannot move the key.
        let mut stable: Vec<(AssetId<Mesh>, AssetId<WowModelMaterial>)> = parts
            .iter()
            .map(|p| (p.static_mesh.id(), p.material.id()))
            .chain(
                riders
                    .iter()
                    .filter(|r| !sheath_lane(r.attach))
                    .map(|r| (r.static_mesh.id(), r.material.id())),
            )
            .chain(
                billboards
                    .iter()
                    .filter(|b| !sheath_lane(b.attach))
                    .map(|b| (b.mesh.id(), b.material.id())),
            )
            .collect();
        stable.sort_unstable();
        let mut stable_fx: Vec<(u16, [u32; 3], usize)> = effects
            .iter()
            .filter(|f| !sheath_lane(f.attach))
            .map(|e| {
                (
                    e.bone,
                    e.offset.to_array().map(f32::to_bits),
                    e.emitters.len(),
                )
            })
            .collect();
        stable_fx.sort_unstable();
        SnapKey {
            unit,
            stable,
            stable_fx,
            dress,
            rev,
            show,
            aspect_bits: aspect.to_bits(),
            camera,
        }
    }
}

/// The reference's attach reset: does `0x47a230` detach a sub-model at this attachment id from a
/// widget's duplicate (`0x707400`/`0x70ea00`; the paper doll via `0x5059a0`, the round portrait
/// via `0x525261`)? It cuts `0xf`–`0x19`, `0x1d`, `0x22` and `0x23` (the nocked arrow) and keeps
/// the hands, the sheath family and the worn slots.
fn attach_reset(attach: Option<u16>) -> bool {
    matches!(attach, Some(0xf..=0x19 | 0x1d | 0x22 | 0x23))
}

/// The reference's hand grip for a widget's duplicate, `[right, left]`, from attachment occupancy
/// after the reset (`0x5059a0`: attachment 2 closes hand 1, attachment 1 closes hand 0).
fn hand_grip(
    riders: &[&PortraitRider],
    billboards: &[&PortraitBillboard],
    effects: &[&PortraitEffects],
) -> [bool; 2] {
    // A wand can be a camera-facing batch and emitters alone, so probe every lane.
    let occupied = |id: u16| {
        riders.iter().any(|r| r.attach == Some(id))
            || billboards.iter().any(|b| b.attach == Some(id))
            || effects.iter().any(|f| f.attach == Some(id))
    };
    [
        occupied(crate::entities::attach_id::HAND_RIGHT),
        occupied(crate::entities::attach_id::HAND_LEFT),
    ]
}

/// The queries that read a unit's dressed look, sharing one descendants walk.
#[derive(SystemParam)]
struct DressedLook<'w, 's> {
    children: Query<'w, 's, &'static Children>,
    parts: Query<'w, 's, &'static PortraitPart>,
    riders: Query<'w, 's, &'static PortraitRider>,
    billboards: Query<'w, 's, &'static PortraitBillboard>,
    effects: Query<'w, 's, &'static PortraitEffects>,
    mounts: Query<'w, 's, (), With<crate::entities::mount::MountBody>>,
    /// The re-snapshot inputs not on the mirrored tree ([`SnapKey`]).
    dress: Query<'w, 's, &'static crate::entities::DressKey>,
    revs: Query<'w, 's, &'static ModelRevision>,
    stand_in: Query<'w, 's, &'static PortraitStandIn>,
}

impl DressedLook<'_, '_> {
    /// Walk `unit`'s descendants once; empty while the model loads. A mount's parts and `Body`
    /// cards are pruned (`Model:SetUnit` binds the player), but riders, item cards and effects
    /// are kept: mounted, the rider's joints re-root inside the mount subtree.
    fn collect(
        &self,
        unit: Entity,
    ) -> (
        Vec<&PortraitPart>,
        Vec<&PortraitRider>,
        Vec<&PortraitBillboard>,
        Vec<&PortraitEffects>,
    ) {
        let mut parts = Vec::new();
        let mut riders = Vec::new();
        let mut billboards = Vec::new();
        let mut effects = Vec::new();
        let mut stack: Vec<(Entity, bool)> = vec![(unit, false)];
        while let Some((e, mut in_mount)) = stack.pop() {
            in_mount |= self.mounts.contains(e);
            if !in_mount {
                if let Ok(p) = self.parts.get(e) {
                    parts.push(p);
                }
            }
            if let Ok(r) = self.riders.get(e) {
                if !attach_reset(r.attach) {
                    riders.push(r);
                }
            }
            if let Ok(b) = self.billboards.get(e) {
                if (!in_mount || b.seat != PortraitSeat::Body) && !attach_reset(b.attach) {
                    billboards.push(b);
                }
            }
            // Never pruned: every publisher is an item's model.
            if let Ok(fx) = self.effects.get(e) {
                if !attach_reset(fx.attach) {
                    effects.push(fx);
                }
            }
            if let Ok(c) = self.children.get(e) {
                stack.extend(c.iter().map(|child| (child, in_mount)));
            }
        }
        (parts, riders, billboards, effects)
    }

    fn stand_in_display(&self, unit: Entity) -> Option<u32> {
        self.stand_in.get(unit).ok().map(|s| s.0)
    }

    fn snapshot_inputs(&self, unit: Entity) -> (Option<crate::entities::DressKey>, u32) {
        (
            self.dress.get(unit).ok().copied(),
            self.revs.get(unit).map_or(0, |r| r.0),
        )
    }
}

/// Each frame, mirror each slot's unit's dressed look into its booth whenever it changes; a unit
/// whose model has not attached shows a 2D stand-in, where the reference shows blank (`0x519fcc`).
fn sync_portraits(
    mut commands: Commands,
    mut booths: ResMut<Booths>,
    mut portraits: ResMut<PortraitImages>,
    mut booth_light: ResMut<BoothLight>,
    creatures: Option<Res<Creatures>>,
    selection: Res<Selection>,
    self_q: Query<Entity, With<SelfPlayer>>,
    ent_q: Query<&NetEntity>,
    stores_q: Query<&crate::net::ObjectStore>,
    look: DressedLook,
    mut wow_mats: ResMut<Assets<WowModelMaterial>>,
    mut env_cache: Local<Option<bool>>,
    mut cams: Query<(&BoothCam, &mut Transform, &mut Projection)>,
    anim_data: Option<Res<crate::creature_anim::AnimData>>,
    interact_npc: Res<crate::ui_session::InteractNpc>,
    mut party: PartyBooths,
) {
    if test_mode(&mut env_cache) {
        return; // the test bake owns the booths
    }
    for token in SLOTS {
        // A unit the object manager does not hold draws the 2D stand-in (`0x525ba0`), not the
        // blank, which is for a model not ready (`0x519fcc`); `unseen` carries that art.
        let mut unseen: Option<String> = None;
        let mut occupant: Option<u64> = None;
        let unit: Option<Entity> = match token {
            "player" => self_q.single().ok(),
            "target" => selection.target,
            // Gated on the UI drawing the slot: its frame ships hidden (`SHOW_TARGET_OF_TARGET`
            // defaults to `"0"`), and ungated it would re-bake on every target switch.
            "targettarget" => party
                .panes
                .0
                .contains_key("targettarget")
                .then(|| {
                    selection
                        .target
                        .and_then(|e| stores_q.get(e).ok())
                        .and_then(|s| s.0.unit_target())
                        .filter(|g| *g != 0)
                        .and_then(|g| party.index.0.get(&g).copied())
                })
                .flatten(),
            "pet" => {
                let guid = party.pet_bar.spells.pet_guid;
                let entity = (guid != 0)
                    .then(|| party.index.0.get(&guid))
                    .flatten()
                    .copied();
                if entity.is_none() && guid != 0 {
                    unseen = Some(creature_temporary_portrait());
                }
                entity
            }
            "npc" => interact_npc.0,
            // Out of range, the stand-in's race and sex come from the name cache.
            tok => {
                let member = tok
                    .strip_prefix("party")
                    .and_then(|n| n.parse::<usize>().ok())
                    .and_then(|n| party.roster.party_slots().nth(n - 1));
                // The key the handover files under and the cache probe uses.
                occupant = member.map(|m| m.guid);
                let entity = member.and_then(|m| party.index.0.get(&m.guid)).copied();
                if entity.is_none() {
                    unseen = member.map(|m| {
                        let traits = party.names.player_traits(m.guid);
                        player_temporary_portrait(
                            traits.map(|(race, _, _)| race),
                            traits.map(|(_, _, sex)| sex),
                        )
                    });
                }
                entity
            }
        };
        let Some(booth) = booths.0.get_mut(token) else {
            continue;
        };
        let Some(unit) = unit else {
            // The bake handover: the target holds the standing face, so it moves into the guid
            // cache and the booth gets a fresh one; the UI keeps the same handle, the reference's
            // "bind the cached bake" (`0x525c36`). Only a settled bake: a half-drawn one would
            // freeze.
            if let Some(guid) = booth.baked_guid.filter(|_| {
                booth.baked.is_some()
                    && booth.wake == 0
                    && booth.pending.is_empty()
                    && !booth.pipes_settling
            }) {
                let fresh = party.images.add(new_target_image(PORTRAIT_SIZE));
                for (cam, mut target) in &mut party.targets {
                    if cam.0 == *token {
                        *target = RenderTarget::Image(fresh.clone().into());
                    }
                }
                party
                    .bakes
                    .store(guid, std::mem::replace(&mut booth.target, fresh));
            }
            booth.baked_guid = None;
            // No unit: empty the booth.
            if booth.baked.is_some() {
                commands.entity(booth.root).despawn_related::<Children>();
                booth.baked = None;
                // Render the emptied stage, so the target holds the backdrop.
                booth.wake = BOOTH_SETTLE_FRAMES;
                booth.pending.clear();
                // The root's rig state needs its own strip.
                clear_booth_rig(&mut commands, booth.root);
                booth.rigged = false;
                booth.parked = false;
            }
            // No object: the cached bake on a hit, the 2D stand-in on a miss (`0x525ba0`).
            let src = match unseen {
                Some(file) => occupant
                    .and_then(|g| party.bakes.get(g))
                    .map_or(PortraitSource::File(file), PortraitSource::Live),
                None => PortraitSource::Live(booth.target.clone()),
            };
            if portraits.0.get(token) != Some(&src) {
                portraits.0.insert(token.to_string(), src);
            }
            continue;
        };
        let (parts, riders, billboards, effects) = look.collect(unit);
        if parts.is_empty() {
            // Not attached yet: a 2D stand-in. The reference blanks the widget (`0x519fcc`) and
            // re-bakes once the model is ready.
            let file = temporary_portrait(ent_q.get(unit).ok(), stores_q.get(unit).ok());
            let src = PortraitSource::File(file);
            if portraits.0.get(token) != Some(&src) {
                portraits.0.insert(token.to_string(), src);
            }
            continue;
        }
        let key = LookKey::build(&parts, &riders, &billboards, &effects);
        // A changed occupant re-bakes even at an identical look, or the handover files one
        // member's face under another's guid.
        if booth.baked.as_ref() != Some(&key) || booth.baked_guid != occupant {
            let display_id = ent_q.get(unit).ok().and_then(|n| n.display_id);
            // Resolve the anchors before any teardown; a still-loading display waits.
            let Some(anchors) = booth_anchors(creatures.as_deref(), display_id) else {
                booth.wake = booth.wake.max(BOOTH_SETTLE_FRAMES);
                log_bake(
                    token,
                    "wait-anchors",
                    &parts,
                    &riders,
                    &billboards,
                    &effects,
                );
                continue;
            };
            let rig = creatures
                .as_deref()
                .zip(display_id)
                .and_then(|(c, d)| c.display_rig(d));
            let booth_parts: Vec<BoothPart> = parts
                .iter()
                .map(|p| BoothPart {
                    skinned: p.skinned_mesh.clone(),
                    static_mesh: p.static_mesh.clone(),
                    material: booth_light.studio.variant(&p.material, &mut wow_mats),
                    // `None`: a mirrored part does not carry the batch's alpha loops.
                    alpha_anim: None,
                    twins: BoothTwins::default(),
                    mat_anim: false,
                })
                .collect();
            let booth_riders: Vec<BoothRider> = riders
                .iter()
                .map(|r| BoothRider {
                    mesh: r.static_mesh.clone(),
                    material: booth_light.studio.variant(&r.material, &mut wow_mats),
                    bone: r.bone,
                    offset: r.offset,
                    twins: BoothTwins::default(),
                })
                .collect();
            let booth_billboards: Vec<BoothBillboardSpec> = billboards
                .iter()
                .map(|b| BoothBillboardSpec {
                    mesh: b.mesh.clone(),
                    material: booth_light.studio.variant(&b.material, &mut wow_mats),
                    bone: b.bone,
                    offset: b.seat.offset(),
                    kind: b.kind,
                    twins: BoothTwins::default(),
                })
                .collect();
            // A source material was not resident, so a twin is the world one; retry next frame.
            if booth_light.studio.take_unready() {
                booth.wake = booth.wake.max(BOOTH_SETTLE_FRAMES);
                continue;
            }
            commands.entity(booth.root).despawn_related::<Children>();
            let booth_rig = spawn_booth_model(
                &mut commands,
                &mut party.palettes,
                booth.root,
                booth.layer.clone(),
                &booth_parts,
                &booth_riders,
                rig.as_ref().and_then(|r| {
                    r.inverse_bindposes
                        .as_ref()
                        .map(|ibp| (r.skeleton, ibp, r.animations))
                }),
                anim_data.as_deref().map(|a| &a.0),
                BoothMotion::Frozen,
                // Open hands: the reference's portrait bake (`0x524f60`) runs the attach reset but,
                // unlike `0x5059a0`, never probes the hand points or calls `0x479660`.
                [false, false],
                &booth_billboards,
                BoothInstance::default(),
            );
            // A frozen still re-evaluates its pose each frame, so the park matters most here.
            booth.rigged = booth_rig.rigged();
            booth_rig.finish(&mut commands);
            booth.parked = false;
            // No emitters: the round portrait is a one-shot bake (`0x524f60`, one `0x707680` draw),
            // and a fresh particle pool contributes nothing to one frame.
            log_frame(token, &anchors, &frame(&anchors).0);
            aim(&mut cams, token, &frame(&anchors));
            log_bake(token, "bake", &parts, &riders, &billboards, &effects);
            wake_booth(
                booth,
                &wow_mats,
                booth_parts
                    .iter()
                    .map(|p| &p.material)
                    .chain(booth_riders.iter().map(|r| &r.material))
                    .chain(booth_billboards.iter().map(|b| &b.material)),
            );
            booth.baked = Some(key);
            booth.baked_guid = occupant;
        }
        let live = PortraitSource::Live(booth.target.clone());
        if portraits.0.get(token) != Some(&live) {
            portraits.0.insert(token.to_string(), live);
        }
    }
}

/// The stable pane's stand-in subject ([`PortraitStandIn`]), keyed on the display: two pets that
/// share one are the same model, as in the reference's cached branch.
#[derive(Resource, Default)]
struct StableStandIn {
    /// The stand-in, while one exists.
    entity: Option<Entity>,
    /// The display it was spawned for.
    display: Option<u32>,
    /// Its mirror children are up.
    built: bool,
}

/// Keep [`StableStandIn`] on the selected stabled pet, rebuilding it when the want changes.
fn sync_stable_standin(
    mut commands: Commands,
    stable: Res<StableBooth>,
    creatures: Option<Res<Creatures>>,
    mut state: ResMut<StableStandIn>,
) {
    // The live pet wins: the reference reaches the creature cache only after the GUID
    // resolve fails (`0x4cb9bc`).
    let want = stable.unit.is_none().then_some(stable.display_id).flatten();
    if state.display != want {
        if let Some(old) = state.entity.take() {
            commands.entity(old).despawn();
        }
        state.display = want;
        state.built = false;
        state.entity = want.map(|display| {
            commands
                .spawn((
                    PortraitStandIn(display),
                    // Hidden: the booth draws its own copies.
                    Transform::default(),
                    Visibility::Hidden,
                ))
                .id()
        });
    }
    if state.built {
        return;
    }
    let (Some(root), Some(disp), Some(creatures)) = (state.entity, want, creatures.as_deref())
    else {
        return;
    };
    // `None` while the display's model loads.
    let Some((parts, cards)) = creatures.display_mirror(disp) else {
        return;
    };
    let (n_parts, n_cards) = (parts.len(), cards.len());
    commands.entity(root).with_children(|kids| {
        for part in parts {
            kids.spawn((Transform::default(), Visibility::Inherited, part));
        }
        for card in cards {
            kids.spawn((Transform::default(), Visibility::Inherited, card));
        }
    });
    state.built = true;
    debug!(
        "stable booth: stand-in for display {disp} — {n_parts} part(s), {n_cards} camera-facing"
    );
}

/// Which window feeds each stock body pane, and the dynamic pool's guid lookup: one system param
/// so [`sync_body_booths`] stays under Bevy's 16-parameter ceiling.
#[derive(SystemParam)]
struct PaneSubjects<'w, 's> {
    self_q: Query<'w, 's, Entity, With<SelfPlayer>>,
    paperdoll: Res<'w, PaperDollBooth>,
    inspect: Res<'w, InspectBooth>,
    petdoll: Res<'w, PetDollBooth>,
    stable: Res<'w, StableBooth>,
    /// The stable pane's fallback subject, a bodiless stabled pet ([`sync_stable_standin`]).
    stand_in: Res<'w, StableStandIn>,
    /// The dynamic pool's claims, written by the UI extract.
    unit_panes: Res<'w, UnitPaneBooths>,
    /// Guid to entity, for a pooled pane's subject: the extract hands over a GUID, because the
    /// unit-token grammar lives in the VM and only the VM should own it.
    index: Res<'w, crate::net::GuidIndex>,
    /// Each pooled pane's assembled try-on look, when it has one
    /// ([`crate::entities::attach::build_pane_previews`]). Grouped here rather than taken as its
    /// own system param because `sync_body_booths` is at bevy's parameter-tuple limit, and this
    /// belongs with the claims it is keyed by.
    bakes: Res<'w, dressup::DressUpBakes>,
}

/// Each frame, bake every `<PlayerModel>` pane's subject into its booth.
///
/// One system for all of them, not one per pane: each body-pane sync was an identical wrapper
/// around [`sync_body_booth`] holding the same `Commands`, `Booths`, `PortraitImages`, booth
/// camera `Transform` and material store, so four of them cost four copies of the same ~130
/// undeclared-order pairs against everything else that touches a `Transform`
/// (`game_plugins::UPDATE_ACTIONABLE_CEILING`). Folding them — and the dynamic pool with them —
/// leaves one set.
///
/// The stock panes are driven first, in the order their chain ran them, then the dynamic pool
/// ([`UnitPaneBooths`]): a slot with no claim is handed `None`, which empties its booth.
fn sync_body_booths(
    mut commands: Commands,
    mut booths: ResMut<Booths>,
    mut portraits: ResMut<PortraitImages>,
    mut booth_light: ResMut<BoothLight>,
    creatures: Option<Res<Creatures>>,
    ent_q: Query<&NetEntity>,
    look: DressedLook,
    subjects: PaneSubjects,
    mut palettes: ResMut<benilla_world::rig_palette::RigPalettes>,
    mut wow_mats: ResMut<Assets<WowModelMaterial>>,
    mut env_cache: Local<Option<bool>>,
    // The applied root pose per slot ([`RootPose`]), which a resize or a `SetPosition`
    // re-latches without a re-bake; `None` is a booth with nothing posed in it.
    mut last_pose: Local<HashMap<&'static str, Option<RootPose>>>,
    mut cams: Query<(&BoothCam, &mut Transform, &mut Projection)>,
    framing_in: BoothFraming,
    anim_data: Option<Res<crate::creature_anim::AnimData>>,
    // The last reason each pooled slot drew what it drew, so `WOW_BOOTH_LOG` prints one line per
    // change instead of one a frame.
    mut pane_source: Local<HashMap<&'static str, &'static str>>,
) {
    if test_mode(&mut env_cache) {
        return; // the test bake owns the booths
    }
    // The four stock window panes: full-body, live, framed through the characterinfo camera.
    let stock: [(&'static str, Option<Entity>, f32); 4] = [
        (
            PAPERDOLL_SLOT,
            subjects.self_q.single().ok(),
            subjects.paperdoll.yaw,
        ),
        (INSPECT_SLOT, subjects.inspect.unit, subjects.inspect.yaw),
        (PETDOLL_SLOT, subjects.petdoll.unit, subjects.petdoll.yaw),
        (
            STABLE_SLOT,
            subjects.stable.unit.or(subjects.stand_in.entity),
            subjects.stable.yaw,
        ),
    ];
    for (slot, unit, yaw) in stock {
        sync_body_booth(
            &mut palettes,
            slot,
            unit,
            yaw,
            benilla_ui::widget::PANE_UNIT_CAMERA,
            pane_life(slot),
            last_pose.entry(slot).or_default(),
            framing_in.gx.0,
            &mut commands,
            &mut booths,
            &mut portraits,
            &mut booth_light,
            creatures.as_deref(),
            &ent_q,
            &look,
            &mut wow_mats,
            &mut cams,
            anim_data.as_deref(),
            &framing_in.panes,
            &framing_in.positions,
        );
    }
    // The dynamic pool: an addon's own pane, through the camera it asked for, animating at the
    // pool's shared render rate ([`PaneLife::Paced`]).
    for (i, slot) in UNIT_PANE_SLOTS.iter().enumerate() {
        let claim = subjects.unit_panes.slots[i];
        let unit = claim.and_then(|c| subjects.index.0.get(&c.subject.guid).copied());
        let camera = claim.map_or(benilla_ui::widget::PANE_UNIT_CAMERA, |c| c.subject.camera);
        let yaw = claim.map_or(0.0, |c| c.facing);
        // A pane that has been dressed draws its **own** look, not a mirror of the live player.
        //
        // The shop builds a `DressUpModel` per card and calls `SetUnit("player")`, `Undress()` and
        // `TryOn(itemid)` on each, so every card is a different look on the same body. The mirror
        // path below can only ever show what the player is actually wearing, which is why a page of
        // cards used to be a page of the same character and the Fashion tab could not show an item
        // on you. When `build_pane_previews` has assembled this pane's look, stage that instead.
        // Why this slot draws what it draws, logged under `WOW_BOOTH_LOG` and only when it
        // changes. A pooled pane that falls through to the mirror shows the live player, and on a
        // page of cards that is indistinguishable by eye from the per-pane dress-up never having
        // run at all — so the one thing the log has to say is *which* of the three it is.
        let mut why = match claim {
            None => "idle: no pane claims this slot",
            Some(c) => match subjects.bakes.by_pane.get(&c.pane) {
                None => "mirror: no bake (its room is closed, or it has not assembled yet)",
                Some(bake) if bake.parts.is_empty() => "mirror: the bake assembled to no parts",
                Some(_) => "staged: its own look",
            },
        };
        if let Some((pane, staged)) = claim
            .map(|c| c.pane)
            .and_then(|pane| subjects.bakes.by_pane.get(&pane).map(|bake| (pane, bake)))
            .filter(|(_, bake)| !bake.parts.is_empty())
        {
            if stage_pane_look(
                slot,
                pane,
                staged,
                camera,
                yaw,
                framing_in.gx.0,
                &mut commands,
                &mut booths,
                &mut booth_light,
                creatures.as_deref(),
                &mut wow_mats,
                &mut palettes,
                &mut cams,
                anim_data.as_deref(),
                &framing_in.panes,
                &framing_in.positions,
                last_pose.entry(slot).or_default(),
            ) {
                log_pane_source(slot, claim.map(|c| c.pane), why, &mut pane_source);
                continue;
            }
            // Not ready (a material or the rig is still loading): fall through to the mirror for
            // this frame rather than leaving the pane blank, and restage when it lands.
            why = "mirror: the bake's rig or a material is still loading";
        }
        log_pane_source(slot, claim.map(|c| c.pane), why, &mut pane_source);
        sync_body_booth(
            &mut palettes,
            slot,
            unit,
            yaw,
            camera,
            pane_life(slot),
            last_pose.entry(slot).or_default(),
            framing_in.gx.0,
            &mut commands,
            &mut booths,
            &mut portraits,
            &mut booth_light,
            creatures.as_deref(),
            &ent_q,
            &look,
            &mut wow_mats,
            &mut cams,
            anim_data.as_deref(),
            &framing_in.panes,
            &framing_in.positions,
        );
    }
}

/// `WOW_BOOTH_LOG=1`: one line whenever a pooled slot changes where its character comes from.
fn log_pane_source(
    slot: &'static str,
    pane: Option<benilla_ui::widget::FrameHandle>,
    why: &'static str,
    seen: &mut HashMap<&'static str, &'static str>,
) {
    if !booth_log() || seen.insert(slot, why) == Some(why) {
        return;
    }
    eprintln!("[booth] pane source slot={slot} pane={pane:?} {why}");
}

/// Does the booth have to be rebuilt for this pane's bake?
///
/// Keyed on the **pane and** the revision, never the revision alone: every pane numbers its own
/// bakes from 1, so a slot handed from one pane to another meets a fresh pane at revision 1 while
/// the booth still holds 1. Comparing numbers alone read that as "already current" and kept the
/// previous pane's character, which is how a shop page came to show one look wearing everything.
fn needs_restage(
    staged: Option<(benilla_ui::widget::FrameHandle, u64)>,
    pane: benilla_ui::widget::FrameHandle,
    revision: u64,
    had_aspect: f32,
    aspect: f32,
) -> bool {
    staged != Some((pane, revision)) || had_aspect != aspect
}

/// The pose a pane's model root carries: the widget's own `T(pos) · R(facing) · S(s)`
/// (`0x76d1a0`), latched per slot so a frame that moves none of the three writes no transform and
/// wakes no camera.
///
/// One type for the three because they are one transform, and because the latch has to carry all
/// of it: keyed on `(yaw, scale)` alone, a frame that only moved the model would compare equal
/// and write nothing, so Tmog's wheel would zoom once and then stop.
#[derive(Clone, Copy, PartialEq, Debug)]
struct RootPose {
    /// `SetFacing`/`SetRotation`'s radians, about the model's up axis.
    yaw: f32,
    /// [`framing::pane_root_scale_at`], the renormalizer — not `SetModelScale`.
    scale: f32,
    /// [`PanePositions`]: `SetPosition · layoutScale`, bevy's axes.
    pos: Vec3,
}

/// The translation `slot`'s root should carry: this frame's publish, else the one it already has.
///
/// A pane that is not drawn publishes nothing, and that must not read as "back to the origin" —
/// it would re-pose and wake the camera on the frame a window closes, and again on the frame it
/// opens. The aspect latches into [`Booth::aspect`] for the same reason; the applied pose is this
/// one's latch, so it needs no field.
fn pane_position(positions: &PanePositions, slot: &str, last_pose: Option<RootPose>) -> Vec3 {
    positions
        .0
        .get(slot)
        .copied()
        .or(last_pose.map(|p| p.pos))
        .unwrap_or(Vec3::ZERO)
}

/// Put `pose` on the booth's model root, unless it already holds it; `force` writes regardless,
/// for a bake whose root was just rebuilt from nothing.
///
/// bevy composes a `Transform` as `T·R·S`, which is the reference's product order: the translate
/// is in model units and is **not** multiplied by the scale.
fn pose_booth_root(
    commands: &mut Commands,
    booth: &mut Booth,
    slot: &str,
    pose: RootPose,
    last_pose: &mut Option<RootPose>,
    force: bool,
) {
    if !force && *last_pose == Some(pose) {
        return;
    }
    commands.entity(booth.root).insert(
        Transform::from_translation(pose.pos)
            .with_rotation(Quat::from_rotation_y(pose.yaw))
            .with_scale(Vec3::splat(pose.scale)),
    );
    *last_pose = Some(pose);
    booth.wake = booth.wake.max(BOOTH_SETTLE_FRAMES);
    if booth_log() {
        eprintln!(
            "[booth] pane pose slot={slot} yaw={:.3} scale={:.3} pos=[{:.3}, {:.3}, {:.3}]",
            pose.yaw, pose.scale, pose.pos.x, pose.pos.y, pose.pos.z
        );
    }
}

/// Stage a pooled pane's own assembled look into its booth, framed and turned like the mirrored
/// path frames and turns one. `true` when the booth now holds this bake — including when it
/// already did and there was nothing to do.
///
/// `false` means the rig or a material has not landed and the caller should mirror for this frame;
/// the latch is left alone, so the next frame tries again.
#[allow(clippy::too_many_arguments)]
fn stage_pane_look(
    slot: &'static str,
    pane: benilla_ui::widget::FrameHandle,
    bake: &dressup::DressUpBake,
    camera: i32,
    yaw: f32,
    display_aspect: f32,
    commands: &mut Commands,
    booths: &mut Booths,
    booth_light: &mut BoothLight,
    creatures: Option<&Creatures>,
    wow_mats: &mut Assets<WowModelMaterial>,
    palettes: &mut benilla_world::rig_palette::RigPalettes,
    cams: &mut Query<(&BoothCam, &mut Transform, &mut Projection)>,
    anim_data: Option<&crate::creature_anim::AnimData>,
    panes: &BoothPanes,
    positions: &PanePositions,
    last_pose: &mut Option<RootPose>,
) -> bool {
    let Some(creatures) = creatures else {
        return false;
    };
    let Some(booth) = booths.0.get_mut(slot) else {
        return false;
    };
    let aspect = panes.0.get(slot).copied().unwrap_or(booth.aspect);
    let fresh = needs_restage(booth.staged, pane, bake.revision, booth.aspect, aspect);
    let Some(anchors) = booth_anchors(Some(creatures), Some(bake.display_id)) else {
        booth.wake = booth.wake.max(BOOTH_SETTLE_FRAMES);
        return false;
    };
    if fresh {
        if dressup::stage_assembled_bake(
            commands,
            booth,
            bake,
            booth_light,
            wow_mats,
            palettes,
            creatures,
            anim_data.map(|a| &a.0),
        )
        .is_none()
        {
            return false;
        }
        booth.aspect = aspect;
        booth.staged = Some((pane, bake.revision));
        if booth_log() {
            eprintln!(
                "[booth] pane stage slot={slot} pane={pane:?} rev={} display={} parts={} \
                 aspect={aspect:.4}",
                bake.revision,
                bake.display_id,
                bake.parts.len(),
            );
        }
        // The mirrored path keys on `snap`; clearing it means a pane that stops being dressed
        // (its room closed) rebuilds from the live unit instead of keeping this bake forever.
        booth.snap = None;
        booth.baked = None;
        booth.baked_guid = None;
        *last_pose = None;
        log_frame(
            slot,
            &anchors,
            &framing::pane_frame_at(&anchors, aspect, camera).0,
        );
    }
    aim(
        cams,
        slot,
        &framing::pane_frame_at(&anchors, aspect, camera),
    );
    // The root, as [`sync_body_booth`] applies it: turn, scale and position latched together,
    // because they are one transform and the scale moves on a resize.
    let pose = RootPose {
        yaw,
        scale: framing::pane_root_scale_at(&anchors, display_aspect, camera),
        pos: pane_position(positions, slot, *last_pose),
    };
    pose_booth_root(commands, booth, slot, pose, last_pose, false);
    true
}

/// How a pane booth runs. Both arms animate — a `<PlayerModel>` is a live model (`0x76d680`),
/// which is the whole point of the widget — and they differ only in how often the bake is
/// re-rendered and whether the worn items' emitters come with it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PaneLife {
    /// The reference's `<PlayerModel>` exactly: animating, carrying the worn items' emitters, and
    /// rendered every frame its pane is drawn (half-rate under `boothHalfRate`, [`PaneRate`]).
    /// The four stock window panes, each of which is on screen only while its window is open.
    Live,
    /// Animating, but re-rendered at a bounded rate the whole pool shares
    /// ([`PaneRate::pool_period`]) instead of every frame, and with no item emitters: the pooled
    /// dynamic unit panes ([`UnitPaneBooths`]), which are on screen for the whole session and of
    /// which there can be eight.
    ///
    /// Between its renders the camera sleeps and [`benilla_world::rig_anim::AnimParked`] holds
    /// the pose while the sequence clock keeps running, so each wake lands on the pose the
    /// absolute clock says — the clip plays at speed, sampled coarsely, never a slowed-down walk
    /// of it.
    ///
    /// Deviation, and the reason for it in one place: the reference drew one `<PlayerModel>` at a
    /// time *in the main pass*, so it cost a draw and no second view. Here every pane is its own
    /// off-screen camera, and an active camera is not cheap — bevy's `check_visibility` sweeps
    /// the whole visible population once per active view, then the render world extracts, queues
    /// and encodes a pass for it. Measured at 256² against a 14.9 k-entity outdoor scene
    /// (release, Ryzen 7 7800X3D / RX 7900 XTX): **38 µs of GPU, 117 µs of main-thread CPU and
    /// 462 µs of process CPU per camera-frame**, so eight of them every frame would be ~0.9 ms of
    /// main thread and ~3.7 ms of process CPU — a real frame-rate cost for a 36-point portrait
    /// box. Spending a *rate* instead makes the whole feature cost the same at 20 fps as at 300,
    /// and the same with one portrait up as with eight.
    Paced,
}

impl PaneLife {
    /// How the bake's Stand runs. Every pane animates: the widget is a live model (`0x76d680`),
    /// and a paced pane's coarseness lives in its render cadence, never in the clip's own clock —
    /// a portrait sampled at 7.5 Hz still breathes at the rate the artist authored, it is just
    /// seen in fewer frames.
    fn motion(self) -> BoothMotion {
        BoothMotion::Loop
    }

    /// Does the bake carry the worn items' emitters (a weapon's `ItemVisuals` glow)? Only a live
    /// pane: a paced one renders a frame at a time with its emitters frozen in between, which
    /// crawls a glow rather than running it, and through a unit frame's camera-0 bust an item is
    /// out of frame anyway.
    fn emitters(self) -> bool {
        self == PaneLife::Live
    }
}

/// How the booth behind a `<PlayerModel>` slot runs: a pooled dynamic unit pane is paced, every
/// stock window pane is the reference's live widget. The split is the slot's, not the caller's,
/// so the two loops in [`sync_body_booths`] cannot drift apart.
fn pane_life(slot: &str) -> PaneLife {
    if UNIT_PANE_SLOTS.contains(&slot) {
        PaneLife::Paced
    } else {
        PaneLife::Live
    }
}

/// Bake `unit`'s dressed look into the `slot` booth at `yaw`, framed through raw camera index
/// `camera`; `None` empties it. `unit` may be a [`PortraitStandIn`].
#[allow(clippy::too_many_arguments)]
fn sync_body_booth(
    palettes: &mut benilla_world::rig_palette::RigPalettes,
    slot: &str,
    unit: Option<Entity>,
    yaw: f32,
    camera: i32,
    life: PaneLife,
    last_pose: &mut Option<RootPose>,
    display_aspect: f32,
    commands: &mut Commands,
    booths: &mut Booths,
    portraits: &mut PortraitImages,
    booth_light: &mut BoothLight,
    creatures: Option<&Creatures>,
    ent_q: &Query<&NetEntity>,
    look: &DressedLook,
    wow_mats: &mut Assets<WowModelMaterial>,
    cams: &mut Query<(&BoothCam, &mut Transform, &mut Projection)>,
    anim_data: Option<&crate::creature_anim::AnimData>,
    panes: &BoothPanes,
    positions: &PanePositions,
) {
    let Some(booth) = booths.0.get_mut(slot) else {
        return;
    };
    // Reaching the mirror means this booth is no longer holding a pane's own bake, so the stage
    // latch has to say so. It is the mirror image of what [`stage_pane_look`] does on the way in,
    // where staging clears `snap`/`baked`.
    //
    // Leaving it set is a stale-latch bug with a delay fuse: a pane's bake lives only as long as
    // its room ([`crate::entities::attach::build_pane_previews`]) and every pane numbers its own
    // bakes **from 1**, so a pane whose window closes and reopens comes back at revision 1 — and
    // if the booth still claimed `(that pane, 1)` from its previous life, `needs_restage` read
    // "already current" and the window reopened showing whatever the mirror had left in the
    // booth. Clearing here can only ever cost one extra restage, which is the safe direction.
    booth.staged = None;
    // Latch the pane's aspect while it is drawn.
    let aspect = panes.0.get(slot).copied().unwrap_or(booth.aspect);
    // The show edge (`0x505d00`): `BoothPanes` publishes a slot exactly while its pane is drawn.
    let on_screen = panes.0.contains_key(slot);
    if on_screen && !booth.shown {
        booth.show_rev = booth.show_rev.wrapping_add(1);
    }
    booth.shown = on_screen;
    let live = PortraitSource::Live(booth.target.clone());
    if portraits.0.get(slot) != Some(&live) {
        portraits.0.insert(slot.to_string(), live);
    }
    let (parts, riders, billboards, effects) = match unit {
        Some(unit) => look.collect(unit),
        None => (Vec::new(), Vec::new(), Vec::new(), Vec::new()),
    };
    if parts.is_empty() {
        // Empty the booth and forget the applied yaw.
        if booth.snap.is_some() {
            commands.entity(booth.root).despawn_related::<Children>();
            booth.snap = None;
            *last_pose = None;
            // Render the emptied stage; with no emitters left it is not live, and with no rig
            // left there is nothing for the pacer to advance.
            booth.wake = BOOTH_SETTLE_FRAMES;
            booth.live = false;
            booth.pool_paced = false;
            booth.pending.clear();
            clear_booth_rig(commands, booth.root);
            booth.rigged = false;
            booth.parked = false;
        }
        return;
    }
    let unit = unit.expect("unit present — parts came from its descendants");
    let (dress, rev) = look.snapshot_inputs(unit);
    let key = SnapKey::build(
        unit,
        &parts,
        &riders,
        &billboards,
        &effects,
        dress,
        rev,
        booth.show_rev,
        aspect,
        camera,
    );
    // A stand-in carries its display on itself.
    let display_id = ent_q
        .get(unit)
        .ok()
        .and_then(|n| n.display_id)
        .or_else(|| look.stand_in_display(unit));
    // Anchors before any teardown; the root scale needs them on idle frames too.
    let anchors_now = booth_anchors(creatures, display_id);
    let model_scale = anchors_now.as_ref().map_or(1.0, |a| {
        framing::pane_root_scale_at(a, display_aspect, camera)
    });
    // The reference's re-`SetUnit` set (`SnapKey`), which a weapon draw is not in.
    let parts_changed = booth.snap.as_ref() != Some(&key);
    if parts_changed {
        booth.aspect = aspect;
        let Some(anchors) = anchors_now else {
            booth.wake = booth.wake.max(BOOTH_SETTLE_FRAMES);
            log_bake(slot, "wait-anchors", &parts, &riders, &billboards, &effects);
            return;
        };
        let rig = creatures
            .zip(display_id)
            .and_then(|(c, d)| c.display_rig(d));
        let booth_parts: Vec<BoothPart> = parts
            .iter()
            .map(|p| BoothPart {
                skinned: p.skinned_mesh.clone(),
                static_mesh: p.static_mesh.clone(),
                material: booth_light.pane.variant(&p.material, wow_mats),
                alpha_anim: None,
                twins: BoothTwins::default(),
                mat_anim: false,
            })
            .collect();
        let booth_riders: Vec<BoothRider> = riders
            .iter()
            .map(|r| BoothRider {
                mesh: r.static_mesh.clone(),
                material: booth_light.pane.variant(&r.material, wow_mats),
                bone: r.bone,
                offset: r.offset,
                twins: BoothTwins::default(),
            })
            .collect();
        let booth_billboards: Vec<BoothBillboardSpec> = billboards
            .iter()
            .map(|b| BoothBillboardSpec {
                mesh: b.mesh.clone(),
                material: booth_light.pane.variant(&b.material, wow_mats),
                bone: b.bone,
                offset: b.seat.offset(),
                kind: b.kind,
                twins: BoothTwins::default(),
            })
            .collect();
        // The worn items' effects, spawned after the model hands over the joints.
        let booth_effects: Vec<BoothEffects> = effects
            .iter()
            .map(|fx| BoothEffects {
                bone: fx.bone,
                offset: fx.offset,
                emitters: fx.emitters.clone(),
            })
            .collect();
        // Never latch a world-lane material into the pane.
        if booth_light.pane.take_unready() {
            booth.wake = booth.wake.max(BOOTH_SETTLE_FRAMES);
            return;
        }
        commands.entity(booth.root).despawn_related::<Children>();
        let mut booth_rig = spawn_booth_model(
            commands,
            palettes,
            booth.root,
            booth.layer.clone(),
            &booth_parts,
            &booth_riders,
            rig.as_ref().and_then(|r| {
                r.inverse_bindposes
                    .as_ref()
                    .map(|ibp| (r.skeleton, ibp, r.animations))
            }),
            anim_data.map(|a| &a.0),
            life.motion(),
            hand_grip(&riders, &billboards, &effects),
            &booth_billboards,
            BoothInstance::default(),
        );
        // Item effects: only the live window panes carry them. A paced pane renders a frame at a
        // time with its emitters frozen in between, which would crawl a glow instead of running
        // it; and through a unit frame's camera-0 bust an item's emitters are out of frame
        // anyway. The round portrait bake spawns none for the adjacent reason.
        if life.emitters() {
            spawn_booth_effects(
                commands,
                &mut booth_rig,
                &booth.layer,
                booth_light.pane.buffer.as_ref(),
                &booth_effects,
                BoothInstance::default(),
            );
        }
        booth.turn.rebaked();
        // Live, emitters or not: rendered every frame its pane is drawn. A paced pane instead
        // wakes for one frame per cadence tick ([`gate_booth_cameras`]) and sleeps between, the
        // target keeping the last render — and only with a rig, since a bake with no skeleton
        // cannot move and waking its camera would re-render the same pixels.
        booth.live = life == PaneLife::Live;
        booth.rigged = booth_rig.rigged();
        booth.pool_paced = life == PaneLife::Paced && booth.rigged;
        booth_rig.finish(commands);
        booth.parked = false;
        let cam_rig = framing::pane_frame_at(&anchors, aspect, camera);
        log_frame(slot, &anchors, &cam_rig.0);
        aim(cams, slot, &cam_rig);
        log_bake(slot, "bake", &parts, &riders, &billboards, &effects);
        wake_booth(
            booth,
            wow_mats,
            booth_parts
                .iter()
                .map(|p| &p.material)
                .chain(booth_riders.iter().map(|r| &r.material))
                .chain(booth_billboards.iter().map(|b| &b.material)),
        );
        booth.snap = Some(key);
    }
    // The model root: the widget's `T(pos)·R(facing)·S(s)`, all three latched together
    // ([`RootPose`]) — `s` (`framing::pane_root_scale`) moves on a resize, `pos` whenever the
    // pane calls `SetPosition`.
    //
    // The turn keys on the yaw alone, as `0x505bb0` picks the shuffle before storing the angle,
    // and compares the Lua-facing scalar the reference passes to `SetRotation`.
    if booth.turn.faced != Some(yaw) {
        if let Some(prev) = booth.turn.faced {
            booth.turn.spun = Some(booth::turn_shuffle(prev, yaw));
        }
        booth.turn.faced = Some(yaw);
    }
    let pose = RootPose {
        yaw,
        scale: model_scale,
        pos: pane_position(positions, slot, *last_pose),
    };
    pose_booth_root(commands, booth, slot, pose, last_pose, parts_changed);
}

/// What one frame owes a booth's pipeline settle ([`Booth::pipes_settling`]).
#[derive(PartialEq, Eq, Debug, Clone, Copy)]
enum PipeSettle {
    /// Variants are still building, and dropping draws: keep the camera awake.
    Hold,
    /// Drained: spend the settle on one final rendered frame.
    Spend,
    /// Idle, but the settle window has not drained, so the reading predates the bake.
    Idle,
    /// [`PIPELINE_SETTLING_SECS`] ran out: spend it anyway.
    Expired,
}

/// A bake's variants are queued by the render world a frame after the spawn and counted a frame
/// later, so `Spend` waits for the [`BOOTH_SETTLE_FRAMES`] window to drain.
fn pipe_settle(compiling: bool, wake_drained: bool, held_for: f64) -> PipeSettle {
    if held_for > PIPELINE_SETTLING_SECS {
        PipeSettle::Expired
    } else if compiling {
        PipeSettle::Hold
    } else if wake_drained {
        PipeSettle::Spend
    } else {
        PipeSettle::Idle
    }
}

/// The demand-render gate: a booth camera renders only for [`Booth::wake`] frames after a content
/// edge, while a texture or pipeline is pending, or while its content is live (the glue scene, a
/// drawn body pane), and throughout the warm pass, which compiles the booths' pipelines.
///
/// It is also where the pooled unit panes animate: a paced booth ([`Booth::pool_paced`]) is armed
/// for one frame per cadence tick ([`pace_due`]), which both renders it and lifts
/// [`benilla_world::rig_anim::AnimParked`] for that frame, so the wake lands on the pose the
/// absolute clock says. Running from here rather than from a system of its own is deliberate: the
/// wake field, the park marker and the camera flag are one state machine, and a second writer of
/// it would be a second undeclared order against everything this one already pairs with
/// (`game_plugins::UPDATE_ACTIONABLE_CEILING`).
fn gate_booth_cameras(
    mut commands: Commands,
    mut booths: ResMut<Booths>,
    preview: Res<GluePreview>,
    panes: Res<BoothPanes>,
    images: Res<Assets<Image>>,
    warm: Res<crate::pipe_warm::WarmPass>,
    cover: Res<crate::loading_screen::EntryCover>,
    pipes: Res<crate::pipe_warm::PipeWatch>,
    time: Res<Time<bevy::time::Real>>,
    mut cams: Query<(
        Entity,
        &BoothCam,
        &mut Camera,
        Has<benilla_world::particles::ViewThrottled>,
    )>,
    rate: Res<PaneRate>,
    frames: Res<bevy::diagnostic::FrameCount>,
    // `WOW_BOOTH_LOG` only: the marker's real state beside `booth.parked`.
    markers: Query<(), With<benilla_world::rig_anim::AnimParked>>,
    mut env_cache: Local<Option<bool>>,
) {
    // `test` here means "the bake pins this camera on", not "the bake is running": with
    // `WOW_PORTRAIT_TEST_GATE` the bake still owns the booths and the gate still decides.
    let test = test_mode(&mut env_cache) && !test_gate_honored();
    // Only once the loading cover is on the glass: the flip frame owes it a loading screen,
    // not fifteen booth passes.
    let warming = !warm.satisfied() && cover.presented();
    // The pool's render budget is shared between the panes actually drawn, so eight portraits
    // cost what one does ([`PaneRate::pool_period`]). Read once: `BoothPanes` is this frame's
    // drawn set, and every pool booth must take its slice of the same cadence.
    let pool_drawn: [bool; UNIT_PANE_SLOTS.len()] =
        std::array::from_fn(|i| panes.0.contains_key(UNIT_PANE_SLOTS[i]));
    let (pool_phase, pool_panes) = pool_pace_phases(pool_drawn);
    let pool_period = rate.pool_period(pool_panes);
    let wall = time.elapsed_secs_f64();
    for (cam_entity, BoothCam(token), mut cam, was_paced) in &mut cams {
        let Some(booth) = booths.0.get_mut(token.as_str()) else {
            continue;
        };
        let had_pending = !booth.pending.is_empty();
        booth.pending.retain(|h| !images.contains(h));
        if had_pending && booth.pending.is_empty() {
            booth.wake = booth.wake.max(1);
        }
        // Bound the hold: a texture that never lands must not keep the camera rendering.
        if booth.pending.is_empty() {
            booth.pending_since = None;
        } else {
            let now = time.elapsed_secs_f64();
            let since = *booth.pending_since.get_or_insert(now);
            if now - since > PENDING_LANDING_SECS {
                warn!(
                    "booth {}: {} texture(s) never landed after {PENDING_LANDING_SECS:.0}s — \
                     releasing the wake hold with the still as-is",
                    token.as_str(),
                    booth.pending.len(),
                );
                booth.pending.clear();
                booth.pending_since = None;
                booth.wake = booth.wake.max(1);
            }
        }
        // Judged only once the settle window drains, since the counters lag the bake by a frame.
        let settling = if booth.pipes_settling {
            let now = time.elapsed_secs_f64();
            let since = *booth.pipes_since.get_or_insert(now);
            match pipe_settle(pipes.compiling(), booth.wake == 0, now - since) {
                PipeSettle::Hold => true,
                PipeSettle::Idle => false,
                spent => {
                    if spent == PipeSettle::Expired {
                        warn!(
                            "booth {}: pipelines still compiling after \
                             {PIPELINE_SETTLING_SECS:.0}s — spending the settle with the still \
                             as-is",
                            token.as_str(),
                        );
                    }
                    booth.pipes_settling = false;
                    booth.wake = booth.wake.max(1);
                    false
                }
            }
        } else {
            booth.pipes_since = None;
            false
        };
        let live_scene = token.as_str() == GLUE_SLOT && preview.scene.is_some();
        // The glue screens publish no pane and stay on `live_scene`.
        let live_pane = booth.live && panes.0.contains_key(token.as_str());
        // The pool's cadence: one armed frame per tick while the pane is drawn, which is both the
        // render and the one frame the rig is unparked for. `pace_seen` is the previous test's
        // wall second, so a tick is an edge and a frame that spans several periods (a 20 fps
        // frame against a 7.5 Hz pane) still arms exactly once.
        //
        // One frame is enough, and that is the whole economy: this runs in `Update`, so the
        // unpark command applies before `PostUpdate`, where the pose evaluates, the joint worlds
        // finalize, the palette rows recompute and publish — and the render world uploads them in
        // the same frame's `PrepareResources`. `rig_anim`'s own `parked_rig_freezes_bones_only`
        // is the upstream witness that a single unparked step lands on the absolute-clock pose.
        // Even were a stage of that chain a frame late, the portrait would animate one tick
        // behind rather than freeze, because the clock never stopped.
        if let (true, Some(period), Some(i)) = (
            booth.pool_paced,
            pool_period,
            UNIT_PANE_SLOTS.iter().position(|s| *s == token.as_str()),
        ) {
            if pool_drawn[i] && pace_due(booth.pace_seen, wall, period, pool_phase[i]) {
                booth.wake = booth.wake.max(1);
            }
        }
        booth.pace_seen = wall;
        let active = test
            || warming
            || live_scene
            || live_pane
            || booth.wake > 0
            || !booth.pending.is_empty()
            || settling;
        // Half-rate (`PaneRate`): skip every other frame when only the live pane keeps this camera
        // up. `paced` marks the regime for the emitter lane (`ViewThrottled`), so a skipped render
        // is not read as a stopped scene.
        let paced = rate.half
            && live_pane
            && !(test || warming || live_scene)
            && booth.wake == 0
            && booth.pending.is_empty()
            && !settling;
        let throttled = paced && frames.0 % 2 == 1;
        let render = active && !throttled;
        if was_paced != paced {
            if paced {
                commands
                    .entity(cam_entity)
                    .insert(benilla_world::particles::ViewThrottled);
            } else {
                commands
                    .entity(cam_entity)
                    .remove::<benilla_world::particles::ViewThrottled>();
            }
        }
        // `WOW_BOOTH_LOG=1`: every activity flip and armed frame.
        static LOG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *LOG.get_or_init(|| std::env::var_os("WOW_BOOTH_LOG").is_some())
            && (cam.is_active != render || active)
        {
            eprintln!(
                "[booth] t={:7.2} {} active={} render={} wake={} pending={} settling={} \
                 marker={} paced={}{}",
                time.elapsed_secs(),
                token.as_str(),
                active,
                render,
                booth.wake,
                booth.pending.len(),
                settling,
                markers.contains(booth.root),
                booth.pool_paced,
                // The cadence the pool is spending, so a portrait that looks frozen can be told
                // apart from one whose budget is divided eight ways.
                pool_period.map_or(String::new(), |p| format!(" period={p:.3}")),
            );
        }
        if cam.is_active != render {
            cam.is_active = render;
        }
        // Park the scene with its camera. This runs before the PostUpdate animation lane, so the
        // wake window's first render already animates.
        if booth.parked == active && booth.rigged {
            if active {
                commands
                    .entity(booth.root)
                    .remove::<benilla_world::rig_anim::AnimParked>();
            } else {
                commands
                    .entity(booth.root)
                    .insert(benilla_world::rig_anim::AnimParked);
            }
            booth.parked = !active;
        }
        if active {
            booth.wake = booth.wake.saturating_sub(1);
        }
    }
}

const TEMPORARY_PORTRAIT: &str = "Interface\\CharacterFrame\\TemporaryPortrait";

/// The 2D stand-in for a unit that is not yet renderable: the player file is `0x525ba0`'s.
fn temporary_portrait(net: Option<&NetEntity>, store: Option<&crate::net::ObjectStore>) -> String {
    use benilla_protocol::EntityKind;
    if net.map(|n| n.kind) == Some(EntityKind::Player) {
        return match store {
            Some(s) => player_temporary_portrait(s.0.unit_race(), s.0.unit_gender()),
            None => format!("{TEMPORARY_PORTRAIT}.blp"),
        };
    }
    creature_temporary_portrait()
}

/// The player stand-in from race and sex bytes, which an out-of-area party member gets from the
/// name cache. An unknown race gives the plain file, as the reference's `%s-%s` format does.
fn player_temporary_portrait(race: Option<u8>, sex: Option<u8>) -> String {
    let sex = match sex {
        Some(1) => "Female",
        _ => "Male",
    };
    let race = match race {
        Some(1) => "Human",
        Some(2) => "Orc",
        Some(3) => "Dwarf",
        Some(4) => "NightElf",
        Some(5) => "Scourge",
        Some(6) => "Tauren",
        Some(7) => "Gnome",
        Some(8) => "Troll",
        _ => return format!("{TEMPORARY_PORTRAIT}.blp"),
    };
    format!("{TEMPORARY_PORTRAIT}-{sex}-{race}.blp")
}

/// The creature stand-in, benilla's own file: the reference's only creature stand-in is `-Pet`,
/// for a roster pet with no object (`0x525cb0`), and a live creature not yet loaded shows blank.
fn creature_temporary_portrait() -> String {
    format!("{TEMPORARY_PORTRAIT}-Monster.blp")
}

/// Set the named slot's camera transform and projection to `rig`.
fn aim(
    cams: &mut Query<(&BoothCam, &mut Transform, &mut Projection)>,
    token: &str,
    rig: &(Transform, Projection),
) {
    for (cam, mut t, mut p) in cams.iter_mut() {
        if cam.0 == token {
            *t = rig.0;
            *p = rig.1.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entities::ItemModelKind;

    #[test]
    fn the_bake_cache_replaces_in_place_and_evicts_oldest_first() {
        let mut bakes = PortraitBakes::default();
        let mut images = Assets::<Image>::default();
        let face = |images: &mut Assets<Image>| images.add(new_target_image(1));

        let faces: Vec<Handle<Image>> =
            (0..PortraitBakes::CAP).map(|_| face(&mut images)).collect();
        for (i, f) in faces.iter().enumerate() {
            bakes.store(i as u64 + 1, f.clone());
        }
        // A replace does not move up the queue (the reference re-stores `+0x24`).
        let rebaked = face(&mut images);
        bakes.store(1, rebaked.clone());
        assert_eq!(bakes.get(1), Some(rebaked));
        assert_eq!(
            bakes.order.len(),
            PortraitBakes::CAP,
            "a replace is not an insert"
        );

        let newcomer = face(&mut images);
        bakes.store(99, newcomer.clone());
        assert_eq!(bakes.get(1), None, "the oldest face went");
        assert_eq!(bakes.get(2), Some(faces[1].clone()), "and only the oldest");
        assert_eq!(bakes.get(99), Some(newcomer));
        assert_eq!(bakes.faces.len(), PortraitBakes::CAP);
    }

    fn body_part() -> PortraitPart {
        PortraitPart {
            static_mesh: Handle::default(),
            skinned_mesh: None,
            material: Handle::default(),
        }
    }

    fn card(seat: PortraitSeat) -> PortraitBillboard {
        card_at(seat, Some(SHOULDER))
    }

    fn card_at(seat: PortraitSeat, attach: Option<u16>) -> PortraitBillboard {
        PortraitBillboard {
            mesh: Handle::default(),
            material: Handle::default(),
            bone: 4,
            seat,
            kind: formats::BillboardKind::Spherical,
            attach,
        }
    }

    /// A worn attach id the reset keeps (the right pauldron).
    const SHOULDER: u16 = 5;

    fn rider() -> PortraitRider {
        rider_at(SHOULDER)
    }

    fn rider_at(attach: u16) -> PortraitRider {
        PortraitRider {
            static_mesh: Handle::default(),
            material: Handle::default(),
            bone: 4,
            offset: Vec3::new(0.21, 1.42, 0.06),
            attach: Some(attach),
        }
    }

    fn effects(bone: u16, offset: Vec3, count: usize) -> PortraitEffects {
        effects_at(bone, offset, count, SHOULDER)
    }

    fn effects_at(bone: u16, offset: Vec3, count: usize, attach: u16) -> PortraitEffects {
        PortraitEffects {
            bone,
            offset,
            attach: Some(attach),
            emitters: (0..count)
                .map(|_| benilla_assets::ModelEmitter {
                    def: benilla_world::testing::plain_particle_def(),
                    texture: None,
                    bone_pivot: [0.0; 3],
                    billboard: None,
                    recursion: None,
                    geometry: None,
                    owner_reach: 0.0,
                    water_bound: (Vec3::ZERO, 0.0),
                    idle_seq: 0,
                })
                .collect(),
        }
    }

    #[derive(Resource, Default)]
    struct Collected {
        parts: usize,
        riders: usize,
        billboards: Vec<PortraitSeat>,
        effects: Vec<(u16, usize)>,
        grip: [bool; 2],
    }

    fn walk(app: &mut App, unit: Entity) -> Collected {
        app.init_resource::<Collected>();
        app.insert_resource(Unit(unit));
        app.add_systems(
            Update,
            |unit: Res<Unit>, look: DressedLook, mut out: ResMut<Collected>| {
                let (parts, riders, billboards, effects) = look.collect(unit.0);
                *out = Collected {
                    parts: parts.len(),
                    riders: riders.len(),
                    billboards: billboards.iter().map(|b| b.seat).collect(),
                    effects: effects.iter().map(|e| (e.bone, e.emitters.len())).collect(),
                    grip: hand_grip(&riders, &billboards, &effects),
                };
            },
        );
        app.update();
        std::mem::take(app.world_mut().resource_mut::<Collected>().as_mut())
    }

    #[derive(Resource)]
    struct Unit(Entity);

    #[test]
    fn a_mounts_own_glow_card_prunes_but_the_riders_gear_does_not() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        let unit = app.world_mut().spawn(body_part()).id();
        app.world_mut()
            .spawn((card(PortraitSeat::Body), ChildOf(unit)));
        let mount = app
            .world_mut()
            .spawn((
                body_part(),
                crate::entities::mount::MountBody { host: unit },
                ChildOf(unit),
            ))
            .id();
        app.world_mut()
            .spawn((card(PortraitSeat::Body), ChildOf(mount)));
        // The seated rider's gear, re-rooted under the mount.
        let seat = app.world_mut().spawn(ChildOf(mount)).id();
        app.world_mut().spawn((rider(), ChildOf(seat)));
        app.world_mut().spawn((
            card(PortraitSeat::Rider(Vec3::new(0.15, 1.58, 0.05))),
            ChildOf(seat),
        ));
        app.world_mut()
            .spawn((effects(4, Vec3::new(0.21, 1.42, 0.06), 2), ChildOf(seat)));

        let got = walk(&mut app, unit);
        assert_eq!(got.parts, 1, "the character's body, never the mount's");
        assert_eq!(
            got.riders, 1,
            "the rider's shoulder survives the mount subtree"
        );
        let (body, rider): (Vec<PortraitSeat>, Vec<PortraitSeat>) = got
            .billboards
            .iter()
            .partition(|s| **s == PortraitSeat::Body);
        assert_eq!(
            body.len(),
            1,
            "the character's eye-glow, not the mount's lantern"
        );
        assert_eq!(
            rider,
            vec![PortraitSeat::Rider(Vec3::new(0.15, 1.58, 0.05))],
            "the item's card survives the mount subtree, like the rider it belongs to",
        );
        assert_eq!(
            got.effects,
            vec![(4, 2)],
            "an item's emitters are never pruned"
        );
    }

    fn mesh(n: u64) -> Handle<Mesh> {
        Handle::Uuid(
            bevy::asset::uuid::Uuid::from_u128(0xb324_0000 | u128::from(n)),
            std::marker::PhantomData,
        )
    }
    fn mat(n: u64) -> Handle<WowModelMaterial> {
        Handle::Uuid(
            bevy::asset::uuid::Uuid::from_u128(0xb324_1000 | u128::from(n)),
            std::marker::PhantomData,
        )
    }

    fn geom_rider(attach: u16, n: u64) -> PortraitRider {
        PortraitRider {
            static_mesh: mesh(n),
            material: mat(n),
            bone: 4,
            offset: Vec3::ZERO,
            attach: Some(attach),
        }
    }

    fn dress_of(held: [Option<(u32, ItemModelKind, i32)>; 3]) -> crate::entities::DressKey {
        crate::entities::DressKey {
            display_id: Some(57),
            held,
            held_ready: true,
        }
    }

    fn hunter() -> crate::entities::DressKey {
        dress_of([None, None, Some((3026, ItemModelKind::Weapon, 0))])
    }

    fn key(
        riders: &[PortraitRider],
        dress: crate::entities::DressKey,
        rev: u32,
        show: u32,
    ) -> SnapKey {
        let body = [body_part()];
        let body: Vec<&PortraitPart> = body.iter().collect();
        let riders: Vec<&PortraitRider> = riders.iter().collect();
        SnapKey::build(
            Entity::PLACEHOLDER,
            &body,
            &riders,
            &[],
            &[],
            Some(dress),
            rev,
            show,
            1.0,
            benilla_ui::widget::PANE_UNIT_CAMERA,
        )
    }

    /// The combat auto-draw is a snap (`bInstant != 0`), reaching `UNIT_MODEL_CHANGED` only
    /// through the enchant-gated `0x5eed50`.
    #[test]
    fn drawing_a_bow_in_combat_does_not_re_snapshot_the_pane() {
        use crate::entities::attach_id::HAND_LEFT;
        let bow = [geom_rider(HAND_LEFT, 1)];
        let stowed = key(&[], hunter(), 0, 1);
        let drawn = key(&bow, hunter(), 0, 1);
        assert!(
            stowed == drawn,
            "the world drew the bow; the widget's duplicate must not notice"
        );

        // The control: the mirrored-geometry key does move on the draw.
        let body = [body_part()];
        let body: Vec<&PortraitPart> = body.iter().collect();
        let bow: Vec<&PortraitRider> = bow.iter().collect();
        assert!(
            LookKey::build(&body, &[], &[], &[]) != LookKey::build(&body, &bow, &[], &[]),
            "the mirrored-geometry key moved on the draw — which is the bug"
        );
    }

    #[test]
    fn stowing_a_sword_does_not_re_snapshot_the_pane() {
        use crate::entities::attach_id::{HAND_RIGHT, HIP_MAIN};
        let sword = dress_of([Some((1234, ItemModelKind::Weapon, 0)), None, None]);
        let drawn = key(&[geom_rider(HAND_RIGHT, 7)], sword, 0, 1);
        let hipped = key(&[geom_rider(HIP_MAIN, 7)], sword, 0, 1);
        assert!(drawn == hipped);
    }

    /// `ToggleSheath` passes `bInstant = 0`, and the ceremony's keyframe marks the unit
    /// (`0x5ffb10`).
    #[test]
    fn the_manual_sheath_ceremony_re_snapshots_the_pane() {
        use crate::entities::attach_id::HAND_LEFT;
        let before = key(&[], hunter(), 0, 1);
        let after = key(&[geom_rider(HAND_LEFT, 1)], hunter(), 1, 1);
        assert!(
            before != after,
            "the ceremony's own keyframe is a model event"
        );
    }

    /// The show override `0x505d00`, not a Lua event.
    #[test]
    fn showing_the_pane_re_snapshots_it() {
        use crate::entities::attach_id::HAND_LEFT;
        let open_stowed = key(&[], hunter(), 0, 1);
        let reopened_drawn = key(&[geom_rider(HAND_LEFT, 1)], hunter(), 0, 2);
        assert!(open_stowed != reopened_drawn);
    }

    /// Equipping marks the unit (`0x5e2810` → `0x5dee30` → `0x5df119`).
    #[test]
    fn equipping_a_stowed_weapon_still_re_snapshots_the_pane() {
        let empty = key(&[], dress_of([None, None, None]), 0, 1);
        let armed = key(&[], hunter(), 0, 1);
        assert!(
            empty != armed,
            "the dress moved even though nothing is drawn"
        );
    }

    #[test]
    fn a_helm_arriving_re_snapshots_the_pane() {
        use crate::entities::attach_id::HELM;
        let bare = key(&[], hunter(), 0, 1);
        let helmed = key(&[geom_rider(HELM, 9)], hunter(), 0, 1);
        assert!(bare != helmed);
    }

    /// `0x47a230` detaches the nocked arrow (`0x23`) and keeps the hand points.
    #[test]
    fn the_nocked_arrow_never_reaches_a_booth_but_the_bow_in_hand_does() {
        use crate::entities::attach_id::{HAND_ARROW, HAND_LEFT};
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        let unit = app.world_mut().spawn(body_part()).id();
        app.world_mut().spawn((rider_at(HAND_LEFT), ChildOf(unit)));
        app.world_mut().spawn((rider_at(HAND_ARROW), ChildOf(unit)));

        let got = walk(&mut app, unit);
        assert_eq!(
            got.riders, 1,
            "the arrow is detached from the duplicate; the bow is not"
        );
        assert_eq!(
            got.grip,
            [false, true],
            "a bow at HandLeft closes the LEFT hand (0x5059a0's occupancy probe), \
             and nothing closes the right"
        );
    }

    #[test]
    fn the_attach_reset_cuts_the_transient_family_and_keeps_equipment() {
        for kept in [
            0, 1, 2, // the forearm and the two hands
            3, 4, 5, 6, 7, 8, 9, 10, // elbows, shoulders, knees, hips
            0xb, 0xc, 0xd, 0xe, // helm, cape, the two shoulder flaps
            0x1a, 0x1b, 0x1c, // sheath main/off, sheath shield (also the worn quiver, 0x1a)
            0x1e, 0x1f, 0x20, 0x21, // the large-weapon and hip-weapon sheath pairs
        ] {
            assert!(!attach_reset(Some(kept)), "0x47a230 keeps attach {kept:#x}");
        }
        for cut in [
            0xf, 0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1d, 0x22, 0x23,
        ] {
            assert!(attach_reset(Some(cut)), "0x47a230 detaches attach {cut:#x}");
        }
        assert!(
            !attach_reset(None),
            "the host model's OWN batches sit in no attachment node — the reset walks the \
             attachment list and cannot reach them"
        );
    }

    /// `0x479700`/`0x5059a0` close hands on ids `1`/`2` alone (`0x60b678`).
    #[test]
    fn a_shield_on_the_forearm_closes_no_hand() {
        use crate::entities::attach_id::{HAND_RIGHT, SHIELD};
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        let unit = app.world_mut().spawn(body_part()).id();
        app.world_mut().spawn((rider_at(SHIELD), ChildOf(unit)));
        app.world_mut().spawn((rider_at(HAND_RIGHT), ChildOf(unit)));

        assert_eq!(
            walk(&mut app, unit).grip,
            [true, false],
            "the sword's hand closes, the shield's does not"
        );
    }

    /// The reference probes the attachment node, which every lane hangs from.
    #[test]
    fn a_meshless_held_item_still_closes_its_hand() {
        use crate::entities::attach_id::{HAND_LEFT, HAND_RIGHT};
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        let unit = app.world_mut().spawn(body_part()).id();
        app.world_mut().spawn((
            card_at(PortraitSeat::Rider(Vec3::ZERO), Some(HAND_RIGHT)),
            ChildOf(unit),
        ));
        app.world_mut()
            .spawn((effects_at(4, Vec3::ZERO, 1, HAND_LEFT), ChildOf(unit)));

        assert_eq!(walk(&mut app, unit).grip, [true, true]);
    }

    #[test]
    fn a_glow_arriving_after_its_item_still_changes_the_bake_key() {
        let parts = [body_part()];
        let riders = [rider()];
        let parts: Vec<&PortraitPart> = parts.iter().collect();
        let riders: Vec<&PortraitRider> = riders.iter().collect();

        let before = LookKey::build(&parts, &riders, &[], &[]);
        let glow = effects(4, Vec3::new(0.21, 1.42, 0.06), 1);
        let after = LookKey::build(&parts, &riders, &[], &[&glow]);
        assert!(before != after, "the glow's arrival is a content edge");

        // Two glow slots on one weapon differ by the seat alone.
        let moved = effects(4, Vec3::new(0.21, 1.55, 0.06), 1);
        assert!(
            LookKey::build(&parts, &riders, &[], &[&moved]) != after,
            "the seat is part of the key",
        );
        assert!(LookKey::build(&parts, &riders, &[], &[&glow]) == after);
    }

    /// The stand-in's player arm (`0x525ba0`).
    #[test]
    fn the_stand_in_names_the_sex_and_race_and_falls_back_without_them() {
        assert_eq!(
            player_temporary_portrait(Some(4), Some(1)),
            "Interface\\CharacterFrame\\TemporaryPortrait-Female-NightElf.blp",
        );
        assert_eq!(
            player_temporary_portrait(Some(6), Some(0)),
            "Interface\\CharacterFrame\\TemporaryPortrait-Male-Tauren.blp",
        );
        // The plain file, as the reference's `%s-%s` format degenerates.
        assert_eq!(
            player_temporary_portrait(None, None),
            "Interface\\CharacterFrame\\TemporaryPortrait.blp",
        );
        assert_eq!(
            player_temporary_portrait(Some(9), Some(1)),
            "Interface\\CharacterFrame\\TemporaryPortrait.blp",
        );
    }

    /// Off macOS a not-yet-built variant draws nothing, so a still committed then keeps the hole.
    #[test]
    fn a_bake_holds_its_camera_awake_while_pipelines_are_still_building() {
        assert_eq!(pipe_settle(true, true, 0.0), PipeSettle::Hold);
        assert_eq!(pipe_settle(true, false, 0.0), PipeSettle::Hold);
    }

    #[test]
    fn an_idle_reading_before_the_settle_window_drains_decides_nothing() {
        assert_eq!(pipe_settle(false, false, 0.0), PipeSettle::Idle);
        assert_eq!(pipe_settle(false, true, 0.0), PipeSettle::Spend);
    }

    #[test]
    fn the_settle_is_bounded_even_while_the_cache_keeps_filling() {
        assert_eq!(
            pipe_settle(true, false, PIPELINE_SETTLING_SECS + 0.1),
            PipeSettle::Expired,
        );
        assert_eq!(
            pipe_settle(true, true, PIPELINE_SETTLING_SECS + 0.1),
            PipeSettle::Expired,
        );
    }

    /// Run `secs` of frames at `fps` through the pool's cadence with `drawn` panes on screen, and
    /// report how many renders each pane was armed for and the worst frame's total — the two
    /// numbers the whole cost argument rests on.
    fn spend_pool(rate: PaneRate, drawn: usize, fps: f64, secs: f64) -> (Vec<u32>, u32) {
        let on_screen: [bool; UNIT_PANE_SLOTS.len()] = std::array::from_fn(|i| i < drawn);
        let (phases, n) = pool_pace_phases(on_screen);
        assert_eq!(n, drawn, "the fixture drew what it said");
        let period = rate.pool_period(n);
        let mut armed = vec![0u32; drawn];
        let mut worst = 0u32;
        let (dt, frames) = (1.0 / fps, (secs * fps).round() as u32);
        // A real session's wall clock is not 0 when a portrait appears: the pacer is phase-locked
        // to the clock, not to first sight of the pane, so the fixture starts mid-second.
        let mut prev = 61.25_f64;
        for _ in 0..frames {
            let now = prev + dt;
            let mut this_frame = 0;
            for (i, hits) in armed.iter_mut().enumerate() {
                let Some(period) = period else { continue };
                // One arm a frame, whatever the frame spans: `Booth::wake` is a frame count and
                // the pacer raises it to 1.
                if pace_due(prev, now, period, phases[i]) {
                    *hits += 1;
                    this_frame += 1;
                }
            }
            worst = worst.max(this_frame);
            prev = now;
        }
        (armed, worst)
    }

    /// The claim the pooled 3D portraits are affordable on: the pool spends a *rate*, not a
    /// camera per pane per frame. Eight animating portraits cost what one does — they each
    /// animate more coarsely — and the bill is the same at 20 fps as at 300, which is what makes
    /// a measured 462 µs of process CPU per booth camera-frame something a client can pay.
    #[test]
    fn eight_pooled_portraits_spend_the_same_render_budget_as_one_at_any_frame_rate() {
        let rate = PaneRate::default();
        let secs = 4.0;
        for fps in [20.0, 60.0, 144.0, 300.0] {
            for drawn in 1..=UNIT_PANE_SLOTS.len() {
                let (armed, worst) = spend_pool(rate, drawn, fps, secs);
                let total: u32 = armed.iter().sum();
                // The budget, except that a pane cannot render more often than the client draws
                // frames: at 20 fps one pane tops out at 20 renders a second, not 60.
                let want = (f64::from(rate.pool_per_sec).min(drawn as f64 * fps) * secs) as u32;
                assert!(
                    total.abs_diff(want) <= drawn as u32,
                    "{drawn} pane(s) at {fps} fps spent {total} renders over {secs} s; the pool's \
                     budget is {want} however many panes share it"
                );
                // …and they share it evenly: no pane is starved by a louder neighbour.
                let (lo, hi) = (
                    armed.iter().copied().min().unwrap_or(0),
                    armed.iter().copied().max().unwrap_or(0),
                );
                assert!(
                    hi - lo <= 1,
                    "{drawn} pane(s) at {fps} fps split the budget {armed:?} — a pooled \
                     portrait must not starve"
                );
                // The stagger, which is the difference between a bounded cost and a hitch: ranked
                // phases space the pool's ticks `period/n` apart — one every 1/budget seconds,
                // whatever `n` is — so the pool never wakes its eight cameras on one frame and
                // idles the next five. Two can still share a frame where the cadence resonates
                // with the frame rate (60 fps against a 60-a-second budget lands every tick on a
                // frame boundary, and which side it falls is float noise).
                if fps >= f64::from(rate.pool_per_sec) {
                    assert!(
                        worst <= 2,
                        "{drawn} pane(s) at {fps} fps woke {worst} cameras on one frame; \
                         `pool_pace_phases` must keep the pool's ticks on different frames"
                    );
                }
                // Clear of the resonance there is no sharing at all: at twice the budget's rate
                // or better, every frame wakes exactly one booth camera or none.
                if fps >= 2.0 * f64::from(rate.pool_per_sec) {
                    assert_eq!(
                        worst, 1,
                        "{drawn} pane(s) at {fps} fps must wake one camera a frame at most"
                    );
                }
            }
        }
    }

    /// `boothPaneRate 0` is the one setting that costs nothing: the pool freezes at its last
    /// render, which is what these portraits did before they animated.
    #[test]
    fn a_zero_pane_rate_freezes_the_pool_instead_of_running_it_slowly() {
        let off = PaneRate {
            pool_per_sec: 0.0,
            ..PaneRate::default()
        };
        assert_eq!(off.pool_period(8), None, "no rate, no period");
        let (armed, worst) = spend_pool(off, 8, 144.0, 4.0);
        assert_eq!(armed, vec![0; 8], "a frozen pool renders nothing");
        assert_eq!(worst, 0);
        // Nothing drawn is the same answer at any rate: an off-screen pane is not animated.
        assert_eq!(PaneRate::default().pool_period(0), None);
    }

    /// A hitch must not be paid back. The cadence is phase-locked to the wall clock rather than
    /// counted forward from the last render, so one 1 s frame owes one render, not sixty.
    #[test]
    fn a_stalled_frame_owes_the_pool_one_render_and_not_the_whole_backlog() {
        let period = PaneRate::default()
            .pool_period(1)
            .expect("the default rate is on");
        assert!(
            pace_due(10.0, 11.0, period, 0.0),
            "the stalled frame still owes its render"
        );
        assert!(
            !pace_due(11.0, 11.0 + period * 0.4, period, 0.0),
            "…and the frame after it owes nothing until the next tick"
        );
    }

    /// What the feature is, in one place: a pooled unit pane animates, at the pool's shared rate
    /// and without the worn items' emitters; the four stock window panes are the reference's
    /// widget exactly, live and emitter-bearing. Before this, the pool baked a frozen still.
    #[test]
    fn a_pooled_unit_pane_animates_at_the_pools_rate_where_a_window_pane_runs_live() {
        for slot in UNIT_PANE_SLOTS {
            let life = pane_life(slot);
            assert_eq!(life, PaneLife::Paced, "{slot} is a pooled dynamic pane");
            assert_eq!(
                life.motion(),
                BoothMotion::Loop,
                "{slot} must animate — a `<PlayerModel>` is a live model, and a frozen Stand is \
                 the still portrait this feature exists to replace"
            );
            assert!(
                !life.emitters(),
                "{slot} renders a frame at a time, so an item glow would crawl rather than run"
            );
        }
        for slot in [PAPERDOLL_SLOT, INSPECT_SLOT, PETDOLL_SLOT, STABLE_SLOT] {
            let life = pane_life(slot);
            assert_eq!(life, PaneLife::Live, "{slot} is a stock window pane");
            assert_eq!(life.motion(), BoothMotion::Loop);
            assert!(life.emitters(), "a window pane shows a weapon's glow");
        }
        // A full pool's phases span one period and never collide; the undrawn slots sit out.
        let (full, n) = pool_pace_phases([true; UNIT_PANE_SLOTS.len()]);
        assert_eq!(n, UNIT_PANE_SLOTS.len());
        let mut sorted = full.to_vec();
        sorted.sort_by(f64::total_cmp);
        sorted.dedup();
        assert_eq!(sorted.len(), UNIT_PANE_SLOTS.len(), "one slice per pane");
        assert!(
            sorted.first() == Some(&0.0) && sorted.last().is_some_and(|p| *p < 1.0),
            "the slices are fractions of one period: {sorted:?}"
        );
        // Rank, not slot index: with slots 0 and 7 drawn they split the period in half, so their
        // two ticks land half a period apart instead of 7/8 of one apart and 1/8 the other way.
        let mut two = [false; UNIT_PANE_SLOTS.len()];
        (two[0], two[7]) = (true, true);
        let (phases, n) = pool_pace_phases(two);
        assert_eq!((n, phases[0], phases[7]), (2, 0.0, 0.5));
        assert_eq!(
            pool_pace_phases([false; UNIT_PANE_SLOTS.len()]).1,
            0,
            "an empty pool draws no cadence at all"
        );
    }
}

#[cfg(test)]
mod stage_latch_tests {
    use benilla_ui::widget::{FrameKind, WidgetArena};

    use super::needs_restage;

    fn two_panes() -> (
        benilla_ui::widget::FrameHandle,
        benilla_ui::widget::FrameHandle,
    ) {
        let mut arena = WidgetArena::default();
        (
            arena.create(FrameKind::Frame, None, None),
            arena.create(FrameKind::Frame, None, None),
        )
    }

    /// The bug this guards: a pool slot handed from one pane to another, both at revision 1.
    /// Comparing revisions alone said "already current" and the booth kept the first pane's
    /// character — a page of shop cards all wearing one look.
    #[test]
    fn a_slot_handed_to_another_pane_restages_even_at_the_same_revision() {
        let (first, second) = two_panes();
        let staged = Some((first, 1));
        assert!(
            needs_restage(staged, second, 1, 1.0, 1.0),
            "a different pane at the same revision is a different character"
        );
    }

    /// And the booth is not rebuilt for nothing: the same pane at the same revision and shape is
    /// already on screen, which is the steady state every settled page sits in.
    #[test]
    fn the_same_pane_and_revision_is_left_alone() {
        let (pane, _) = two_panes();
        assert!(!needs_restage(Some((pane, 7)), pane, 7, 1.0, 1.0));
    }

    /// A try-on bumps the revision, so the same pane restages — the whole point of the feature.
    #[test]
    fn a_new_revision_of_the_same_pane_restages() {
        let (pane, _) = two_panes();
        assert!(needs_restage(Some((pane, 7)), pane, 8, 1.0, 1.0));
    }

    /// A pane that changed shape reframes, since the camera is framed to its aspect.
    #[test]
    fn a_changed_aspect_restages() {
        let (pane, _) = two_panes();
        assert!(needs_restage(Some((pane, 7)), pane, 7, 1.0, 0.75));
    }

    /// Nothing staged yet is always fresh.
    #[test]
    fn an_empty_booth_is_fresh() {
        let (pane, _) = two_panes();
        assert!(needs_restage(None, pane, 1, 1.0, 1.0));
    }

    /// The second half of the handover, and the reason [`super::sync_body_booth`] clears the
    /// latch: a pane's bake lives only as long as its room, and every pane numbers its bakes
    /// from one. A window that closes and reopens brings the *same* pane back at revision 1, so a
    /// latch
    /// still holding that pane's revision 1 from its previous life reads as "already current"
    /// while the booth actually holds whatever the mirror left in it. Cleared, it is fresh again.
    #[test]
    fn the_same_pane_restages_after_the_mirror_clears_the_latch() {
        let (pane, _) = two_panes();
        assert!(
            !needs_restage(Some((pane, 1)), pane, 1, 1.0, 1.0),
            "left set, a reopened window's first revision looks current — the bug"
        );
        assert!(
            needs_restage(None, pane, 1, 1.0, 1.0),
            "cleared on the way through the mirror, the same pane and revision restage"
        );
    }
}

#[cfg(test)]
mod pane_bake_size_tests {
    use bevy::asset::{AssetApp, AssetEvent, AssetPlugin, Assets};
    use bevy::image::Image;
    use bevy::prelude::*;

    use super::{
        new_target_image, pane_bake_size, resize_pane_targets, Booths, PaneBakeSizes,
        UNIT_PANE_MAX_SIZE, UNIT_PANE_SIZE, UNIT_PANE_SLOTS,
    };

    /// A portrait box keeps the small bake; 256² already oversamples one.
    #[test]
    fn a_portrait_box_keeps_the_small_bake() {
        assert_eq!(pane_bake_size(36), UNIT_PANE_SIZE);
        assert_eq!(pane_bake_size(140), UNIT_PANE_SIZE);
        // Exactly the bake's size is a 1:1 sample, so it does not step up.
        assert_eq!(pane_bake_size(UNIT_PANE_SIZE), UNIT_PANE_SIZE);
    }

    /// A pane with more pixels than its bake steps up — Tmog's preview, the case this exists for.
    #[test]
    fn a_pane_larger_than_its_bake_steps_up() {
        assert_eq!(pane_bake_size(UNIT_PANE_SIZE + 1), UNIT_PANE_MAX_SIZE);
        assert_eq!(pane_bake_size(520), UNIT_PANE_MAX_SIZE);
        // One step only: a third size would cost every slot that took it.
        assert_eq!(pane_bake_size(4096), UNIT_PANE_MAX_SIZE);
    }

    /// Build an app holding one pooled booth whose target is `size`² .
    fn app_with_booth(size: u32) -> (App, Handle<Image>) {
        let mut app = App::new();
        app.add_plugins(AssetPlugin::default())
            .init_asset::<Image>()
            .init_resource::<Booths>()
            .init_resource::<PaneBakeSizes>();
        let target = app
            .world_mut()
            .resource_mut::<Assets<Image>>()
            .add(new_target_image(size));
        let booth = super::test_booth(app.world_mut(), target.clone());
        app.world_mut()
            .resource_mut::<Booths>()
            .0
            .insert(UNIT_PANE_SLOTS[0].to_string(), booth);
        app.add_systems(Update, resize_pane_targets);
        (app, target)
    }

    /// Whether the image asset was announced as modified during the last update.
    fn was_modified(app: &mut App, target: &Handle<Image>) -> bool {
        let id = target.id();
        app.world_mut()
            .resource_mut::<Messages<AssetEvent<Image>>>()
            .drain()
            .any(|e| matches!(e, AssetEvent::Modified { id: got } if got == id))
    }

    /// **The bug that sank the first attempt.** A target already at the right size must not be
    /// touched: `Assets::get_mut` marks the asset modified, a modified `Image` is re-uploaded from
    /// its CPU pixels — the zero-fill it was created with — and that silently erases whatever the
    /// booth rendered into it. Reaching for `get_mut` to *read* a size cost a page of previews
    /// their content.
    #[test]
    fn a_target_already_the_right_size_is_not_touched() {
        let (mut app, target) = app_with_booth(UNIT_PANE_SIZE);
        app.world_mut()
            .resource_mut::<PaneBakeSizes>()
            .0
            .insert(UNIT_PANE_SLOTS[0].to_string(), UNIT_PANE_SIZE);
        app.update();
        assert!(
            !was_modified(&mut app, &target),
            "the target was marked modified without changing size; its pixels will be re-uploaded \
             over the booth's render"
        );
    }

    /// A pane that is not drawn publishes no size, so nothing is touched at all.
    #[test]
    fn an_undrawn_pane_touches_nothing() {
        let (mut app, target) = app_with_booth(UNIT_PANE_SIZE);
        app.update(); // `PaneBakeSizes` is empty
        assert!(!was_modified(&mut app, &target));
        let size = app
            .world()
            .resource::<Assets<Image>>()
            .get(&target)
            .expect("target")
            .texture_descriptor
            .size
            .width;
        assert_eq!(size, UNIT_PANE_SIZE, "an undrawn pane must not resize");
    }

    /// And when the size really differs, it does resize — the feature still works.
    #[test]
    fn a_pane_that_grew_gets_a_bigger_bake() {
        let (mut app, target) = app_with_booth(UNIT_PANE_SIZE);
        app.world_mut()
            .resource_mut::<PaneBakeSizes>()
            .0
            .insert(UNIT_PANE_SLOTS[0].to_string(), UNIT_PANE_MAX_SIZE);
        app.update();
        let size = app
            .world()
            .resource::<Assets<Image>>()
            .get(&target)
            .expect("target")
            .texture_descriptor
            .size
            .width;
        assert_eq!(size, UNIT_PANE_MAX_SIZE);
    }
}

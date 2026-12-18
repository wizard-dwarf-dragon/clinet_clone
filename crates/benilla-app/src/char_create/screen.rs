//! The create screen's layout, the reference's `CharacterCreate.xml` in Bevy UI. The glue engine
//! scales a 1024×768 virtual screen to the window, so every authored offset and size below is the
//! reference's number times `height / 768`.

use bevy::camera::visibility::Visibility;
use bevy::image::Image;
use bevy::prelude::ImageNode;
use bevy::prelude::*;
use bevy::ui_render::ui_material::MaterialNode;
use bevy::window::PrimaryWindow;

use crate::challenges::Challenges;
use crate::char_select::{race_name, wow_font};
use crate::entities::CharCreate;
use crate::glue_strings::GlueStrings;
use crate::portrait::{GlueLook, GluePreview, PortraitImages, PortraitSource, GLUE_SLOT};
use benilla_assets::WorldAssets;

use super::parts::{CharCreateUi, DialRow, DynIcon, DynText, DynTint, StatusLine};
use super::{CreateAction, CreateSelection, INITIAL_FACING};
use crate::glue::art::{
    tc_rect, GlueArt, ALLIANCE_BORDER, ALLIANCE_FILL, BACKDROP, BTN_BG, DIM, GOLD, INFO_TEXT,
};
use crate::glue::widgets::{
    abs, dial_arrow, glue_button, icon_button, outlined_text, ArtSwap, FallbackFace, GlueBtnKind,
    GlueText, Hilight,
};

const SCREEN_Z: i32 = 1100;

// ── The configuration tower's authored geometry ──────────────────────────────────────────────────

/// `CharacterCreateConfigurationFrame` and its children, in the frame's own top-down coordinates.
///
/// Two sets, because the player's chain decides which `CharacterCreate.xml` the screen is: stock
/// 1.12's (`interface.MPQ`) and the TurtleWoW-derived one OctoWoW ships (its `patch-4.mpq` copy
/// wins the chain). The derived file does not merely append a fifth race row — it re-lays the
/// whole tower out around smaller buttons (45² races, 40² gender and class), a four-wide class
/// grid and a banner twice as tall, and lifts the frame 19 px to pay for it. Laying the Turtle
/// chain out with stock's numbers runs the tower 18 px past the 768-unit screen, which is the
/// Randomize button hanging off the bottom edge.
///
/// Which set is chosen is [`Tower::for_rows`]: five race buttons in a column is the derived
/// chain's own signature, and it is already what the frame's y offset keyed on.
struct Tower {
    /// The frame's TOPLEFT y (x is 28 in both).
    top: f32,
    /// The three stacked `UI-CharacterCreate-OuterBorder` pieces: height, texcoords and whether
    /// the authored v range runs bottom-to-top (the file's way of mirroring the piece).
    border: [(f32, [f32; 4], bool); 3],
    /// `CharacterCreateBackground`, inset into the border stack: top and height.
    bg: (f32, f32),
    /// `CharacterCreateBanners`' drawn height; 256 wide at TOP (-2,-60) in both.
    banner_h: f32,
    /// The `ALLIANCE` and `HORDE` captions' centre x (BOTTOM anchored to the banner's TOP, so
    /// their baseline does not follow `banner_h`).
    label_cx: [f32; 2],
    /// A race button's edge, its row pitch, and the second column's left.
    race: (f32, f32, f32),
    /// A gender/class button's edge and the `UI-CharacterCreate-IconShadow` square behind it.
    icon: (f32, f32),
    /// The gender pair's TOPLEFT.
    gender: (f32, f32),
    /// The class grid's TOPLEFT, its buttons per row, and the gaps between them (column, row).
    class: (f32, f32, usize, f32, f32),
    /// `CharacterCustomizationButtonFrame1`'s TOPLEFT; the five rows stack 32 apart.
    dials: (f32, f32),
    /// `CharCreateRandomizeButton`'s TOPLEFT (`CharacterCreate_UpdateFacialHairCustomization`
    /// re-anchors it to Frame5's BOTTOM -5 on every race set, in both chains).
    randomize: (f32, f32),
    /// `CharacterCreateLogo`'s top. Stock hangs the `CharacterCreateWoWLogo` frame 7 below the
    /// screen top with the texture flush; the derived file lifts the frame 7 *above* it and drops
    /// the texture 8 inside, netting 1 — six pixels that decide whether the upscale pack's
    /// wordmark, baked into the bottom third of `Glues-WoW-Logo`, clears the faction captions.
    logo_top: f32,
}

impl Tower {
    /// The metric set for a chain whose race columns are `rows` tall.
    fn for_rows(rows: usize) -> Self {
        if rows > 4 {
            Self::TURTLE
        } else {
            Self::STOCK
        }
    }

    /// 1.12.1's `CharacterCreate.xml` (`interface.MPQ`).
    const STOCK: Self = Self {
        top: 74.0,
        border: [
            (236.0, [0.0, 0.875, 0.0, 0.9375], false),
            (240.0, [0.0, 0.875, 0.0, 0.9375], false),
            (210.0, [0.0, 0.875, 0.179_687_5, 1.0], false),
        ],
        bg: (0.0, 680.0),
        banner_h: 259.0,
        label_cx: [51.0, 151.0],
        race: (48.0, 53.0, 127.0),
        icon: (48.0, 64.0),
        gender: (53.0, 303.0),
        class: (27.0, 369.0, 3, 4.0, 0.0),
        dials: (4.0, 480.0),
        randomize: (30.0, 645.0),
        logo_top: 7.0,
    };

    /// The chain's own `CharacterCreate.xml` where it carries a tenth race (TurtleWoW's, as
    /// OctoWoW ships it in `patch-4.mpq`). Every number is that file's, resolved top-down:
    /// `RaceButton1` TOPLEFT (33,-68) with a 45+5 pitch, so row 5 bottoms at 313; the gender pair
    /// hangs off it at (+27,-25); `ClassButton1` off the gender at (-44,-15) and the grid wraps
    /// after four; `CustomizationButtonFrame1` TOP-anchored to `ClassButton6`'s BOTTOM at (+20,
    /// -15), i.e. centred on x 101.
    const TURTLE: Self = Self {
        top: 55.0,
        border: [
            // The derived file writes the top piece's v range backwards (top 1.0, bottom
            // 0.1796875), which mirrors it, and gives the middle a degenerate one (0.9375 to
            // 0.9375): one texel row stretched over 240, the frame's plain side rails.
            (236.0, [0.0, 0.875, 0.179_687_5, 1.0], true),
            (240.0, [0.0, 0.875, 0.9375, 0.9375], false),
            (228.0, [0.0, 0.875, 0.179_687_5, 1.0], false),
        ],
        bg: (6.0, 692.0),
        banner_h: 500.0,
        label_cx: [57.0, 151.0],
        race: (45.0, 50.0, 127.0),
        icon: (40.0, 55.0),
        gender: (60.0, 338.0),
        class: (16.0, 393.0, 4, 5.0, 3.0),
        dials: (2.0, 491.0),
        randomize: (28.0, 656.0),
        logo_top: 1.0,
    };
}

// ── Spawn ────────────────────────────────────────────────────────────────────────────────────────

pub(super) fn enter_create(
    mut commands: Commands,
    assets: Res<AssetServer>,
    catalog: Option<Res<CharCreate>>,
    portraits: Res<PortraitImages>,
    mut sel: ResMut<CreateSelection>,
    mut preview: ResMut<GluePreview>,
    mut art: ResMut<GlueArt>,
    world_assets: Option<ResMut<WorldAssets>>,
    mut images: ResMut<Assets<Image>>,
    mut add_mats: ResMut<Assets<crate::glue::add_material::AddUiMaterial>>,
    strings: Option<Res<GlueStrings>>,
    challenges: Option<Res<Challenges>>,
    roster: Option<Res<crate::char_select::Roster>>,
    window: Query<&Window, With<PrimaryWindow>>,
) {
    sel.reset(catalog.as_deref(), challenges.as_deref(), roster.as_deref());
    preview.scene = Some(crate::portrait::GlueScene::Race(sel.race));
    preview.look = Some(GlueLook::Create(sel.look()));
    preview.yaw = INITIAL_FACING;
    if let Some(mut wa) = world_assets {
        art.ensure_loaded(&mut wa, &mut images, &mut add_mats);
        if let Some(list) = challenges.as_deref() {
            art.ensure_challenge_icons(&list.0, &mut wa, &mut images);
        }
    }
    spawn_screen(
        &mut commands,
        &assets,
        &portraits,
        &art,
        strings.as_deref(),
        catalog.as_deref(),
        challenges.as_deref(),
        &window,
    );
}

/// Rebuild the tree when a resize changes the glue scale; the selection and name live in
/// resources, so the rebuild loses nothing.
pub(super) fn rescale_screen(
    mut commands: Commands,
    existing: Query<(Entity, &CharCreateUi)>,
    assets: Res<AssetServer>,
    portraits: Res<PortraitImages>,
    art: Res<GlueArt>,
    strings: Option<Res<GlueStrings>>,
    catalog: Option<Res<CharCreate>>,
    challenges: Option<Res<Challenges>>,
    window: Query<&Window, With<PrimaryWindow>>,
) {
    let s = crate::glue::screen_scale(window.single().ok());
    for (root, ui) in &existing {
        if ui.s != s {
            commands.entity(root).despawn();
            spawn_screen(
                &mut commands,
                &assets,
                &portraits,
                &art,
                strings.as_deref(),
                catalog.as_deref(),
                challenges.as_deref(),
                &window,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_screen(
    commands: &mut Commands,
    assets: &AssetServer,
    portraits: &PortraitImages,
    art: &GlueArt,
    strings: Option<&GlueStrings>,
    catalog: Option<&CharCreate>,
    challenges: Option<&Challenges>,
    window: &Query<&Window, With<PrimaryWindow>>,
) {
    let font = wow_font(assets);
    // The edit box types in `GlueEditBoxFont`, ARIALN, not FRIZQT (`GlueFonts.xml`).
    let edit_font: Handle<Font> = assets.load("mpq://Fonts/ARIALN.ttf");
    let model_image = match portraits.0.get(GLUE_SLOT) {
        Some(PortraitSource::Live(h)) => Some(h.clone()),
        _ => None,
    };
    let s = crate::glue::screen_scale(window.single().ok());
    let px = |v: f32| Val::Px(v * s);
    let empty = GlueStrings::default();
    let strings = strings.unwrap_or(&empty);

    let root = commands
        .spawn((
            CharCreateUi { s },
            DynTint::Backdrop,
            GlobalZIndex(SCREEN_Z),
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            BackgroundColor(BACKDROP),
        ))
        .with_children(|ui| {
            // The 3D scene first, full window: the reference's screen is a fullscreen ModelFFX,
            // the race background with the character in it, and the whole frame drags to rotate.
            // A pillarbox's bars are the booth camera's own clear inside this target.
            let mut pane = ui.spawn((
                CreateAction::Model,
                Button,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
            ));
            if let Some(image) = model_image {
                pane.insert(ImageNode::new(image));
            }
        })
        .id();

    let (alliance, horde) = super::race_columns(catalog);
    let m = Tower::for_rows(alliance.len().max(horde.len()));

    // The chrome hangs off the canvas, the boxed scene's rect, never the window.
    let mut canvas = commands.spawn((crate::glue::glue_canvas(), ChildOf(root)));
    canvas.with_children(|ui| {
        left_tower(ui, art, &font, s, strings, &alliance, &horde, &m);

        // `CharacterCreateWoWLogo` (256×128 at x 3), after the tower, as the reference's frame
        // order draws it over the border art.
        if let Some(logo) = &art.logo {
            ui.spawn((
                ImageNode::new(logo.clone()),
                abs(s, 3.0, m.logo_top, 256.0, 128.0),
            ));
        }

        super::panels::right_stack(ui, art, &font, s);
        name_cluster(ui, art, &font, &edit_font, s, strings);
        rotate_cluster(ui, art, &font, s);

        // `CharCreateOkayButton` 160×35 over `BackButton` 120×30 at BOTTOMRIGHT (-50,20).
        ui.spawn((Node {
            position_type: PositionType::Absolute,
            right: px(50.0),
            bottom: px(20.0),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            row_gap: px(5.0),
            ..default()
        },))
            .with_children(|actions| {
                glue_button(
                    actions,
                    art,
                    &font,
                    CreateAction::Create,
                    strings.text("CHARACTER_CREATE_ACCEPT", "Accept"),
                    160.0,
                    35.0,
                    GlueBtnKind::Normal,
                    s,
                );
                glue_button(
                    actions,
                    art,
                    &font,
                    CreateAction::Back,
                    strings.text("BACK", "Back"),
                    120.0,
                    30.0,
                    GlueBtnKind::Small,
                    s,
                );
            });

        // The realm's Challenges header, last on the canvas so it draws over the info panels'
        // edges, as `ChallengeIconsHeader`'s later frame level does.
        if let Some(list) = challenges {
            super::challenge_list::header(ui, art, &font, strings, list, s);
        }
    });

    // `ChallengeList` is `parent="GlueParent"` and `toplevel`, not a child of the create frame,
    // so it hangs off the screen root and covers the whole window rather than the glue canvas.
    if let Some(list) = challenges {
        super::challenge_list::picker(commands, root, art, &font, strings, list, s);
    }
}

/// The configuration tower, `CharacterCreateConfigurationFrame` (206×600 at TOPLEFT (28,-74) in
/// stock, (28,-55) on the TurtleWoW-derived chain), every child at its authored offset.
/// `alliance`/`horde` are the catalog's creatable races per column; `m` is the chain's metric set.
#[allow(clippy::too_many_arguments)]
fn left_tower(
    ui: &mut ChildSpawnerCommands,
    art: &GlueArt,
    font: &Handle<Font>,
    s: f32,
    strings: &GlueStrings,
    alliance: &[u8],
    horde: &[u8],
    m: &Tower,
) {
    let px = |v: f32| Val::Px(v * s);
    ui.spawn((Node {
        position_type: PositionType::Absolute,
        left: px(28.0),
        top: px(m.top),
        width: px(206.0),
        height: px(600.0),
        ..default()
    },))
        .with_children(|tower| {
            // `UI-CharacterCreate-Background` behind three stacked `OuterBorder` pieces, 224 wide
            // centered on the 206 frame (x -9).
            if let Some(bg) = &art.tower_bg {
                tower.spawn((
                    ImageNode::new(bg.clone()),
                    abs(s, -3.0, m.bg.0, 218.0, m.bg.1),
                ));
            }
            if let Some((border, size)) = &art.tower_border {
                let mut top = 0.0;
                for (height, tc, flip) in m.border {
                    // A degenerate v range is one texel row stretched over the piece; `tc_rect`
                    // would hand the sampler an empty rect, so widen it to that single row.
                    let tc = if tc[3] <= tc[2] {
                        [tc[0], tc[1], tc[2], tc[2] + 1.0 / size.y.max(1.0)]
                    } else {
                        tc
                    };
                    tower.spawn((
                        ImageNode {
                            image: border.clone(),
                            rect: Some(tc_rect(*size, tc)),
                            flip_y: flip,
                            ..default()
                        },
                        abs(s, -9.0, top, 224.0, height),
                    ));
                    top += height;
                }
            }
            // `CharacterCreateBanners`, 256 wide at TOP (-2,-60), behind the race grid. The
            // derived chain's sheet is twice as tall as stock's and is drawn 500 rather than 259,
            // which is what puts colour behind all five race rows.
            if let Some(banners) = &art.banners {
                tower.spawn((
                    ImageNode::new(banners.clone()),
                    abs(s, -27.0, 60.0, 256.0, m.banner_h),
                ));
            }
            // The XML's `text="ALLIANCE"` is a GlueStrings key, shown as "Alliance". Both are
            // BOTTOM-anchored to the banner's TOP +3, so their box bottoms at 57.
            for ((key, fallback), center) in [("ALLIANCE", "Alliance"), ("HORDE", "Horde")]
                .into_iter()
                .zip(m.label_cx)
            {
                outlined_text(
                    tower,
                    Node {
                        justify_content: JustifyContent::Center,
                        ..abs(s, center - 60.0, 40.0, 120.0, 17.0)
                    },
                    (),
                    (),
                    GlueText {
                        text: strings.text(key, fallback),
                        size: 15.0, // GlueFontNormal
                        color: GOLD,
                        wrap: false,
                    },
                    font,
                    s,
                );
            }

            // Two columns of race buttons at (33,68) and (`race.2`,68).
            let (race_edge, race_pitch, race_col2) = m.race;
            for (faction, left) in [(alliance, 33.0), (horde, race_col2)] {
                tower
                    .spawn((Node {
                        position_type: PositionType::Absolute,
                        left: px(left),
                        top: px(68.0),
                        flex_direction: FlexDirection::Column,
                        row_gap: px(race_pitch - race_edge),
                        ..default()
                    },))
                    .with_children(|col| {
                        for &race in faction {
                            icon_button(
                                col,
                                font,
                                CreateAction::Race(race),
                                Some(DynIcon::Race(race)),
                                None,
                                None::<DynText>,
                                race_name(race),
                                art,
                                (race_edge, m.icon.1),
                                s,
                            );
                        }
                    });
            }

            // The gender pair, hung off the last race button's BOTTOMLEFT.
            tower
                .spawn((Node {
                    position_type: PositionType::Absolute,
                    left: px(m.gender.0),
                    top: px(m.gender.1),
                    flex_direction: FlexDirection::Row,
                    column_gap: px(5.0),
                    ..default()
                },))
                .with_children(|g| {
                    for (sex, key, fallback) in [(0u8, "MALE", "Male"), (1u8, "FEMALE", "Female")] {
                        let icon = art.gender.as_ref().map(|(h, size)| {
                            let half = if sex == 0 {
                                [0.0, 0.5, 0.0, 1.0]
                            } else {
                                [0.5, 1.0, 0.0, 1.0]
                            };
                            (h.clone(), tc_rect(*size, half))
                        });
                        icon_button(
                            g,
                            font,
                            CreateAction::Gender(sex),
                            None::<DynIcon>,
                            icon,
                            None::<DynText>,
                            strings.text(key, fallback),
                            art,
                            m.icon,
                            s,
                        );
                    }
                });

            // The class grid; 8 slots wrapping after `class.2`, unused ones collapse.
            let (class_left, class_top, class_cols, class_gap, class_row_gap) = m.class;
            tower
                .spawn((Node {
                    position_type: PositionType::Absolute,
                    left: px(class_left),
                    top: px(class_top),
                    width: px(class_cols as f32 * m.icon.0 + (class_cols as f32 - 1.0) * class_gap),
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    column_gap: px(class_gap),
                    row_gap: px(class_row_gap),
                    ..default()
                },))
                .with_children(|grid| {
                    for slot in 0..8u8 {
                        icon_button(
                            grid,
                            font,
                            CreateAction::ClassSlot(slot),
                            Some(DynIcon::ClassSlot(slot)),
                            None,
                            Some(DynText::ClassSlotLabel(slot)),
                            "",
                            art,
                            m.icon,
                            s,
                        );
                    }
                });

            // `CharacterCustomizationFrameTemplate`, 198×32 rows stacked from the frame's TOPLEFT.
            tower
                .spawn((Node {
                    position_type: PositionType::Absolute,
                    left: px(m.dials.0),
                    top: px(m.dials.1),
                    width: px(198.0),
                    flex_direction: FlexDirection::Column,
                    ..default()
                },))
                .with_children(|dials| {
                    for dial in 0..5u8 {
                        dial_row(dials, art, font, dial, s);
                    }
                });

            // The XML anchors it 25 below the dials, but
            // `CharacterCreate_UpdateFacialHairCustomization` re-anchors it on every race set,
            // `SetPoint("TOP", Frame5, "BOTTOM", 0, -5)`, so the 1.12 client shows a 5 px gap.
            tower
                .spawn((Node {
                    position_type: PositionType::Absolute,
                    left: px(m.randomize.0),
                    top: px(m.randomize.1),
                    ..default()
                },))
                .with_children(|r| {
                    glue_button(
                        r,
                        art,
                        font,
                        CreateAction::Randomize,
                        strings.text("RANDOMIZE", "Randomize"),
                        146.0,
                        30.0,
                        GlueBtnKind::Small,
                        s,
                    );
                });
        });
}

/// One dial row: the `CharacterCreate-LabelFrame` 3-slice (64-tall art over the 32-tall row),
/// the per-race label and the arrow pair.
fn dial_row(
    dials: &mut ChildSpawnerCommands,
    art: &GlueArt,
    font: &Handle<Font>,
    dial: u8,
    s: f32,
) {
    let px = |v: f32| Val::Px(v * s);
    dials
        .spawn((
            DialRow(dial),
            Node {
                width: px(198.0),
                height: px(32.0),
                ..default()
            },
        ))
        .with_children(|row| {
            // The 128×64 art's 25|78|25 slices: Left at x -5, Right ending at x 154 (RIGHT -44).
            if let Some((frame, size)) = &art.label_frame {
                for (left, width, tc) in [
                    (-5.0, 25.0, [0.0, 0.1953125, 0.0, 1.0]),
                    (20.0, 109.0, [0.1953125, 0.8046875, 0.0, 1.0]),
                    (129.0, 25.0, [0.8046875, 1.0, 0.0, 1.0]),
                ] {
                    row.spawn((
                        ImageNode {
                            image: frame.clone(),
                            rect: Some(tc_rect(*size, tc)),
                            ..default()
                        },
                        abs(s, left, -16.0, width, 64.0),
                    ));
                }
            }
            // `GlueFontHighlightSmall`, centered on the frame middle.
            outlined_text(
                row,
                Node {
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..abs(s, 20.0, 0.0, 109.0, 32.0)
                },
                (),
                DynText::DialLabel(dial),
                GlueText {
                    text: "",
                    size: 12.0,
                    color: INFO_TEXT,
                    wrap: false,
                },
                font,
                s,
            );
            dial_arrow(
                row,
                &art.arrow_left,
                font,
                CreateAction::Dial(dial, -1),
                137.0,
                "<",
                s,
            );
            dial_arrow(
                row,
                &art.arrow_right,
                font,
                CreateAction::Dial(dial, 1),
                166.0,
                ">",
                s,
            );
        });
}

/// NAME over `CharacterCreateNameEdit` (156×40 at BOTTOM (8,50)), with the status line beneath.
fn name_cluster(
    ui: &mut ChildSpawnerCommands,
    art: &GlueArt,
    font: &Handle<Font>,
    edit_font: &Handle<Font>,
    s: f32,
    strings: &GlueStrings,
) {
    let px = |v: f32| Val::Px(v * s);
    ui.spawn((Node {
        position_type: PositionType::Absolute,
        bottom: px(50.0),
        left: px(8.0),
        width: Val::Percent(100.0),
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Center,
        row_gap: px(2.0),
        ..default()
    },))
        .with_children(|cluster| {
            outlined_text(
                cluster,
                Node::default(),
                (),
                (),
                GlueText {
                    text: strings.text("NAME", "Name"),
                    size: 18.0, // GlueFontNormalLarge
                    color: GOLD,
                    wrap: false,
                },
                font,
                s,
            );
            // Always Alliance-tinted, as the reference's `OnLoad` sets it.
            crate::glue::widgets::glue_edit_box(
                cluster,
                art,
                edit_font,
                (),
                DynText::Name,
                (156.0, 40.0),
                (ALLIANCE_BORDER, ALLIANCE_FILL),
                (15.0, 0.0, 0.0, 0.0), // CharacterCreate.xml: TextInsets left 15 only
                s,
            );
            // Empty until a create fails; the reference shows the error in a dialog, not built.
            outlined_text(
                cluster,
                Node::default(),
                (),
                StatusLine,
                GlueText {
                    text: "",
                    size: 13.0,
                    color: DIM,
                    wrap: true,
                },
                font,
                s,
            );
        });
}

/// `CharacterCreateRotateLeft/Right`: 50² at BOTTOMLEFT (237,0), overlapping -19, the left one
/// the mirrored `UI-RotationRight-Big`.
fn rotate_cluster(ui: &mut ChildSpawnerCommands, art: &GlueArt, font: &Handle<Font>, s: f32) {
    let px = |v: f32| Val::Px(v * s);
    ui.spawn((Node {
        position_type: PositionType::Absolute,
        left: px(237.0),
        bottom: px(0.0),
        flex_direction: FlexDirection::Row,
        ..default()
    },))
        .with_children(|rot| {
            for (action, flip, overlap) in [
                (CreateAction::RotateLeft, true, 0.0),
                (CreateAction::RotateRight, false, -19.0),
            ] {
                let mut b = rot.spawn((
                    action,
                    Button,
                    Node {
                        width: px(50.0),
                        height: px(50.0),
                        margin: UiRect::left(px(overlap)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                ));
                match (&art.rotate_up, &art.rotate_down) {
                    (Some(up), down) => {
                        b.insert(ImageNode {
                            image: up.clone(),
                            flip_x: flip,
                            ..default()
                        });
                        if let Some(down) = down {
                            b.insert(ArtSwap {
                                up: up.clone(),
                                down: down.clone(),
                            });
                        }
                        if let Some(hi) = &art.mouse_hilight {
                            b.with_children(|inner| {
                                inner.spawn((
                                    Hilight,
                                    Visibility::Hidden,
                                    MaterialNode(hi.clone()),
                                    abs(s, 10.0, 10.0, 30.0, 30.0),
                                ));
                            });
                        }
                    }
                    (None, _) => {
                        b.insert((FallbackFace, BackgroundColor(BTN_BG)));
                        b.with_children(|inner| {
                            inner.spawn((
                                Text::new(if flip { "<" } else { ">" }),
                                TextFont {
                                    font: font.clone(),
                                    font_size: 16.0 * s,
                                    ..default()
                                },
                                TextColor(GOLD),
                            ));
                        });
                    }
                }
            }
        });
}

pub(super) fn exit_create(
    mut commands: Commands,
    roots: Query<Entity, With<CharCreateUi>>,
    mut preview: ResMut<GluePreview>,
) {
    for e in &roots {
        commands.entity(e).despawn();
    }
    // CharSelect's `OnEnter` runs after this and re-establishes both the same frame.
    preview.look = None;
    preview.scene = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The glue screen is 768 units tall and nothing may hang off it. The bug this guards: a
    /// five-row chain laid out with stock's own offsets plus one of stock's row pitches
    /// (`55 + 645 + 53 + 30`) ran `CharCreateRandomizeButton`'s bottom edge to **783**, so the
    /// button was cut in half by the window.
    #[test]
    fn every_towers_last_control_lands_inside_the_glue_screen() {
        for (what, m) in [("stock", Tower::STOCK), ("derived", Tower::TURTLE)] {
            let bottom = m.top + m.randomize.1 + 30.0;
            assert!(bottom <= 768.0, "{what}: Randomize bottoms at {bottom}");
        }
        assert!(
            Tower::TURTLE.top + Tower::STOCK.randomize.1 + 53.0 + 30.0 > 768.0,
            "the shape of the old bug must still be off-screen, or this test proves nothing"
        );
    }

    /// Every derived-chain offset is its `CharacterCreate.xml` anchor chain resolved, written
    /// twice: once as the constant the screen lays out from, once as the arithmetic the file
    /// states. A constant that drifts from the file fails here rather than on a player's screen.
    #[test]
    fn the_derived_towers_offsets_are_its_anchor_chain_resolved() {
        let m = Tower::TURTLE;
        let (edge, pitch, col2) = m.race;
        assert_eq!((edge, pitch), (45.0, 50.0), "45² races, rows 5 apart");
        assert_eq!(
            col2,
            33.0 + edge + 49.0,
            "RaceButton6: RaceButton1's RIGHT +49"
        );
        // `RaceButton1` TOPLEFT (33,-68), five rows.
        let race_bottom = 68.0 + 4.0 * pitch + edge;
        assert_eq!(
            m.gender,
            (33.0 + 27.0, race_bottom + 25.0),
            "GenderButtonMale: RaceButton5's BOTTOMLEFT (+27,-25)"
        );
        let (icon, _) = m.icon;
        let (class_left, class_top, cols, gap, row_gap) = m.class;
        assert_eq!(
            cols, 4,
            "ClassButton5 wraps under ClassButton1, so four to a row"
        );
        assert_eq!(
            (class_left, class_top),
            (m.gender.0 - 44.0, m.gender.1 + icon + 15.0),
            "ClassButton1: GenderButtonMale's BOTTOMLEFT (-44,-15)"
        );
        let class_bottom = class_top + icon + row_gap + icon;
        // `CharacterCustomizationButtonFrame1` is TOP-anchored to ClassButton6's BOTTOM (+20,-15),
        // and ClassButton6 is the second of the second row.
        let col6_centre = class_left + (icon + gap) + icon / 2.0;
        assert_eq!(
            m.dials,
            (col6_centre + 20.0 - 198.0 / 2.0, class_bottom + 15.0)
        );
        assert_eq!(
            m.randomize,
            (
                col6_centre + 20.0 - 146.0 / 2.0,
                m.dials.1 + 5.0 * 32.0 + 5.0
            ),
            "Randomize is re-anchored to CustomizationButtonFrame5's BOTTOM -5 on every race set"
        );
    }

    /// Each chain draws `UI-CharacterCreate-Banners` at its own sheet's aspect: stock ships a
    /// 256-square and draws it 259, the derived chain ships a 256×512 and draws it 500. Drawing
    /// the tall sheet at stock's 259 halves it, and the banner's colour then stops above the
    /// fourth race row instead of running past the fifth — the symptom that made the derived
    /// chain's five-row column look like it had lost its banner.
    #[test]
    fn each_chain_draws_its_banner_sheet_at_the_sheets_own_aspect() {
        assert!(
            (Tower::STOCK.banner_h / 256.0 - 1.0).abs() < 0.02,
            "stock's sheet is a 256 square"
        );
        assert!(
            (Tower::TURTLE.banner_h / 512.0 - 1.0).abs() < 0.03,
            "the derived chain's sheet is 256x512"
        );
        assert!(
            (Tower::TURTLE.banner_h / Tower::STOCK.banner_h - 2.0).abs() < 0.1,
            "one is twice the other, which is what the two sheets are"
        );
    }

    /// The same against the player's own art: whatever resolution the chain's
    /// `UI-CharacterCreate-Banners` is at (this install's upscale pack makes it 512×1024), the
    /// height it is drawn at must be the sheet's aspect, or the banner is squashed. Skips without
    /// an install.
    #[test]
    fn the_installed_banner_sheet_matches_the_height_its_chain_draws_it_at() {
        let data = formats::wow_data_or_skip!();
        let mut chain = formats::open_chain(&data).expect("open chain");
        let bytes = chain
            .read_file("Interface\\Glues\\CharacterCreate\\UI-CharacterCreate-Banners.blp")
            .expect("the banner sheet");
        let sheet = formats::blp_bytes_to_native_chain(&bytes).expect("decode the sheet");
        let aspect = sheet.height as f32 / sheet.width as f32;
        // The one metric set whose 256-wide draw has that aspect; 1:1 is stock's, 1:2 the
        // TurtleWoW-derived chain's.
        let want = if aspect > 1.5 {
            Tower::TURTLE
        } else {
            Tower::STOCK
        };
        let drawn = want.banner_h / 256.0;
        assert!(
            (drawn - aspect).abs() < 0.08,
            "a {}x{} sheet drawn 256x{} is {drawn:.2} against the sheet's {aspect:.2}",
            sheet.width,
            sheet.height,
            want.banner_h
        );
    }

    /// `CharacterCreateWoWLogo`: the derived chain lifts the frame 7 above the screen top and
    /// drops the texture 8 inside it, six pixels higher than stock's flush 7 — the six that let
    /// an upscale pack's wordmark, baked into the bottom third of `Glues-WoW-Logo`, clear the
    /// faction captions instead of sitting on them.
    #[test]
    fn the_derived_chain_hangs_its_logo_six_pixels_higher_than_stock() {
        assert_eq!(Tower::STOCK.logo_top, 7.0);
        assert_eq!(Tower::TURTLE.logo_top, -7.0 + 8.0);
    }

    /// Five race buttons in a column is the derived chain's signature, and the only thing the
    /// screen has to tell the two `CharacterCreate.xml` files apart by.
    #[test]
    fn the_fifth_race_row_is_what_picks_the_metric_set() {
        assert_eq!(Tower::for_rows(4).top, Tower::STOCK.top);
        assert_eq!(Tower::for_rows(5).top, Tower::TURTLE.top);
        assert_eq!(
            Tower::for_rows(0).top,
            Tower::STOCK.top,
            "no catalog, stock"
        );
    }
}

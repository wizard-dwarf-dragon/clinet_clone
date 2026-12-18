//! The create screen's Challenges header and its picker, the realm's own `ChallengeList.xml` in
//! Bevy UI. Spawned only where [`crate::challenges::Challenges`] exists, which is only on a chain
//! that ships the file; a stock 1.12 install sees none of it.
//!
//! Every offset below is that file's, resolved against `CharacterCreate.xml`'s own frames:
//! `ChallengeIconsHeader` is TOPRIGHT-anchored to `CharacterCreateFactionIconFrame`'s TOPLEFT
//! (-15, 0), and that icon frame hangs at (-3, +8) off `CharacterCreateCharacterFaction`, the
//! 240-wide panel at the screen's TOPRIGHT (-20, -20) — so the button's right edge is 278 in from
//! the right and its top is 12 down.
//!
//! Deviations, both for want of a floating tooltip inside a scrolling list: the entry description
//! is a panel pinned beside the frame rather than `ChallengesTooltip` following the row, and the
//! `UI-DialogBox-Gold-Dragon2/3` ornaments are not drawn.

use bevy::camera::visibility::Visibility;
use bevy::prelude::ImageNode;
use bevy::prelude::*;
use bevy::ui_render::ui_material::MaterialNode;

use crate::challenges::Challenges;
use crate::glue::art::{GlueArt, DIM, GOLD, INFO_TEXT};
use crate::glue::backdrop::{backdrop_border, tiled_bg_node};
use crate::glue::widgets::{
    abs, glue_button, outlined_text, outlined_text_centered, overlay, ArtSwap, GlueBtnKind,
    GlueText, Hilight,
};
use crate::glue_strings::GlueStrings;

use super::parts::{ChallengeFrame, ChallengeSelected, ChallengeTip, DynIcon, DynText};
use super::CreateAction;

/// `ChallengesTooltip_Update`'s `|cffFF0000` run, the colour a refused entry's reason is in.
const REFUSAL: Color = Color::srgb(1.0, 0.0, 0.0);

/// `ChallengeIconsHeader`'s right inset and top, resolved above; the stacked `ChallengeIcon<n>`
/// repeat down at the template's 48 + the 5 its anchor leaves.
const HEADER_RIGHT: f32 = 20.0 + 240.0 + 3.0 + 15.0;
const HEADER_TOP: f32 = 12.0;
const ICON: f32 = 48.0;
const ICON_PITCH: f32 = ICON + 5.0;

/// `ChallengeListFrame`, 640×512 at CENTER (+24, 0), and its `ChallengeListScrollFrame`
/// (540×407 at TOPLEFT (20, -58)).
const FRAME: (f32, f32, f32) = (640.0, 512.0, 24.0);
const SCROLL: (f32, f32, f32, f32) = (20.0, 58.0, 540.0, 407.0);
/// `ChallengeEntryTemplate`, two to a row inside the 540-wide scroll child; entry 1 hangs off
/// `ChallengesText`'s BOTTOMLEFT (-6, -5), and that `FontString` sits at the child's TOP (0, -3)
/// 10 in from its left — so the grid starts at x 4, five under the blurb.
const ENTRY: (f32, f32) = (270.0, 80.0);
const ENTRY_LEFT: f32 = 4.0;
/// The modal sits over the create screen's own 1100, like the select screen's dialogs.
const PICKER_Z: i32 = 1200;

/// The Challenges button and the icon column under it, drawn over the create screen's chrome.
pub(super) fn header(
    ui: &mut ChildSpawnerCommands,
    art: &GlueArt,
    font: &Handle<Font>,
    strings: &GlueStrings,
    list: &Challenges,
    s: f32,
) {
    let px = |v: f32| Val::Px(v * s);
    // The header plus one slot per challenge: `ChallengeList_OnLoad` creates exactly that many
    // `ChallengeIcon<n>` and `ChallengeList_OnHide` shows the taken ones from the top.
    for slot in 0..=list.0.len() as u8 {
        let mut b = ui.spawn((
            CreateAction::Challenges(slot),
            Button,
            Node {
                position_type: PositionType::Absolute,
                right: px(HEADER_RIGHT),
                top: px(HEADER_TOP + f32::from(slot) * ICON_PITCH),
                width: px(ICON),
                height: px(ICON),
                // Every slot but the header starts hidden; the refresh shows the taken ones.
                display: if slot == 0 {
                    Display::Flex
                } else {
                    Display::None
                },
                ..default()
            },
        ));
        match (slot, &art.challenge_plus) {
            (0, Some(plus)) => {
                b.insert(ImageNode::new(plus.clone()));
            }
            (0, None) => {
                b.insert(BackgroundColor(GOLD));
            }
            // A taken challenge's own icon, which the refresh assigns; transparent until then,
            // since a default `ImageNode` is a white square.
            _ => {
                b.insert((
                    DynIcon::Challenge(slot - 1),
                    ImageNode {
                        color: Color::NONE,
                        ..default()
                    },
                ));
            }
        }
        if let Some(hi) = &art.hilight {
            b.with_children(|b| {
                b.spawn((
                    Hilight,
                    Visibility::Hidden,
                    MaterialNode(hi.clone()),
                    overlay(),
                ));
            });
        }
    }
    // `<FontString … text="CHALLENGES"/>`, RIGHT-anchored to the button's LEFT (-6), so it is
    // right-justified into the gap and centred on the 48-tall button.
    outlined_text(
        ui,
        Node {
            position_type: PositionType::Absolute,
            right: px(HEADER_RIGHT + ICON + 6.0),
            top: px(HEADER_TOP),
            width: px(220.0),
            height: px(ICON),
            justify_content: JustifyContent::End,
            align_items: AlignItems::Center,
            ..default()
        },
        (),
        (),
        GlueText {
            text: strings.text("CHALLENGES", "Challenges"),
            size: 18.0, // GlueFontNormalLarge
            color: GOLD,
            wrap: false,
        },
        font,
        s,
    );
}

/// The `ChallengeList` modal: the `HelpFrame-*` plate, the blurb, one row per challenge and the
/// Okay/Cancel pair. Spawned hidden; the refresh shows it while the picker is open.
pub(super) fn picker(
    commands: &mut Commands,
    root: Entity,
    art: &GlueArt,
    font: &Handle<Font>,
    strings: &GlueStrings,
    list: &Challenges,
    s: f32,
) {
    let px = |v: f32| Val::Px(v * s);
    let (fw, fh, off_x) = FRAME;
    commands
        .spawn((
            ChallengeFrame,
            ChildOf(root),
            GlobalZIndex(PICKER_Z),
            // The reference's full-screen BACKGROUND layer, black at 0.75; with no `FocusPolicy`
            // it also keeps every click off the screen behind, as a `toplevel` frame does.
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.75)),
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                display: Display::None,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
        ))
        .with_children(|overlay_ui| {
            overlay_ui
                .spawn(Node {
                    width: px(fw),
                    height: px(fh),
                    left: px(off_x),
                    ..default()
                })
                .with_children(|b| {
                    plate(b, art, font, strings, s);
                    tooltip(b, art, font, s);
                    entries(b, art, font, strings, list, s);
                    // `ChallengeListCancelButton` 125×35 at BOTTOMRIGHT (-46, 13), Okay 8 left of
                    // its LEFT edge.
                    for (action, key, fallback, right) in [
                        (CreateAction::ChallengeCancel, "CANCEL", "Cancel", 46.0),
                        (
                            CreateAction::ChallengeOkay,
                            "OKAY",
                            "Okay",
                            46.0 + 125.0 + 8.0,
                        ),
                    ] {
                        b.spawn(Node {
                            position_type: PositionType::Absolute,
                            right: px(right),
                            bottom: px(13.0),
                            ..default()
                        })
                        .with_children(|slot| {
                            glue_button(
                                slot,
                                art,
                                font,
                                action,
                                strings.text(key, fallback),
                                125.0,
                                35.0,
                                GlueBtnKind::Normal,
                                s,
                            );
                        });
                    }
                });
        });
}

/// The six `HelpFrame-*` pieces, the `UI-DialogBox-Header` plate with `CHALLENGES`, and the
/// `GlueCloseButton` that cancels.
fn plate(
    b: &mut ChildSpawnerCommands,
    art: &GlueArt,
    font: &Handle<Font>,
    strings: &GlueStrings,
    s: f32,
) {
    let px = |v: f32| Val::Px(v * s);
    let (fw, _, _) = FRAME;
    match &art.help_frame {
        Some(hf) => {
            for (img, l, t, w, h) in [
                (&hf.tl, 0.0, 0.0, 256.0, 256.0),
                (&hf.top, 256.0, 0.0, 256.0, 256.0),
                (&hf.tr, 512.0, 0.0, 128.0, 256.0),
                (&hf.bl, 0.0, 256.0, 256.0, 256.0),
                (&hf.bottom, 256.0, 256.0, 256.0, 256.0),
                (&hf.br, 512.0, 256.0, 128.0, 256.0),
            ] {
                b.spawn((ImageNode::new(img.clone()), abs(s, l, t, w, h)));
            }
        }
        None => {
            b.spawn((
                BackgroundColor(Color::srgba(0.05, 0.05, 0.08, 0.95)),
                overlay(),
            ));
        }
    }
    if let Some((header, _)) = &art.dialog_header {
        b.spawn((
            ImageNode::new(header.clone()),
            abs(s, (fw - 256.0) / 2.0 - 12.0, -12.0, 256.0, 64.0),
        ));
    }
    outlined_text_centered(
        b,
        Node {
            position_type: PositionType::Absolute,
            left: px((fw - 256.0) / 2.0 - 12.0),
            top: px(2.0),
            width: px(256.0),
            justify_content: JustifyContent::Center,
            ..default()
        },
        (),
        (),
        GlueText {
            text: strings.text("CHALLENGES", "Challenges"),
            size: 12.0, // GlueFontNormalSmall
            color: GOLD,
            wrap: false,
        },
        font,
        s,
    );
    let mut x = b.spawn((
        CreateAction::ChallengeCancel,
        Button,
        abs(s, fw - 42.0 - 32.0, 3.0, 32.0, 32.0),
    ));
    match &art.close_btn {
        Some(cb) => {
            x.insert((
                ImageNode::new(cb.up.clone()),
                ArtSwap {
                    up: cb.up.clone(),
                    down: cb.down.clone(),
                },
            ));
            if let Some(hi) = &cb.hi {
                x.with_children(|x| {
                    x.spawn((
                        Hilight,
                        Visibility::Hidden,
                        MaterialNode(hi.clone()),
                        overlay(),
                    ));
                });
            }
        }
        None => {
            x.with_children(|x| {
                outlined_text(
                    x,
                    Node {
                        left: px(10.0),
                        top: px(6.0),
                        ..default()
                    },
                    (),
                    (),
                    GlueText {
                        text: "X",
                        size: 14.0,
                        color: GOLD,
                        wrap: false,
                    },
                    font,
                    s,
                );
            });
        }
    }
}

/// `ChallengesText` and one `ChallengeEntryTemplate` per challenge, two to a row, inside the
/// scrolling box and beside its `GlueScrollFrameTemplate` bar.
///
/// Both are flex children of the box rather than absolutely placed: the content height is what
/// `max_scroll` measures, and an absolute child contributes none of it, so the list would not
/// scroll at all.
fn entries(
    b: &mut ChildSpawnerCommands,
    art: &GlueArt,
    font: &Handle<Font>,
    strings: &GlueStrings,
    list: &Challenges,
    s: f32,
) {
    let px = |v: f32| Val::Px(v * s);
    let (sl, st, sw, sh) = SCROLL;
    let scroll = b
        .spawn((
            // Wheel-scrolled by the create screen's own `scroll_info`, which drives every
            // `InfoScroll` box the pointer is over.
            super::parts::InfoScroll,
            Interaction::default(),
            bevy::ui::FocusPolicy::Block,
            ScrollPosition::default(),
            Node {
                position_type: PositionType::Absolute,
                left: px(sl),
                top: px(st),
                width: px(sw),
                height: px(sh),
                flex_direction: FlexDirection::Column,
                overflow: Overflow::scroll_y(),
                ..default()
            },
        ))
        .with_children(|scroll| {
            outlined_text_centered(
                scroll,
                Node {
                    width: px(520.0),
                    margin: UiRect::new(px(10.0), px(0.0), px(3.0), px(5.0)),
                    ..default()
                },
                (),
                (),
                GlueText {
                    text: strings.text("CHALLENGES_TEXT", ""),
                    size: 12.0, // GlueFontHighlightSmall
                    color: INFO_TEXT,
                    wrap: true,
                },
                font,
                s,
            );
            scroll
                .spawn(Node {
                    width: px(2.0 * ENTRY.0),
                    margin: UiRect::left(px(ENTRY_LEFT)),
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    ..default()
                })
                .with_children(|grid| {
                    for (i, challenge) in list.0.iter().enumerate() {
                        entry(grid, art, font, strings, i, challenge, s);
                    }
                });
        })
        .id();
    if let Some(sc) = &art.scroll {
        // `ChallengeListScrollFrame`'s own three `UI-Character-ScrollBar` cuts, all 31 wide and
        // all hung 2 left of the frame's right edge: `$parentTop` 256 tall from 5 above the
        // frame's top, `$parentBottom` 106 tall ending 2 below its bottom, and `$parentMiddle`
        // stretched between them. The middle is the piece the CharacterCreate track has no
        // answer for — without it a bar this tall shows bare backdrop between the two ends.
        if let Some((track, size)) = &sc.challenge_track {
            for (y, h, tc) in track_pieces(st, sh) {
                b.spawn((
                    super::parts::ScrollHides { scroll },
                    Visibility::Hidden,
                    ImageNode {
                        image: track.clone(),
                        rect: Some(crate::glue::art::tc_rect(*size, tc)),
                        ..default()
                    },
                    abs(s, sl + sw - 2.0, y, 31.0, h),
                ));
            }
        }
        // `GlueScrollFrameTemplate` hangs its slider off the frame's TOPRIGHT (6, -16) and
        // BOTTOMRIGHT (6, 16): 16 wide, inset by an arrow's height at each end.
        super::panels::scroll_slider(b, sc, scroll, (sl + sw + 6.0, st + 16.0, sh - 32.0), s);
    }
}

/// The three `UI-Character-ScrollBar` cuts behind the challenge list's slider, as
/// `(top, height, texcoords)` in the modal's own coordinates, for a scroll frame at `st` with
/// height `sh`.
///
/// The pieces tile: `$parentMiddle` is anchored TOP-to-`$parentTop`'s BOTTOM and
/// BOTTOM-to-`$parentBottom`'s TOP, so its authored 60 is a placeholder the anchors stretch —
/// the gap is whatever the other two leave, and the reference's 407-tall frame leaves 52.
fn track_pieces(st: f32, sh: f32) -> [(f32, f32, [f32; 4]); 3] {
    let top_y = st - 5.0;
    let mid_y = top_y + 256.0;
    let bottom_y = st + sh + 2.0 - 106.0;
    [
        (top_y, 256.0, [0.0, 0.484_375, 0.0, 1.0]),
        (mid_y, bottom_y - mid_y, [0.0, 0.484_375, 0.75, 1.0]),
        (bottom_y, 106.0, [0.515_625, 1.0, 0.0, 0.414_062_5]),
    ]
}

/// One `ChallengeEntry<n>`: the selected band, the 40² icon at LEFT (20, 2), the name beside it,
/// and the hover sheen the shared pass lights.
fn entry(
    grid: &mut ChildSpawnerCommands,
    art: &GlueArt,
    font: &Handle<Font>,
    strings: &GlueStrings,
    i: usize,
    challenge: &crate::challenges::Challenge,
    s: f32,
) {
    let px = |v: f32| Val::Px(v * s);
    grid.spawn((
        CreateAction::ChallengeEntry(i as u8),
        Button,
        // No `LockHighlight`: the reference draws the taken state with its own `$parentSelected`
        // band, not by locking the hover sheen on.
        Node {
            width: px(ENTRY.0),
            height: px(ENTRY.1),
            ..default()
        },
    ))
    .with_children(|e| {
        if let Some(sel) = &art.select_highlight {
            e.spawn((
                ChallengeSelected(i as u8),
                MaterialNode(sel.clone()),
                Node {
                    display: Display::None, // shown by the refresh while this one is staged
                    ..overlay()
                },
            ));
        }
        match art.challenge_icons.get(i).and_then(Option::as_ref) {
            Some(icon) => {
                e.spawn((
                    ImageNode::new(icon.clone()),
                    abs(s, 20.0, (ENTRY.1 - 40.0) / 2.0 - 2.0, 40.0, 40.0),
                ));
            }
            None => {
                e.spawn((
                    BackgroundColor(DIM),
                    abs(s, 20.0, (ENTRY.1 - 40.0) / 2.0 - 2.0, 40.0, 40.0),
                ));
            }
        }
        outlined_text(
            e,
            Node {
                position_type: PositionType::Absolute,
                left: px(62.0),
                top: px(0.0),
                width: px(200.0),
                height: px(ENTRY.1),
                align_items: AlignItems::Center,
                ..default()
            },
            (),
            (),
            GlueText {
                text: strings.text(&challenge.name_key, &challenge.name_key),
                size: 18.0, // GlueFontNormalLarge
                color: GOLD,
                wrap: true,
            },
            font,
            s,
        );
        if let Some(hi) = &art.challenge_hilight {
            e.spawn((
                Hilight,
                Visibility::Hidden,
                MaterialNode(hi.clone()),
                overlay(),
            ));
        }
    });
}

/// `ChallengesTooltip`: 220 wide, its own `UI-Tooltip-Border` over a (0.09, 0.09, 0.19) fill.
///
/// Deviation: pinned beside the frame rather than floating at the hovered row's TOPLEFT (-14, 0),
/// because the rows live inside a clipping scroll box that a floating panel cannot leave.
fn tooltip(b: &mut ChildSpawnerCommands, art: &GlueArt, font: &Handle<Font>, s: f32) {
    let px = |v: f32| Val::Px(v * s);
    const TIP_W: f32 = 220.0;
    const TIP_FILL: Color = Color::srgb(0.09, 0.09, 0.19);
    let mut tip = b.spawn((
        ChallengeTip,
        Visibility::Hidden,
        Node {
            position_type: PositionType::Absolute,
            right: px(FRAME.0 + 14.0),
            top: px(SCROLL.1),
            width: px(TIP_W),
            padding: UiRect::all(px(10.0)),
            flex_direction: FlexDirection::Column,
            row_gap: px(2.0),
            ..default()
        },
    ));
    let framed = art.tooltip_border.is_some() && art.tooltip_bg.is_some();
    if !framed {
        tip.insert(BackgroundColor(TIP_FILL));
    }
    tip.with_children(|tip| {
        if framed {
            tip.spawn((
                tiled_bg_node(art.tooltip_bg.clone().unwrap(), 16.0, s, TIP_FILL),
                overlay(),
            ));
            backdrop_border(
                tip,
                art.tooltip_border.as_ref().unwrap(),
                16.0,
                Color::WHITE,
            );
        }
        for (marker, size, color) in [
            (DynText::ChallengeTipTitle, 15.0, GOLD), // GlueFontNormal
            (DynText::ChallengeTipNotes, 12.0, INFO_TEXT), // GlueFontNormalSmall, white
            // The reference appends this to the notes as a `|cffFF0000` run; a refresh writes a
            // `Text` whole and never re-decodes markup, so it is its own red string instead.
            (DynText::ChallengeTipRefusal, 12.0, REFUSAL),
        ] {
            outlined_text(
                tip,
                Node {
                    width: px(200.0),
                    ..default()
                },
                (),
                marker,
                GlueText {
                    text: "",
                    size,
                    color,
                    wrap: true,
                },
                font,
                s,
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `ChallengeList.xml`'s own numbers, read off the realm's file: the frame is 540×407 at
    /// (20, -58), `$parentTop` is 256 tall from 5 above it and `$parentBottom` 106 tall ending
    /// 2 below it, leaving `$parentMiddle` the 52 between.
    #[test]
    fn the_track_matches_the_realms_own_scroll_frame() {
        let (_, st, _, sh) = SCROLL;
        let [top, mid, bottom] = track_pieces(st, sh);
        assert_eq!((top.0, top.1), (53.0, 256.0), "$parentTop");
        assert_eq!((mid.0, mid.1), (309.0, 52.0), "$parentMiddle");
        assert_eq!((bottom.0, bottom.1), (361.0, 106.0), "$parentBottom");
    }

    /// The whole point of carrying a middle piece: the track is continuous at every height, so
    /// no bar shows bare backdrop between its ends.
    #[test]
    fn the_three_pieces_tile_without_a_gap() {
        for sh in [SCROLL.3, 407.0, 500.0, 800.0] {
            let [top, mid, bottom] = track_pieces(SCROLL.1, sh);
            assert_eq!(top.0 + top.1, mid.0, "top meets middle at height {sh}");
            assert_eq!(
                mid.0 + mid.1,
                bottom.0,
                "middle meets bottom at height {sh}"
            );
            assert!(
                mid.1 > 0.0,
                "the middle has to stretch, not invert, at {sh}"
            );
        }
    }

    /// The sheet is 64×256 and the file cuts it in two columns: the top and middle come off the
    /// left (0→31), the bottom off the right (33→64).
    #[test]
    fn the_cuts_are_the_files_texcoords() {
        let [top, mid, bottom] = track_pieces(SCROLL.1, SCROLL.3);
        assert_eq!(top.2, [0.0, 0.484_375, 0.0, 1.0]);
        assert_eq!(mid.2, [0.0, 0.484_375, 0.75, 1.0]);
        assert_eq!(bottom.2, [0.515_625, 1.0, 0.0, 0.414_062_5]);
        let size = Vec2::new(64.0, 256.0);
        for (piece, want) in [(top, 31.0), (mid, 31.0), (bottom, 31.0)] {
            let r = crate::glue::art::tc_rect(size, piece.2);
            assert_eq!(
                r.width(),
                want,
                "every cut is the 31 the file's <Size> declares"
            );
        }
        assert_eq!(
            crate::glue::art::tc_rect(size, bottom.2).height(),
            106.0,
            "the bottom cut is exactly its own 106 tall, so it is drawn unscaled"
        );
    }
}

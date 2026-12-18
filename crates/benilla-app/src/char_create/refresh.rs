//! The create screen's live refresh: everything that follows the selection or the pointer once
//! [`super::screen`] has spawned the tree.

use bevy::camera::visibility::Visibility;
use bevy::ecs::entity::EntityHashSet;
use bevy::input::mouse::{AccumulatedMouseMotion, MouseScrollUnit, MouseWheel};
use bevy::prelude::ImageNode;
use bevy::prelude::*;

use crate::challenges::Challenges;
use crate::char_select::{class_name, race_name};
use crate::entities::CharCreate;
use crate::glue_strings::GlueStrings;

use super::parts::{
    ChallengeFrame, ChallengeSelected, ChallengeTip, CharCreateUi, DialRow, DynIcon, DynText,
    DynTint, InfoKind, InfoScroll, ScrollArrow, ScrollHides, ScrollThumb,
};
use super::{class_file, race_classes, CreateAction, CreateSelection, ALLIANCE};
use crate::glue::art::{
    class_tc, race_tc, tc_rect, GlueArt, ALLIANCE_FILL, BACKDROP_ALLIANCE, BACKDROP_HORDE, BTN_BG,
    BTN_HOVER, FALLBACK_ALPHA, HORDE_FILL,
};
use crate::glue::widgets::{FallbackFace, GlueDisabled, Hilight, HoverLabel, LockHighlight};

/// Refill icon rects, dial labels, info texts, faction tints and class slots on a selection
/// change or a fresh spawn.
#[allow(clippy::type_complexity)]
pub(super) fn refresh_dynamic(
    sel: Res<CreateSelection>,
    catalog: Option<Res<CharCreate>>,
    challenges: Option<Res<Challenges>>,
    art: Res<GlueArt>,
    strings: Option<Res<GlueStrings>>,
    root: Query<Ref<CharCreateUi>>,
    mut icons: Query<(&DynIcon, &mut ImageNode)>,
    mut texts: Query<(&DynText, &mut Text)>,
    mut tints: Query<
        (
            &DynTint,
            Option<&mut BackgroundColor>,
            Option<&mut ImageNode>,
        ),
        Without<DynIcon>,
    >,
    mut dial_rows: Query<(&DialRow, &mut Node), Without<Button>>,
    mut slots: Query<(&CreateAction, &mut Node), With<Button>>,
    mut picker: Query<&mut Node, (With<ChallengeFrame>, Without<Button>, Without<DialRow>)>,
    // Shown by `display`, not `Visibility`: this system already writes `Node`, and a second
    // component access would pair it against every `Visibility` writer in `Update` for nothing.
    mut taken: Query<
        (&ChallengeSelected, &mut Node),
        (Without<Button>, Without<DialRow>, Without<ChallengeFrame>),
    >,
) {
    let force = root.iter().any(|r| r.is_added());
    if !force && !sel.is_changed() {
        return;
    }
    let cat = catalog.as_deref();
    let empty = GlueStrings::default();
    let strings = strings.as_deref().unwrap_or(&empty);
    let classes = race_classes(cat, sel.race);
    let alliance = ALLIANCE.contains(&sel.race);
    // The picker's own view of the offer: `ChallengeList_OnHide` packs the taken entries into the
    // icon column, and `ChallengeList_ApplyRealmGate` hides what this realm does not offer.
    let list = challenges.as_deref();
    let shown: Vec<usize> = list.map_or_else(Vec::new, |l| {
        (0..l.0.len())
            .filter(|&i| l.offered(i, sel.realm_is_rp))
            .collect()
    });
    let picked: Vec<usize> = list.map_or_else(Vec::new, |l| {
        (0..l.0.len())
            .filter(|&i| sel.challenge_taken(l.0[i].bit))
            .collect()
    });
    let file = cat
        .and_then(|c| c.0.race_file(sel.race))
        .unwrap_or("Human")
        .to_uppercase();
    let hair_tok = cat
        .and_then(|c| c.0.hair_customization(sel.race))
        .unwrap_or("NORMAL")
        .to_string();
    let facial_tok = cat
        .and_then(|c| c.0.facial_hair_customization(sel.race, sel.sex))
        .unwrap_or("NORMAL")
        .to_string();

    for (icon, mut node) in &mut icons {
        let tc = match icon {
            DynIcon::Race(r) => art.races.as_ref().and_then(|(h, size)| {
                Some((h.clone(), tc_rect(*size, race_tc(*r, sel.sex, *size)?)))
            }),
            DynIcon::ClassSlot(i) => {
                let class = classes.get(*i as usize).copied();
                art.classes
                    .as_ref()
                    .and_then(|(h, size)| Some((h.clone(), tc_rect(*size, class_tc(class?)?))))
            }
            DynIcon::Info(InfoKind::Faction) => art.factions.as_ref().map(|(h, size)| {
                let half = if alliance {
                    [0.0, 0.5, 0.0, 1.0]
                } else {
                    [0.5, 1.0, 0.0, 1.0]
                };
                (h.clone(), tc_rect(*size, half))
            }),
            DynIcon::Info(InfoKind::Race) => art.races.as_ref().and_then(|(h, size)| {
                Some((
                    h.clone(),
                    tc_rect(*size, race_tc(sel.race, sel.sex, *size)?),
                ))
            }),
            DynIcon::Info(InfoKind::Class) => art
                .classes
                .as_ref()
                .and_then(|(h, size)| Some((h.clone(), tc_rect(*size, class_tc(sel.class)?)))),
            // The slot's icon is whichever taken challenge landed in it; a slot past the taken
            // count keeps its last face and is hidden by the `slots` pass below.
            DynIcon::Challenge(slot) => picked
                .get(*slot as usize)
                .and_then(|&i| art.challenge_icons.get(i)?.as_ref())
                .map(|h| (h.clone(), Rect::default())),
        };
        if let Some((image, rect)) = tc {
            node.image = image;
            // A zero rect is the whole texture (a challenge icon has no sub-rect to crop).
            node.rect = (rect != Rect::default()).then_some(rect);
            node.color = Color::WHITE; // spawned transparent until the art lands
        }
    }

    for (text, mut t) in &mut texts {
        let new = match text {
            DynText::DialLabel(d) => match d {
                0 => strings
                    .text("CHAR_CUSTOMIZATION1_DESC", "Skin Color")
                    .to_string(),
                1 => strings.text("CHAR_CUSTOMIZATION2_DESC", "Face").to_string(),
                2 => strings
                    .text(&format!("HAIR_{hair_tok}_STYLE"), "Hair Style")
                    .to_string(),
                3 => strings
                    .text(&format!("HAIR_{hair_tok}_COLOR"), "Hair Color")
                    .to_string(),
                _ => strings
                    .text(&format!("FACIAL_HAIR_{facial_tok}"), "Facial Hair")
                    .to_string(),
            },
            // Painted by `refresh_name_box`.
            DynText::Name => continue,
            DynText::InfoTitle(InfoKind::Faction) => strings
                .text(
                    if alliance { "ALLIANCE" } else { "HORDE" },
                    if alliance { "Alliance" } else { "Horde" },
                )
                .to_string(),
            DynText::InfoTitle(InfoKind::Race) => race_name(sel.race).to_string(),
            DynText::InfoTitle(InfoKind::Class) => class_name(sel.class).to_string(),
            // Never trimmed: each `FACTION_INFO_*`, `RACE_INFO_*` and `CLASS_*` string opens with
            // eight spaces, which is the reference's first-line clearance past the header icon.
            DynText::InfoBody(InfoKind::Faction) => strings
                .text(
                    if alliance {
                        "FACTION_INFO_ALLIANCE"
                    } else {
                        "FACTION_INFO_HORDE"
                    },
                    "",
                )
                .to_string(),
            DynText::InfoBody(InfoKind::Race) => {
                strings.text(&format!("RACE_INFO_{file}"), "").to_string()
            }
            DynText::InfoAbilities => {
                // `CharacterCreateEnumerateRaces` joins every `ABILITY_INFO_<FILE><n>` by newline.
                let mut lines = Vec::new();
                let mut n = 1;
                while let Some(a) = strings.get(&format!("ABILITY_INFO_{file}{n}")) {
                    lines.push(a);
                    n += 1;
                }
                lines.join("\n")
            }
            DynText::InfoBody(InfoKind::Class) => strings
                .text(&format!("CLASS_{}", class_file(sel.class)), "")
                .to_string(),
            DynText::ClassSlotLabel(i) => classes
                .get(*i as usize)
                .map(|&c| class_name(c).to_string())
                .unwrap_or_default(),
            // Painted by `refresh_hover`, which is the only thing that knows what is hovered.
            DynText::ChallengeTipTitle
            | DynText::ChallengeTipNotes
            | DynText::ChallengeTipRefusal => continue,
        };
        if t.0 != new {
            t.0 = new;
        }
    }

    // The reference's `SetBackdropColor` tints only the bg; the border's entry is commented out.
    for (tint, bg, node) in &mut tints {
        let fill = if alliance { ALLIANCE_FILL } else { HORDE_FILL };
        match tint {
            DynTint::Backdrop => {
                if let Some(mut bg) = bg {
                    bg.0 = if alliance {
                        BACKDROP_ALLIANCE
                    } else {
                        BACKDROP_HORDE
                    };
                }
            }
            DynTint::BoxFill => {
                if let Some(mut node) = node {
                    node.color = fill; // the texture keeps its own alpha
                } else if let Some(mut bg) = bg {
                    bg.0 = fill.with_alpha(FALLBACK_ALPHA);
                }
            }
        }
    }

    // The facial dial hides when the race's token is `NONE`, as in the reference (no 1.12 row is).
    for (row, mut node) in &mut dial_rows {
        if row.0 == 4 {
            node.display = if facial_tok == "NONE" {
                Display::None
            } else {
                Display::Flex
            };
        }
    }

    // The reference fills the valid classes into the first buttons and hides the rest, and does
    // the same for the challenge icon column and the realm-gated entries.
    for (action, mut node) in &mut slots {
        let show = match action {
            CreateAction::ClassSlot(i) => (*i as usize) < classes.len(),
            // Slot 0 is `ChallengeIconsHeader` itself, always up.
            CreateAction::Challenges(slot) => *slot == 0 || (*slot as usize) <= picked.len(),
            CreateAction::ChallengeEntry(i) => shown.contains(&(*i as usize)),
            _ => continue,
        };
        let want = if show { Display::Flex } else { Display::None };
        if node.display != want {
            node.display = want;
        }
    }

    // `ChallengeList:Show()`/`Hide()`, and each entry's `$parentSelected` band.
    for mut node in &mut picker {
        let want = if sel.picker.is_some() {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != want {
            node.display = want;
        }
    }
    for (band, mut node) in &mut taken {
        let lit = list.is_some_and(|l| {
            l.0.get(band.0 as usize)
                .is_some_and(|c| sel.challenge_taken(c.bit))
        });
        let want = if lit { Display::Flex } else { Display::None };
        if node.display != want {
            node.display = want;
        }
    }
}

/// `WOW_CHARCREATE_CHALLENGES_HOVER=<index>`: hold the picker's description panel on that entry,
/// so a capture can photograph the tooltip a pointer would raise. Read once.
static CHALLENGE_HOVER: std::sync::LazyLock<Option<usize>> = std::sync::LazyLock::new(|| {
    std::env::var("WOW_CHARCREATE_CHALLENGES_HOVER")
        .ok()
        .and_then(|v| v.trim().parse().ok())
});

/// The create screen's own per-frame visuals: the chosen icon's `LockHighlight`, hover labels,
/// the no-art fallback shade and Create's disabled latch; the shared passes are [`crate::glue`]'s.
/// The lock write keeps its own query, so a button without a `LockHighlight` still gets hover.
#[allow(clippy::type_complexity)]
pub(super) fn refresh_hover(
    sel: Res<CreateSelection>,
    catalog: Option<Res<CharCreate>>,
    challenges: Option<Res<Challenges>>,
    strings: Option<Res<GlueStrings>>,
    art: Res<GlueArt>,
    // Accept, Back and Randomize are wholly the shared visuals pass's.
    mut buttons: Query<
        (
            &CreateAction,
            &Interaction,
            &Children,
            &mut BackgroundColor,
            Has<FallbackFace>,
        ),
        (With<Button>, Without<crate::glue::widgets::GlueBtn>),
    >,
    mut locks: Query<(&CreateAction, &mut LockHighlight)>,
    mut labels: Query<&mut Visibility, (With<HoverLabel>, Without<Hilight>, Without<ChallengeTip>)>,
    mut disables: Query<(&CreateAction, &mut GlueDisabled)>,
    mut tip: Query<&mut Visibility, (With<ChallengeTip>, Without<HoverLabel>, Without<Hilight>)>,
    mut tip_texts: Query<(&DynText, &mut Text)>,
) {
    let cat = catalog.as_deref();
    let classes = race_classes(cat, sel.race);
    let selected = |action: &CreateAction| match *action {
        CreateAction::Race(r) => sel.race == r,
        CreateAction::Gender(g) => sel.sex == g,
        CreateAction::ClassSlot(i) => classes.get(i as usize) == Some(&sel.class),
        _ => false,
    };

    // `SetCharacterRace`/`Class`/`Gender`: `LockHighlight()` the chosen one, unlock the rest;
    // `glue_hilights` draws the sheen.
    for (action, mut locked) in &mut locks {
        let is_sel = selected(action);
        if locked.0 != is_sel {
            locked.0 = is_sel;
        }
    }

    for (action, interaction, children, mut bg, fallback) in &mut buttons {
        let is_sel = selected(action);
        let hovered = *interaction != Interaction::None;
        let lit = is_sel || hovered;
        // Every node has a `BackgroundColor`; only a `FallbackFace`'s is ours to shade.
        if fallback {
            bg.0 = if lit { BTN_HOVER } else { BTN_BG };
        }
        for child in children {
            if let Ok(mut vis) = labels.get_mut(*child) {
                // Without icon art the label is the button face.
                let show = lit || art.races.is_none();
                *vis = if show {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                };
            }
        }
    }

    // `ChallengesTooltip_Update`: the hovered entry's name and paragraph, with the realm's own
    // red refusal line appended when its gate would turn the click down.
    let hovered_entry = (*CHALLENGE_HOVER).or_else(|| {
        buttons.iter().find_map(|(action, interaction, ..)| {
            match (action, *interaction != Interaction::None) {
                (CreateAction::ChallengeEntry(i), true) => Some(*i as usize),
                _ => None,
            }
        })
    });
    if let Ok(mut vis) = tip.single_mut() {
        let want = if hovered_entry.is_some() && sel.picker.is_some() {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *vis != want {
            *vis = want;
        }
    }
    if let (Some(i), Some(list)) = (hovered_entry, challenges.as_deref()) {
        let empty = GlueStrings::default();
        let strings = strings.as_deref().unwrap_or(&empty);
        if let Some(entry) = list.0.get(i) {
            let title = strings.text(&entry.name_key, &entry.name_key);
            let notes = strings.text(&entry.text_key, "");
            let refusal = list
                .blocked(i, class_file(sel.class), sel.picker.unwrap_or_default())
                .map_or("", |why| strings.text(why, why));
            for (marker, mut text) in &mut tip_texts {
                let new = match marker {
                    DynText::ChallengeTipTitle => title,
                    DynText::ChallengeTipNotes => notes,
                    DynText::ChallengeTipRefusal => refusal,
                    _ => continue,
                };
                if text.0 != new {
                    text.0 = new.to_string();
                }
            }
        }
    }

    for (action, mut disabled) in &mut disables {
        if matches!(action, CreateAction::Create) {
            let want = sel.creating;
            if disabled.0 != want {
                disabled.0 = want;
            }
        }
    }
}

/// Wheel-scroll a hovered info panel, the reference's GlueScrollFrame `OnMouseWheel`.
///
/// The notch counts for a box when the pointer is over the box *or anything inside it*: a
/// wheel event the frame under the pointer does not handle walks up its parent chain in the
/// reference (`0x5a0f30`), so a child that is not itself wheel-enabled scrolls its scroll
/// frame rather than swallowing the notch. Bevy gives [`Interaction`] to the topmost node
/// alone, so the ancestor walk has to be done here — without it the challenge picker, whose
/// box is paved with entry buttons, never sees a notch, while the info panels, which hold
/// bare text, do.
pub(super) fn scroll_info(
    mut wheel: MessageReader<MouseWheel>,
    pointed: Query<(Entity, &Interaction)>,
    parents: Query<&ChildOf>,
    mut boxes: Query<(Entity, &ComputedNode, &mut ScrollPosition), With<InfoScroll>>,
) {
    if wheel.is_empty() {
        return;
    }
    let mut under = EntityHashSet::default();
    for (entity, interaction) in &pointed {
        if *interaction == Interaction::None {
            continue;
        }
        under.insert(entity);
        under.extend(parents.iter_ancestors(entity));
    }
    for ev in wheel.read() {
        let dy = match ev.unit {
            MouseScrollUnit::Line => ev.y * 24.0,
            MouseScrollUnit::Pixel => ev.y,
        };
        for (entity, node, mut pos) in &mut boxes {
            if under.contains(&entity) {
                pos.0.y = (pos.0.y - dy).clamp(0.0, max_scroll(node));
            }
        }
    }
}

/// A scroll frame's maximum offset, logical px (`ComputedNode` sizes are physical).
fn max_scroll(node: &ComputedNode) -> f32 {
    ((node.content_size.y - node.size.y) * node.inverse_scale_factor).max(0.0)
}

/// The scrollbar's inputs (`GlueScrollBarTemplate`): an arrow click steps half a track,
/// `SetValue(GetValue() ± GetHeight()/2)`, and the knob drags.
pub(super) fn scroll_drive(
    motion: Res<AccumulatedMouseMotion>,
    arrows: Query<(Entity, &ScrollArrow)>,
    clicks: Res<crate::glue::GlueClicks>,
    thumbs: Query<(&ScrollThumb, &Interaction)>,
    mut scrolls: Query<(&ComputedNode, &mut ScrollPosition), With<InfoScroll>>,
) {
    // The arrow is a `<Button>` with an `<OnClick>`, so it steps on the release; the knob drags.
    for (entity, arrow) in &arrows {
        if !clicks.hit(entity) {
            continue;
        }
        let Ok((node, mut pos)) = scrolls.get_mut(arrow.scroll) else {
            continue;
        };
        let step = if arrow.up { -arrow.step } else { arrow.step };
        pos.0.y = (pos.0.y + step).clamp(0.0, max_scroll(node));
    }
    for (thumb, interaction) in &thumbs {
        if *interaction != Interaction::Pressed || motion.delta.y == 0.0 || thumb.travel <= 0.0 {
            continue;
        }
        let Ok((node, mut pos)) = scrolls.get_mut(thumb.scroll) else {
            continue;
        };
        let max = max_scroll(node);
        pos.0.y = (pos.0.y + motion.delta.y * max / thumb.travel).clamp(0.0, max);
    }
}

/// The scrollbar's look: the knob follows the scroll fraction, the arrows swap up, down and
/// disabled art, and every [`ScrollHides`] piece hides while there is nothing to scroll.
#[allow(clippy::type_complexity)]
pub(super) fn scroll_visuals(
    art: Res<GlueArt>,
    scrolls: Query<(&ComputedNode, &ScrollPosition), With<InfoScroll>>,
    mut arrows: Query<(
        &ScrollArrow,
        &Interaction,
        &mut ImageNode,
        &mut GlueDisabled,
    )>,
    mut thumbs: Query<(&ScrollThumb, &mut Node)>,
    mut hides: Query<(&ScrollHides, &mut Visibility), Without<Hilight>>,
) {
    let Some(sc) = &art.scroll else {
        return;
    };
    for (arrow, interaction, mut img, mut off) in &mut arrows {
        let Ok((node, pos)) = scrolls.get(arrow.scroll) else {
            continue;
        };
        let disabled = if arrow.up {
            pos.0.y <= 0.0
        } else {
            pos.0.y >= max_scroll(node)
        };
        let set = if arrow.up { &sc.up_btn } else { &sc.down_btn };
        let face = if disabled {
            &set.dis
        } else if *interaction == Interaction::Pressed {
            &set.down
        } else {
            &set.up
        };
        if img.image != *face {
            img.image = face.clone();
        }
        // The shared sheen pass reads this.
        if off.0 != disabled {
            off.0 = disabled;
        }
    }
    for (thumb, mut node) in &mut thumbs {
        let Ok((cn, pos)) = scrolls.get(thumb.scroll) else {
            continue;
        };
        let max = max_scroll(cn);
        let frac = if max > 0.0 {
            (pos.0.y / max).clamp(0.0, 1.0)
        } else {
            0.0
        };
        node.top = Val::Px(frac * thumb.travel);
    }
    for (hide, mut vis) in &mut hides {
        let Ok((cn, _)) = scrolls.get(hide.scroll) else {
            continue;
        };
        *vis = if max_scroll(cn) > 0.0 {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box 100 tall holding 400 of content: 300 logical px of travel.
    fn scrollable() -> ComputedNode {
        ComputedNode {
            size: Vec2::new(200.0, 100.0),
            content_size: Vec2::new(200.0, 400.0),
            ..default()
        }
    }

    /// The picker's shape: an `InfoScroll` box paved with entry buttons, as
    /// `challenge_list::picker` builds it.
    fn wheel_app() -> (App, Entity, Entity) {
        let mut app = App::new();
        app.add_message::<MouseWheel>()
            .add_systems(Update, scroll_info);
        let scroll = app
            .world_mut()
            .spawn((
                InfoScroll,
                Interaction::None,
                ScrollPosition::default(),
                scrollable(),
            ))
            .id();
        let entry = app
            .world_mut()
            .spawn((Interaction::None, ChildOf(scroll)))
            .id();
        (app, scroll, entry)
    }

    /// Set one widget's [`Interaction`] as `ui_focus_system` would, roll a notch, read the offset.
    fn notch(app: &mut App, pointed: Entity, scroll: Entity) -> f32 {
        *app.world_mut().get_mut::<Interaction>(pointed).unwrap() = Interaction::Hovered;
        app.world_mut().write_message(MouseWheel {
            unit: MouseScrollUnit::Line,
            x: 0.0,
            y: -1.0,
            window: Entity::PLACEHOLDER,
        });
        app.update();
        app.world().get::<ScrollPosition>(scroll).unwrap().0.y
    }

    /// The bug the challenge picker hit: Bevy gives `Interaction` to the topmost node alone, so
    /// the entry button under the pointer held it and the box never saw a notch.
    #[test]
    fn a_notch_over_an_entry_button_scrolls_the_box_it_sits_in() {
        let (mut app, scroll, entry) = wheel_app();
        assert_eq!(
            notch(&mut app, entry, scroll),
            24.0,
            "the entry is not wheel-enabled, so the notch belongs to its scroll frame"
        );
    }

    /// The info panels, whose boxes hold bare text, keep taking the notch directly.
    #[test]
    fn a_notch_over_the_box_itself_still_scrolls_it() {
        let (mut app, scroll, _) = wheel_app();
        assert_eq!(notch(&mut app, scroll, scroll), 24.0);
    }

    /// Ancestry is what carries the notch, so a box the pointer is nowhere near stays put.
    #[test]
    fn a_notch_elsewhere_leaves_the_box_alone() {
        let (mut app, scroll, _) = wheel_app();
        let outside = app.world_mut().spawn(Interaction::None).id();
        assert_eq!(notch(&mut app, outside, scroll), 0.0);
    }

    /// Clamped at both stops, as `GlueScrollFrameTemplate`'s own range is.
    #[test]
    fn the_box_stops_at_the_end_of_its_travel() {
        let (mut app, scroll, entry) = wheel_app();
        for _ in 0..40 {
            notch(&mut app, entry, scroll);
        }
        assert_eq!(
            app.world().get::<ScrollPosition>(scroll).unwrap().0.y,
            300.0,
            "400 of content in a 100 box is 300 of travel"
        );
    }
}

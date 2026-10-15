//! The create screen's markers: [`super::screen`] spawns them, [`super::refresh`] drives them.

use bevy::prelude::*;

/// The screen root; `s` is the glue scale the tree was built at, rebuilt when it changes.
#[derive(Component)]
pub(super) struct CharCreateUi {
    pub(super) s: f32,
}
/// The status line.
#[derive(Component)]
pub(super) struct StatusLine;

/// The three info panels.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum InfoKind {
    Faction,
    Race,
    Class,
}

/// An icon whose texture rect follows the selection.
#[derive(Component)]
pub(super) enum DynIcon {
    /// A race button's icon; the rect follows the selected sex.
    Race(u8),
    /// A class slot's icon; its class follows the selected race.
    ClassSlot(u8),
    /// An info-panel header icon.
    Info(InfoKind),
    /// One `ChallengeIcon<n>` under the Challenges header: the `n`-th *taken* challenge's icon,
    /// which is how `ChallengeList_OnHide` packs them (it walks the list and fills the icons in
    /// order, hiding the rest).
    Challenge(u8),
}

/// A text whose content follows the selection.
#[derive(Component, Clone)]
pub(super) enum DynText {
    DialLabel(u8),
    Name,
    InfoTitle(InfoKind),
    InfoBody(InfoKind),
    /// The race panel's ability lines, the reference's separate gold
    /// `CharacterCreateRaceAbilityText`.
    InfoAbilities,
    /// A class slot's hover label.
    ClassSlotLabel(u8),
    /// The picker's description panel: `ChallengesTooltipTitle` and `ChallengesTooltipNotes` for
    /// whichever entry the pointer is over, or empty with the pointer elsewhere.
    ChallengeTipTitle,
    ChallengeTipNotes,
    /// The red line `ChallengesTooltip_Update` appends when the hovered entry's gate would refuse
    /// the click; empty otherwise.
    ChallengeTipRefusal,
}

/// A tint that follows the selected faction, the reference's `SetBackdropColor`: an `ImageNode`
/// tint with art, a `BackgroundColor` without.
#[derive(Component)]
pub(super) enum DynTint {
    Backdrop,
    BoxFill,
}

/// A dial row; row 4, facial hair, hides when the race's token is `NONE`, as in the reference.
#[derive(Component)]
pub(super) struct DialRow(pub(super) u8);
/// An info panel's scrollable body, wheel-scrolled while hovered.
#[derive(Component)]
pub(super) struct InfoScroll;
/// A scrollbar arrow (`GlueScrollUp/DownButtonTemplate`), disabled at its end stop.
#[derive(Component)]
pub(super) struct ScrollArrow {
    pub(super) scroll: Entity,
    /// The up button, scrolling toward 0.
    pub(super) up: bool,
    /// The click step in logical px, the reference's `GetHeight()/2`: half the track.
    pub(super) step: f32,
}
/// The scrollbar knob (`UI-ScrollBar-Knob`), draggable.
#[derive(Component)]
pub(super) struct ScrollThumb {
    pub(super) scroll: Entity,
    /// Track minus knob, logical px.
    pub(super) travel: f32,
}
/// A scrollbar piece hidden while its frame has nothing to scroll: the reference's
/// `scrollBarHideable` slider and the track art's range-changed hide.
#[derive(Component)]
pub(super) struct ScrollHides {
    pub(super) scroll: Entity,
}

/// The `ChallengeList` modal, shown while the picker is open.
#[derive(Component)]
pub(super) struct ChallengeFrame;

/// One entry's `$parentSelected` band (`Glue-CharacterSelect-Highlight`, ADD), lit while that
/// challenge is staged.
#[derive(Component)]
pub(super) struct ChallengeSelected(pub(super) u8);

/// The picker's description panel, shown while the pointer is over an entry.
#[derive(Component)]
pub(super) struct ChallengeTip;

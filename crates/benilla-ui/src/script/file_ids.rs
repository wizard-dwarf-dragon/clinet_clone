//! Numeric texture ids, the way clients from 5.x on address art.
//!
//! 1.12 knows only paths: `SetTexture("Interface\\Buttons\\UI-CheckBox-Up")`. Later clients gave
//! every shipped file a numeric id and addons began passing those instead, so
//! `SetNormalTexture(130763)` reaches a 1.12 setter whose only numeric arm is the **colour** one —
//! and 130763 then painted a colour where art was meant. Nothing raised; the art was simply wrong,
//! which is the worst way for this to fail.
//!
//! ## The rule
//!
//! A single numeric argument of **2 or more** is a file id. A colour channel is 0..1 and every id
//! a client ever minted is far above 1, so the two cannot collide, and
//! `SetTexture(0.5)`-as-a-colour keeps working exactly as 1.12 answers it.
//!
//! ## Where the table comes from
//!
//! **The addons' own comments.** Every numeric literal passed to a texture setter anywhere in the
//! installed corpus and in both `Addon_Ports` addons — 21 of them, all from Ace3/AceGUI — is
//! annotated by its author with the path it means:
//!
//! ```text
//! button:SetNormalTexture(130763) -- "Interface\\Buttons\\UI-DialogBox-Button-Up"
//! ```
//!
//! So this is transcription, not invention, and the id space stays the real one rather than
//! something of ours. An id with no row draws nothing and says so once ([`path_for_file_id`]'s
//! caller), because a wrong texture is harder to notice than a missing one.
//!
//! An id this table does not carry is **not** a bug in the table by itself: there are hundreds of
//! thousands of real ids and no reason to guess at them. What makes one worth adding is an addon
//! here passing it, which is exactly what the warning reports.

/// Era/retail file id → the 1.12 path it names, from the comment beside each call site.
const FILE_IDS: &[(u32, &str)] = &[
    (130751, r"Interface\Buttons\UI-CheckBox-Check"),
    (130753, r"Interface\Buttons\UI-CheckBox-Highlight"),
    (130755, r"Interface\Buttons\UI-CheckBox-Up"),
    (130761, r"Interface\Buttons\UI-DialogBox-Button-Down"),
    (130762, r"Interface\Buttons\UI-DialogBox-Button-Highlight"),
    (130763, r"Interface\Buttons\UI-DialogBox-Button-Up"),
    (130820, r"Interface\Buttons\UI-MinusButton-DOWN"),
    (130821, r"Interface\Buttons\UI-MinusButton-UP"),
    (130836, r"Interface\Buttons\UI-PlusButton-DOWN"),
    (130838, r"Interface\Buttons\UI-PlusButton-UP"),
    (130843, r"Interface\Buttons\UI-RadioButton"),
    (130939, r"Interface\ChatFrame\ChatFrameColorSwatch"),
    (130940, r"Interface\ChatFrame\ChatFrameExpandArrow"),
    (131080, r"Interface\DialogFrame\UI-DialogBox-Header"),
    (
        136580,
        r"Interface\PaperDollInfoFrame\UI-Character-Tab-Highlight",
    ),
    (136810, r"Interface\QuestFrame\UI-QuestTitleHighlight"),
    (137056, r"Interface\Tooltips\UI-Tooltip-Background"),
    (137057, r"Interface\Tooltips\UI-Tooltip-Border"),
    (188523, r"Tileset\Generic\Checkers"),
    (
        251963,
        r"Interface\PaperDollInfoFrame\UI-GearManager-Border",
    ),
    (
        251966,
        r"Interface\PaperDollInfoFrame\UI-GearManager-Title-Background",
    ),
];

/// The smallest numeric texture argument read as a file id rather than a colour channel. See the
/// module header: colours are 0..1, ids are six figures, and nothing sits between.
pub(crate) const FILE_ID_FLOOR: f64 = 2.0;

/// Whether a lone numeric texture argument is a file id rather than a colour.
pub(crate) fn is_file_id(n: f64) -> bool {
    n >= FILE_ID_FLOOR
}

/// The path an id names, or `None` for one this table has never been shown.
pub(crate) fn path_for_file_id(id: u32) -> Option<&'static str> {
    FILE_IDS
        .iter()
        .find(|(known, _)| *known == id)
        .map(|(_, path)| *path)
}

/// `GetFileIDFromPath(path)`: the id for a path, for an addon that round-trips one. Answers only
/// what this table knows, case-insensitively and in either slash spelling, and **nil** otherwise —
/// minting a synthetic id would hand back a number no other client agrees with, which is worse
/// than admitting the path has none here.
pub(crate) fn file_id_for_path(path: &str) -> Option<u32> {
    let want = path.replace('/', "\\");
    FILE_IDS
        .iter()
        .find(|(_, known)| known.eq_ignore_ascii_case(&want))
        .map(|(id, _)| *id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The floor is what keeps the two argument shapes apart, and both sides of it matter: Ace3's
    /// ids are six figures, and a colour channel never reaches 2.
    #[test]
    fn a_colour_channel_is_never_read_as_a_file_id() {
        for colour in [0.0, 0.25, 0.5, 1.0] {
            assert!(!is_file_id(colour), "{colour} is a colour channel");
        }
        for id in [130751.0, 130763.0, 251966.0] {
            assert!(is_file_id(id), "{id} is a file id");
        }
    }

    /// Ace3's own annotation is the source, so the row has to be the path it wrote.
    #[test]
    fn the_dialog_button_ids_are_the_paths_ace3_names() {
        assert_eq!(
            path_for_file_id(130763),
            Some(r"Interface\Buttons\UI-DialogBox-Button-Up")
        );
        assert_eq!(
            path_for_file_id(130761),
            Some(r"Interface\Buttons\UI-DialogBox-Button-Down")
        );
        assert_eq!(path_for_file_id(1), None, "not an id this table knows");
    }

    /// The round trip, in both slash spellings and whatever case an addon wrote.
    #[test]
    fn a_path_answers_its_own_id_either_way_round() {
        let id = file_id_for_path(r"Interface\Buttons\UI-CheckBox-Up").expect("a known path");
        assert_eq!(id, 130755);
        assert_eq!(
            path_for_file_id(id),
            Some(r"Interface\Buttons\UI-CheckBox-Up")
        );
        assert_eq!(
            file_id_for_path("interface/buttons/ui-checkbox-up"),
            Some(130755),
            "case and slashes are the addon's choice, not ours"
        );
        assert_eq!(file_id_for_path(r"Interface\Nothing\Here"), None);
    }
}

use benilla_ui::markup::{InlineAtlases, ICON_BASIS};

/// The `|H<link>|h<text>|h` hyperlink a run sits in: the payload (`item:2000:0:0:0`) and the
/// rebuilt markup, `OnHyperlinkClick`'s `arg2`. Every run of the link's text shares one, so spans
/// group by pointer identity.
#[derive(Debug, PartialEq)]
pub(crate) struct LinkInfo {
    pub(crate) link: String,
    pub(crate) markup: String,
}

/// One inline icon, `|T…|t` or a resolved `|A…|a`: its art and its size in
/// [`ICON_BASIS`] units, which the line's font height scales.
#[derive(Debug, PartialEq)]
pub(crate) struct InlineIcon {
    pub(crate) path: String,
    pub(crate) height: f32,
    /// What the run's [icon character](icon_char) carries, so the drawn width is the advance.
    pub(crate) width: f32,
    /// The art's shift from its slot in logical px, x right and y up.
    pub(crate) offset: [f32; 2],
    /// `[left, right, top, bottom]` of the file.
    pub(crate) tex_coords: [f32; 4],
    /// The vertex colour; the alpha is the run's.
    pub(crate) color: [f32; 3],
}

/// The first of the characters an icon stands in a run as: Supplementary Private Use Area-A,
/// which no client face draws. The offset from it is the icon's width in sixteenths of a basis
/// unit, so every width law that walks characters ([`super::layout`]'s measure, wrap, ellipsis
/// and edit-box advances) prices an icon without a side table.
const ICON_CHAR_BASE: u32 = 0xF_0000;
/// The last code point of that area.
const ICON_CHAR_LAST: u32 = 0xF_FFFD;
/// Width steps per basis unit in an icon character.
const ICON_CHAR_STEPS: f32 = 16.0;
/// The largest size an icon takes, in basis units: what an icon character can carry.
const ICON_MAX_BASIS: f32 = (ICON_CHAR_LAST - ICON_CHAR_BASE) as f32 / ICON_CHAR_STEPS;

/// The run character for an icon `width` basis units wide.
fn icon_char(width: f32) -> char {
    let steps = (width * ICON_CHAR_STEPS)
        .round()
        .clamp(0.0, (ICON_CHAR_LAST - ICON_CHAR_BASE) as f32) as u32;
    char::from_u32(ICON_CHAR_BASE + steps).unwrap_or('\u{F0000}')
}

/// An icon character's width in basis units; `None` for every other character.
pub(super) fn icon_width(ch: char) -> Option<f32> {
    let c = u32::from(ch);
    (ICON_CHAR_BASE..=ICON_CHAR_LAST)
        .contains(&c)
        .then(|| (c - ICON_CHAR_BASE) as f32 / ICON_CHAR_STEPS)
}

/// An icon's whole-device-pixel span at a raster size of `ppem`: `basis / 14 × ppem`.
pub(super) fn icon_px(basis: f32, ppem: u16) -> f32 {
    (basis / ICON_BASIS * f32::from(ppem)).round()
}

/// Resolve one inline-art token to what draws, `None` when it draws nothing (malformed, or an
/// atlas the registry does not know), which also takes no room.
fn resolve_icon(
    kind: &benilla_ui::markup::TokenKind<'_>,
    atlases: &InlineAtlases,
) -> Option<InlineIcon> {
    use benilla_ui::markup::TokenKind as T;
    let clamp = |v: f32| v.clamp(0.0, ICON_MAX_BASIS);
    match *kind {
        T::Texture { body } => {
            let t = benilla_ui::markup::parse_texture(body)?;
            let height = clamp(if t.height > 0.0 { t.height } else { ICON_BASIS });
            let width = clamp(if t.width > 0.0 { t.width } else { height });
            Some(InlineIcon {
                path: t.path.to_string(),
                height,
                width: icon_width(icon_char(width)).unwrap_or(0.0),
                offset: t.offset,
                tex_coords: t.tex_coords.unwrap_or([0.0, 1.0, 0.0, 1.0]),
                color: t.color.unwrap_or([1.0; 3]),
            })
        }
        T::Atlas { body } => {
            let a = benilla_ui::markup::parse_atlas(body)?;
            let art = atlases.get(a.name)?;
            let height = clamp(if a.height > 0.0 { a.height } else { art.height });
            let width = clamp(if a.width > 0.0 {
                a.width
            } else if art.height > 0.0 {
                height * art.width / art.height
            } else {
                height
            });
            Some(InlineIcon {
                path: art.file.clone(),
                height,
                width: icon_width(icon_char(width)).unwrap_or(0.0),
                offset: a.offset,
                tex_coords: art.coords,
                color: [1.0; 3],
            })
        }
        _ => None,
    }
}

/// One colour run of a line: its text, its straight-alpha RGBA in 0..1 (as
/// [`crate::ui_pass::UiQuad::color`]), and its link. An icon is a run of its own, whose text is
/// the one [icon character](icon_char).
#[derive(Clone)]
pub(super) struct ColorRun {
    pub(super) text: String,
    pub(super) color: [f32; 4],
    pub(super) link: Option<std::sync::Arc<LinkInfo>>,
    pub(super) icon: Option<std::sync::Arc<InlineIcon>>,
}

/// Resolve `input`'s inline markup, whose grammar is [`benilla_ui::markup`]'s, into lines of
/// [`ColorRun`]s, `|A` names through `atlases`. `|n` breaks the line in every box. The reference
/// skips it in a single-line box (`K & 0x200`, set by `SetMultiLine` at `0x77a5e2`), though its
/// cursor model still parses it; no stock string carries `|n`, and a typed `|` becomes `||`
/// (`0x77c200`).
pub(super) fn parse_markup(
    input: &str,
    base_color: [f32; 4],
    atlases: &InlineAtlases,
) -> Vec<Vec<ColorRun>> {
    use benilla_ui::markup::TokenKind as T;

    let mut lines: Vec<Vec<ColorRun>> = Vec::new();
    let mut runs: Vec<ColorRun> = Vec::new();
    let mut color = base_color;
    let mut cur = String::new();
    // The open hyperlink: payload, visible text, and the runs flushed under it, which get the
    // `Arc` built at the closing `|h`.
    let mut link: Option<(String, String, Vec<usize>)> = None;

    for (at, token) in benilla_ui::markup::tokens(input) {
        match token.kind {
            T::Color(rgba) => {
                flush(&mut runs, &mut cur, color, &mut link);
                // At the string's alpha: the escape's `AA` is discarded (`0x5c2ab2`) and the
                // emitter patches in the FontString's own (`0x5cceb0`), so a fading link fades.
                color = rgba.to_f32_at(base_color[3]);
            }
            T::ColorReset => {
                flush(&mut runs, &mut cur, color, &mut link);
                color = base_color;
            }
            T::LineBreak => {
                flush(&mut runs, &mut cur, color, &mut link);
                lines.push(std::mem::take(&mut runs));
            }
            T::EscapedPipe => push_visible('|', &mut cur, &mut link),
            T::LinkOpen { payload } => {
                flush(&mut runs, &mut cur, color, &mut link);
                link = Some((payload.to_string(), String::new(), Vec::new()));
            }
            T::LinkClose => {
                flush(&mut runs, &mut cur, color, &mut link);
                // A close with no open is a stray token: nothing to back-patch, nothing drawn.
                if let Some((payload, visible, idxs)) = link.take() {
                    let info = std::sync::Arc::new(LinkInfo {
                        markup: format!("|H{payload}|h{visible}|h"),
                        link: payload,
                    });
                    for idx in idxs {
                        runs[idx].link = Some(info.clone());
                    }
                }
            }
            T::Texture { .. } | T::Atlas { .. } => {
                let Some(icon) = resolve_icon(&token.kind, atlases) else {
                    continue;
                };
                flush(&mut runs, &mut cur, color, &mut link);
                if let Some((_, visible, idxs)) = &mut link {
                    // A link's rebuilt markup keeps the escape as it was written.
                    visible.push_str(&input[at..at + token.byte_len]);
                    idxs.push(runs.len());
                }
                runs.push(ColorRun {
                    text: icon_char(icon.width).to_string(),
                    color,
                    link: None,
                    icon: Some(std::sync::Arc::new(icon)),
                });
            }
            // A stray icon character in the source would price as an icon; no face draws one.
            T::Char(c) if icon_width(c).is_some() => {}
            T::Char(c) => push_visible(c, &mut cur, &mut link),
        }
    }
    // An unterminated link's runs stay plain text: the `|H` is consumed, the text still shows.
    flush(&mut runs, &mut cur, color, &mut link);
    lines.push(runs);
    lines
}

/// [`parse_markup`] under the FontString line-count law of `GxuFont_GetTextBlockHeight`
/// (`0x5c2070`): a line's terminating break is consumed with it, so a trailing break opens no line
/// (a `<BR/>` block, `"\n"`, is one blank line), and an empty string is zero lines of height 0.
/// Not the EditBox's law, hence a seam of its own: a multiline EditBox ending in a break shows the
/// empty row its caret sits on, through `line_rows` (`0x77da80`).
pub(super) fn fontstring_lines(
    input: &str,
    base_color: [f32; 4],
    atlases: &InlineAtlases,
) -> Vec<Vec<ColorRun>> {
    if input.is_empty() {
        return Vec::new();
    }
    let mut lines = parse_markup(input, base_color, atlases);
    if lines.len() > 1
        && lines
            .last()
            .is_some_and(|l| l.iter().all(|r| r.text.is_empty()))
    {
        lines.pop();
    }
    lines
}

/// Accumulate one drawn char into the current run, and into the open link's visible text.
fn push_visible(c: char, cur: &mut String, link: &mut Option<(String, String, Vec<usize>)>) {
    if let Some((_, visible, _)) = link {
        visible.push(c);
    }
    cur.push(c);
}

fn flush(
    runs: &mut Vec<ColorRun>,
    cur: &mut String,
    color: [f32; 4],
    link: &mut Option<(String, String, Vec<usize>)>,
) {
    if !cur.is_empty() {
        if let Some((_, _, idxs)) = link {
            idxs.push(runs.len());
        }
        runs.push(ColorRun {
            text: std::mem::take(cur),
            color,
            link: None, // back-patched at the closing |h
            icon: None,
        });
    }
}

/// `input`'s drawn text, as [`parse_markup`] draws it, with the raw byte offset of every boundary:
/// `bounds[k]` is the raw offset before drawn byte `k`, and `bounds.len() == drawn.len() + 1`. The
/// EditBox stores the raw string and draws only its visible text, so its advance table charges
/// escape bytes zero width: a glyph ending at drawn byte `e` files its width at raw `bounds[e]`,
/// just past the glyph and before any escape after it, and `||` draws one byte from two. An icon
/// draws as its [icon character](icon_char), whose inner bytes all map to the escape's start.
pub(super) fn visible_map(input: &str, atlases: &InlineAtlases) -> (String, Vec<usize>) {
    use benilla_ui::markup::TokenKind as T;

    let mut drawn = String::new();
    let mut bounds: Vec<usize> = Vec::new();
    let mut last_end = 0usize;
    for (at, token) in benilla_ui::markup::tokens(input) {
        let (c, inner_raw) = match token.kind {
            // As [`parse_markup`]: a stray icon character draws nothing.
            T::Char(c) if icon_width(c).is_some() => continue,
            T::Char(c) => (c, true),
            T::EscapedPipe => ('|', true),
            T::LineBreak => ('\n', true),
            T::Texture { .. } | T::Atlas { .. } => match resolve_icon(&token.kind, atlases) {
                Some(icon) => (icon_char(icon.width), false),
                None => continue,
            },
            // Zero-width: no drawn byte, so no boundary of its own.
            T::Color(_) | T::ColorReset | T::LinkOpen { .. } | T::LinkClose => continue,
        };
        // The boundary before this char is where the previous drawn token ended, before any escape
        // in between; a multi-byte char's interior boundaries are its own raw bytes.
        bounds.push(last_end);
        bounds.extend((1..c.len_utf8()).map(|k| if inner_raw { at + k } else { at }));
        last_end = at + token.byte_len;
        drawn.push(c);
    }
    bounds.push(last_end);
    (drawn, bounds)
}

#[cfg(test)]
mod markup_tests {
    use super::*;

    const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

    /// [`super::parse_markup`] with no atlas registered.
    fn parse_markup(input: &str, base: [f32; 4]) -> Vec<Vec<ColorRun>> {
        super::parse_markup(input, base, &InlineAtlases::default())
    }

    fn visible_map(input: &str) -> (String, Vec<usize>) {
        super::visible_map(input, &InlineAtlases::default())
    }

    fn fontstring_lines(input: &str, base: [f32; 4]) -> Vec<Vec<ColorRun>> {
        super::fontstring_lines(input, base, &InlineAtlases::default())
    }

    #[test]
    fn plain_text_is_one_run() {
        let lines = parse_markup("hello", WHITE);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].len(), 1);
        assert_eq!(lines[0][0].text, "hello");
        assert_eq!(lines[0][0].color, WHITE);
    }

    #[test]
    fn color_escape_switches_and_resets() {
        let lines = parse_markup("a|cffff0000b|rc", WHITE);
        assert_eq!(lines[0].len(), 3);
        assert_eq!(lines[0][0].text, "a");
        assert_eq!(lines[0][0].color, WHITE);
        assert_eq!(lines[0][1].text, "b");
        assert_eq!(lines[0][1].color, [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(lines[0][2].text, "c");
        assert_eq!(lines[0][2].color, WHITE);
    }

    /// The string `ui_loot::receive_line` emits, on the line's LOOT green (0, 170, 0).
    #[test]
    fn a_loot_line_draws_its_item_name_in_the_quality_color_and_the_count_in_the_line_color() {
        const LOOT_GREEN: [f32; 4] = [0.0, 170.0 / 255.0, 0.0, 1.0];
        let lines = parse_markup(
            "You receive loot: |cff9d9d9d|Hitem:7092:0:0:0|h[Chipped Claw]|h|rx2.",
            LOOT_GREEN,
        );
        assert_eq!(lines[0].len(), 3);
        assert_eq!(lines[0][0].text, "You receive loot: ");
        assert_eq!(lines[0][0].color, LOOT_GREEN);
        assert_eq!(lines[0][1].text, "[Chipped Claw]");
        let grey = 0x9d as f32 / 255.0;
        assert_eq!(lines[0][1].color, [grey, grey, grey, 1.0]);
        assert_eq!(
            lines[0][1].link.as_ref().expect("linked run").link,
            "item:7092:0:0:0"
        );
        assert_eq!(lines[0][2].text, "x2.");
        assert_eq!(lines[0][2].color, LOOT_GREEN);
        assert!(lines[0][2].link.is_none());
    }

    #[test]
    fn newline_splits_lines() {
        let lines = parse_markup("one\ntwo", WHITE);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0][0].text, "one");
        assert_eq!(lines[1][0].text, "two");
    }

    /// The realm client's ClassicAPI draws `|T…|t` as an icon, which stands in its line as one
    /// run of its own between the text runs.
    #[test]
    fn an_inline_texture_is_a_run_of_its_own() {
        let lines = parse_markup("a|TInterface\\Icons\\Foo:16:12:1:-1|tb", WHITE);
        assert_eq!(lines.len(), 1);
        let runs = &lines[0];
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[0].text, "a");
        assert_eq!(runs[2].text, "b");
        let icon = runs[1].icon.as_ref().expect("an icon run");
        assert_eq!(icon.path, "Interface\\Icons\\Foo");
        assert_eq!(
            (icon.height, icon.width, icon.offset),
            (16.0, 12.0, [1.0, -1.0])
        );
        assert_eq!(icon.tex_coords, [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(runs[1].text.chars().count(), 1);
        assert_eq!(icon_width(runs[1].text.chars().next().unwrap()), Some(12.0));
        assert!(runs[0].icon.is_none() && runs[2].icon.is_none());
    }

    /// Height 0 is the font's own height, 14 basis units, and a missing or 0 width is square.
    #[test]
    fn an_unsized_icon_is_as_tall_as_the_text_and_square() {
        for raw in ["|Tx|t", "|Tx:0|t", "|Tx:0:0|t"] {
            let lines = parse_markup(raw, WHITE);
            let icon = lines[0][0].icon.as_ref().expect("an icon");
            assert_eq!((icon.height, icon.width), (ICON_BASIS, ICON_BASIS), "{raw}");
        }
        let lines = parse_markup("|Tx:20|t", WHITE);
        let icon = lines[0][0].icon.as_ref().expect("an icon");
        assert_eq!((icon.height, icon.width), (20.0, 20.0));
    }

    /// A malformed escape draws nothing and takes no room; the rest of the line is intact. One
    /// with no close is no escape at all and reads as text.
    #[test]
    fn a_malformed_icon_escape_draws_nothing_and_keeps_the_line() {
        for raw in [
            "a|T|tb",
            "a|Tx:abc|tb",
            "a|Tx:-4|tb",
            "a|A:|ab",
            "a|A:Unknown:0:0|ab",
        ] {
            let lines = parse_markup(raw, WHITE);
            assert_eq!(lines.len(), 1, "{raw}");
            let text: String = lines[0].iter().map(|r| r.text.as_str()).collect();
            assert_eq!(text, "ab", "{raw}");
            assert!(lines[0].iter().all(|r| r.icon.is_none()), "{raw}");
            check_map(raw, "ab");
        }
        let lines = parse_markup("a|TInterface\\Icons\\Foo:16b", WHITE);
        assert_eq!(lines[0][0].text, "a|TInterface\\Icons\\Foo:16b");
    }

    /// `|A` reads the registry: its own size and shape when the escape gives 0, the art's
    /// rectangle as the crop.
    #[test]
    fn a_registered_atlas_resolves_to_its_art() {
        let atlases = InlineAtlases::default();
        atlases.set(
            "My-Gem",
            benilla_ui::markup::AtlasArt {
                file: "Interface\\AddOns\\X\\sheet".into(),
                width: 32.0,
                height: 16.0,
                coords: [0.25, 0.75, 0.5, 1.0],
            },
        );
        let icon = |raw: &str| {
            let lines = super::parse_markup(raw, WHITE, &atlases);
            let run = lines[0].iter().find(|r| r.icon.is_some()).expect("an icon");
            run.icon.clone().expect("checked")
        };
        let own = icon("x |A:my-gem:0:0|a y");
        assert_eq!(own.path, "Interface\\AddOns\\X\\sheet");
        assert_eq!((own.height, own.width), (16.0, 32.0), "the art's own size");
        assert_eq!(own.tex_coords, [0.25, 0.75, 0.5, 1.0]);
        let shaped = icon("|A:MY-GEM:8:0:2:3|a");
        assert_eq!(
            (shaped.height, shaped.width),
            (8.0, 16.0),
            "its shape at height 8"
        );
        assert_eq!(shaped.offset, [2.0, 3.0]);
        let both = icon("|A:my-gem:10:10|a");
        assert_eq!((both.height, both.width), (10.0, 10.0));
        // Unknown: nothing, and no room.
        let lines = super::parse_markup("x|A:other:0:0|ay", WHITE, &atlases);
        assert_eq!(lines[0].len(), 1);
        assert_eq!(lines[0][0].text, "xy");
    }

    /// Inside a link the icon is a run of the link, and the link's markup keeps the escape.
    #[test]
    fn an_icon_inside_a_link_belongs_to_the_link() {
        let lines = parse_markup("|Hitem:1|h[|Tx:0|tGem]|h", WHITE);
        let runs = &lines[0];
        assert_eq!(runs.len(), 3);
        let first = runs[0].link.as_ref().expect("linked");
        assert!(runs
            .iter()
            .all(|r| std::sync::Arc::ptr_eq(first, r.link.as_ref().expect("linked"))));
        assert_eq!(first.markup, "|Hitem:1|h[|Tx:0|tGem]|h");
    }

    /// A character in the icon range that came from the source is no icon: no face draws it, so
    /// it draws and prices nothing.
    #[test]
    fn a_stray_icon_character_in_the_source_draws_nothing() {
        let lines = parse_markup("a\u{F0010}b", WHITE);
        assert_eq!(lines[0][0].text, "ab");
        check_map("a\u{F0010}b", "ab");
    }

    #[test]
    fn an_icon_maps_one_drawn_character_onto_its_whole_escape() {
        let raw = "ab|TInterface\\Icons\\Foo:16|tcd";
        let close = raw.find("cd").unwrap();
        let (drawn, bounds) = visible_map(raw);
        assert_eq!(drawn.chars().count(), 5);
        assert_eq!(&bounds[..3], &[0, 1, 2]);
        // The icon character's inner bytes all sit at the escape's start, its end past `|t`.
        assert_eq!(&bounds[3..6], &[2, 2, 2]);
        assert_eq!(bounds[6], close);
        assert_eq!(bounds[bounds.len() - 1], raw.len());
        check_map(raw, &drawn);
    }

    #[test]
    fn hyperlink_runs_carry_the_link_and_strip_the_markers() {
        let lines = parse_markup("|cff1eff00|Hitem:2000:0:0:0|h[Another Helm]|h|r ok", WHITE);
        assert_eq!(lines[0].len(), 2);
        assert_eq!(lines[0][0].text, "[Another Helm]");
        assert_eq!(lines[0][0].color, [0x1e as f32 / 255.0, 1.0, 0.0, 1.0]);
        let info = lines[0][0].link.as_ref().expect("linked run");
        assert_eq!(info.link, "item:2000:0:0:0");
        assert_eq!(info.markup, "|Hitem:2000:0:0:0|h[Another Helm]|h");
        assert_eq!(lines[0][1].text, " ok");
        assert!(lines[0][1].link.is_none());
        assert_eq!(lines[0][1].color, WHITE);
    }

    #[test]
    fn color_change_inside_a_link_still_shares_one_link() {
        let lines = parse_markup("|Hplayer:Bob|h[|cffff0000Bob|r]|h", WHITE);
        assert_eq!(lines[0].len(), 3);
        let first = lines[0][0].link.as_ref().expect("linked");
        for run in &lines[0] {
            let l = run.link.as_ref().expect("all runs linked");
            assert!(std::sync::Arc::ptr_eq(first, l));
        }
        assert_eq!(first.link, "player:Bob");
        assert_eq!(first.markup, "|Hplayer:Bob|h[Bob]|h");
    }

    // ── visible_map ──

    /// Checks `visible_map` against `parse_markup` and the boundary map's invariants.
    fn check_map(raw: &str, expect_drawn: &str) -> Vec<usize> {
        let (drawn, bounds) = visible_map(raw);
        assert_eq!(drawn, expect_drawn, "drawn text of {raw:?}");
        let from_runs: String = parse_markup(raw, WHITE)
            .iter()
            .map(|l| l.iter().map(|r| r.text.as_str()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(drawn, from_runs, "visible_map agrees with parse_markup");
        assert_eq!(
            bounds.len(),
            drawn.len() + 1,
            "one boundary per drawn byte, plus the end"
        );
        for w in bounds.windows(2) {
            assert!(w[0] <= w[1], "monotonic: {bounds:?}");
        }
        for &b in &bounds {
            assert!(
                raw.is_char_boundary(b),
                "boundary {b} of {raw:?} is mid-char"
            );
        }
        bounds
    }

    /// A shift-clicked item link in the chat edit box: the last drawn glyph's boundary is just past
    /// the `]`, with `|h|r` still to come, so an end caret lands on the drawn width.
    #[test]
    fn an_item_link_maps_its_drawn_boundaries_onto_the_raw_buffer() {
        let raw = "|cffa335ee|Hitem:13984:0:0:0|h[The Plague Bearer]|h|r";
        let bounds = check_map(raw, "[The Plague Bearer]");
        // Before the leading escapes, where the reachable cursor set puts it (`|c`/`|H` absorb
        // forward).
        assert_eq!(bounds[0], 0);
        // The `]` glyph ends at drawn byte 19; its raw boundary is just past the `]`.
        let end = bounds[19];
        assert_eq!(&raw[end - 1..end], "]");
        assert_eq!(&raw[end..], "|h|r");
    }

    /// An escape between two visible chars: the boundary after `b` is 2, not 12.
    #[test]
    fn a_boundary_stops_before_a_following_escape() {
        assert_eq!(check_map("ab|cffff0000cd", "abcd"), vec![0, 1, 2, 13, 14]);
    }

    /// Text typed after a link sits past its `|r`, so its advances follow the drawn name.
    #[test]
    fn text_after_a_links_reset_maps_past_the_escape() {
        let raw = "|cffa335ee|Hitem:13984:0:0:0|h[The Plague Bearer]|h|rds";
        let bounds = check_map(raw, "[The Plague Bearer]ds");
        assert_eq!(&raw[bounds[19]..], "|h|rds");
        assert_eq!(bounds[bounds.len() - 1], raw.len());
    }

    #[test]
    fn visible_map_handles_plain_text_and_newlines() {
        assert_eq!(check_map("hello", "hello"), vec![0, 1, 2, 3, 4, 5]);
        // A newline draws as its own byte, and the map keeps crossing it.
        assert_eq!(
            check_map("ab\n|cffff0000cd|r", "ab\ncd"),
            vec![0, 1, 2, 3, 14, 15]
        );
        // A string that draws nothing has its one boundary at the start.
        assert_eq!(visible_map("|cffff0000|r"), (String::new(), vec![0]));
        assert_eq!(visible_map(""), (String::new(), vec![0]));
    }

    /// `||` draws one `|` from two raw bytes, `|n` and `\r\n` break the line, and `|T…|t` draws
    /// one icon.
    #[test]
    fn the_tokens_the_engine_grammar_added() {
        // `a||b`: the drawn `|` spans raw 1..3, so the boundary after it is 3.
        assert_eq!(check_map("a||b", "a|b"), vec![0, 1, 3, 4]);
        assert_eq!(parse_markup("a||b", WHITE)[0][0].text, "a|b");
        assert_eq!(parse_markup("a|nb", WHITE).len(), 2);
        assert_eq!(parse_markup("a\r\nb", WHITE).len(), 2);
        assert_eq!(check_map("a\r\nb", "a\nb"), vec![0, 1, 3, 4]);
        let (drawn, _) = visible_map("a|Tfoo|tb");
        assert_eq!(drawn.chars().count(), 3, "the escape draws one icon");
    }

    /// The line-count law (`0x5c2070`) where it differs from a split, and where it does not.
    #[test]
    fn a_trailing_break_does_not_open_a_line() {
        let n = |t: &str| fontstring_lines(t, [1.0, 1.0, 1.0, 1.0]).len();
        assert_eq!(n("\n"), 1, "a <BR/> block is ONE blank line");
        assert_eq!(n("a\n"), 1);
        // The item tooltip's set spacer, the reference's literal at `0x854b2c`.
        assert_eq!(n(" \n"), 1, "the set's blank gold spacer is one row");
        assert_eq!(n(""), 0, "an empty string is zero lines, height 0.0");
        // As a split counts them.
        assert_eq!(n("a"), 1);
        assert_eq!(n("a\nb"), 2);
        assert_eq!(
            n("\nbody\n"),
            2,
            "the reader's own padding: a blank line, then the body"
        );
        assert_eq!(n("\n\n"), 2);
        assert_eq!(n("a\n\nb"), 3);
        // `|n` is the same break token.
        assert_eq!(n("a|n"), 1);
        assert_eq!(n("a|nb"), 2);
    }

    #[test]
    fn a_malformed_escape_stays_visible_in_the_map() {
        check_map("a|cffzzb", "a|cffzzb");
        // A well-formed open with no close: no span, and the text still draws.
        check_map("|Hitem:1|h[Broken", "[Broken");
    }

    #[test]
    fn unterminated_link_degrades_to_plain_text() {
        let lines = parse_markup("|Hitem:1|h[Broken", WHITE);
        assert_eq!(lines[0].len(), 1);
        assert_eq!(lines[0][0].text, "[Broken");
        assert!(lines[0][0].link.is_none());
    }
}

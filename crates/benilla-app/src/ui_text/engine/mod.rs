//! The font engine: an on-demand glyph cache keyed by exact integer device-pixel size. The
//! reference keeps a `CGxFont` per face, flags and size `min(32, round(H · max(reqSize, 2/H)))`
//! (`0x5ca030` → `[CGxFont+0x24c]`), rasterizes each glyph on first use (`NewCodeDesc`,
//! `0x5cabd0`) into up to 8 pages (`[CGxFont+0x18c]`; cell setter `0x5cf360`, free-slot search
//! `0x5cf5a0`) with no subpixel phase, and draws it 1:1, as `CSimpleFontString` sets the
//! one-to-one bit (`+0x120 & 0x200`, `0x770dd3`): a string lays out at its raster size.
//!
//! Deviation: text the reference magnifies from a smaller raster is rasterized at its true size
//! here: a `SetTextHeight` size (the bit cleared at `0x771600`), an em past 32 px, and 3-D unit
//! names (`UNIT_NAME_FONT`, em 32, string flag `0x80`), because the 32 px cap is a raster-memory
//! budget that blurs big text on a modern display ([`super::FONTSTRING_EM_CAP`]).
//!
//! Deviation: a raster size past [`EXACT_PPEM`] is quantized to a [`RASTER_LADDER`] rung and the
//! quad scales the cell ([`raster_ppem`] says why), where the reference needs no ladder: its 32 px
//! cap means it only ever holds one size per face.
//!
//! Deviation: the reference flushes every glyph cache on a window resize (`0x5c2b50` →
//! `0x5ca6f0`); this keeps the old cells, because nameplate meshes bake UVs and a flush would
//! rebuild them every resize frame.
//!
//! Lock discipline: the render path and the script VM's measurer share this engine behind one lock,
//! so nothing may hold it across a call into the VM; a leaf entry point releases it on return.

mod faces;
mod gpu;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

use bevy::image::Image;
use bevy::math::Rect;
use bevy::prelude::*;
use cosmic_text::{
    Attrs, Buffer, CacheKey, Family, FontSystem, Metrics, Shaping, SwashCache, Wrap,
};

use benilla_assets::{LockRecover, WorldAssets};

use faces::{hhea_ascent_ratio, register_font, CLIENT_FONTS};
pub(crate) use gpu::{ensure_font_atlas, UiTextPlugin};

use super::outline::outlined_cell;
use super::pack::{Cell, Sheet};

/// The raster size floor in device pixels, the reference's `max(2, …)` (`0x5ca030`).
const MIN_PPEM: u16 = 2;

/// The raster size ceiling in device pixels, a backstop: reaching it is an upstream bug. The
/// reference's 32 px cap is applied in logical units, to UI text only ([`super::fontstring_em`]).
const MAX_PPEM: u16 = 256;

/// At or below this device size a glyph is rasterized at the exact size it draws at; above it,
/// [`raster_ppem`] quantizes the raster. 64 device px is a 34-unit font on a 1440p screen, over
/// the reference's own 32-unit one-to-one cap ([`super::FONTSTRING_EM_CAP`]), so nothing the
/// interface draws at one-to-one is quantized on any screen up to ~1440 px tall.
const EXACT_PPEM: u16 = 64;

/// The rungs a raster size above [`EXACT_PPEM`] snaps to: third-octave steps (×2^⅓ ≈ 1.26) from
/// [`EXACT_PPEM`] to [`MAX_PPEM`], so the whole band holds six raster sizes instead of 192.
const RASTER_LADDER: [u16; 7] = [EXACT_PPEM, 81, 102, 128, 161, 203, MAX_PPEM];

/// The size a glyph is rasterized at for a request of `ppem`: `ppem` itself at display sizes and
/// below, else the nearest [`RASTER_LADDER`] rung, the quad scaling the cell by `ppem / rung`
/// ([`TextEngine::cell`]).
///
/// Why: a 251 px glyph and a 257 px glyph are the same picture, and a canvas addon asks for a new
/// size every frame of a zoom — `MapCanvas.lua`'s `WorldMapCanvas` scales its child, so every
/// `FontString` under `WorldMapButton` gets `round(size · seam · canvasScale)` device px, a fresh
/// one per easing frame. Each one took its own cells, a 15-letter string at ~200 px fills a
/// quarter of the sheet, and the sheet is append-only ([`super::pack`]), so a glide exhausted it
/// every ~20 frames: grom's 2026-11-04 session logged **27** `glyph sheet full` resets in four
/// minutes, each dropping every cached glyph and re-rasterizing the whole interface next frame.
/// Quantizing the *raster* alone is what keeps this invisible: the metrics stay keyed by the true
/// `ppem` ([`TextEngine::chars`]), so no advance, pitch or measured extent moves by a texel.
///
/// Deviation from the reference, which does not need this: it caps every raster at 32 px
/// (`0x5ca030` → `[CGxFont+0x24c]`) and magnifies, so a zoom never asked it for a new size at all.
/// benilla rasterizes at the true size instead, because that cap is a raster-memory budget that
/// blurs big text on a modern display; the ladder is that budget, re-drawn at modern sizes.
fn raster_ppem(ppem: u16) -> u16 {
    if ppem <= EXACT_PPEM {
        return ppem;
    }
    let p = u32::from(ppem);
    for rungs in RASTER_LADDER.windows(2) {
        // The geometric midpoint of the two rungs, as an integer ratio test so no float rounding
        // decides a rung: `p <= sqrt(lo·hi)` ⇔ `p² <= lo·hi`, and `p ≤ 256` keeps `p²` in `u32`.
        if p * p <= u32::from(rungs[0]) * u32::from(rungs[1]) {
            return rungs[0];
        }
    }
    MAX_PPEM
}

/// A cell holding more than this fraction of the sheet's texels gets a line in the log naming the
/// string that asked for it ([`TextEngine::note_loud_cell`]). 1/1024 is a 64×64 cell, which the
/// client faces reach somewhere past 90 device px: one 13-glyph string there is over a hundredth
/// of the sheet per raster rung, and a dozen regions' worth is the whole cache.
///
/// Tuned to fire rather than to stay quiet. A screen tall enough reaches it with the stock zone
/// banner (`ZoneTextFont`, 32 units after the cap) and will say so once per face; that is the
/// price of a log that answers "what asked for a 257 px glyph?" without a second session.
const LOUD_CELL_SHARE: u64 = 1024;

// ── The cache's own types ──

struct Face {
    id: fontdb::ID,
    path: String,
    family: String,
    /// The CSS axes the shaper matches on, read off the face ([`faces::Registered`]).
    weight: fontdb::Weight,
    style: fontdb::Style,
    stretch: fontdb::Stretch,
    /// `hhea.asc / (asc + |desc|)`; Friz's 0.794 when the tables do not parse.
    ascent_ratio: f32,
}

/// `(face, glyph, raster ppem, outline radius)`: one bitmap per rasterized device-pixel size,
/// which is the requested size at display sizes and a [`RASTER_LADDER`] rung above them.
type GlyphKey = (fontdb::ID, u16, u16, u8);

/// One rasterized cell, all in physical px; the layout divides by [`TextEngine::dpi`].
#[derive(Clone, Copy, Debug)]
pub(super) struct GlyphInfo {
    pub(super) uv: Rect,
    pub(super) px_w: f32,
    pub(super) px_h: f32,
    /// Swash convention: `left` rightward from the pen, `top` upward from the baseline.
    pub(super) bearing_x: f32,
    pub(super) bearing_top: f32,
}

/// One glyph a character shaped to: what the pen needs, with no bitmap.
#[derive(Clone, Copy, Debug)]
pub(super) struct GlyphRef {
    pub(super) glyph_id: u16,
    /// Swash's raster key at zero subpixel offset, so another outline radius needs no re-shaping.
    key: CacheKey,
    /// The face's advance in physical px, unfloored; [`super::layout::client_step`] floors it.
    pub(super) advance: f32,
    /// Offset from the baseline in physical px; 0 for every glyph the four client faces shape.
    pub(super) y_off: f32,
}

/// One character at one `(face, ppem)`. The step law's bias is per glyph, so a character shaping
/// to two glyphs would take two ([`super::layout::client_step`]); in the client faces none does.
pub(super) struct CharCell {
    pub(super) glyphs: Vec<GlyphRef>,
    /// Σ `advance.floor()` over the glyphs in physical px, the width law's per-character term.
    pub(super) floor_sum: f32,
}

/// What the cache instrument (`WOW_GLYPH_CACHE=1`) counts.
#[derive(Default, Clone, Copy)]
struct CacheStats {
    chars_shaped: u64,
    cells_rasterized: u64,
    resets: u64,
}

// ── The engine ──

/// The two stores a font path can come from: the patch chain, then the AddOns folder.
struct FontSource {
    chain: Arc<Mutex<benilla_formats::Chain>>,
    /// `ui_script::addons::root()`; `None` under `$WOW_CAPTURE`, which keeps a capture hermetic.
    loose_root: Option<std::path::PathBuf>,
}

/// The font engine: faces, the two caches, and the texture sheet.
pub(crate) struct TextEngine {
    font_system: FontSystem,
    swash: SwashCache,
    faces: Vec<Face>,
    /// Lowercased font path to face index: the four client faces, then any path loaded on demand.
    path_to_face: HashMap<String, usize>,
    /// Where an unmapped face is read from; `None` only in a VM with no install.
    source: Option<FontSource>,
    /// Paths that failed to load, read and warned once; a font file does not appear mid-session.
    missing_fonts: HashSet<String>,
    default_face: usize,
    /// The window's `scale_factor`. Every raster size derives from it ([`Self::ppem`]), so a
    /// change invalidates no cell, only the measures taken under the old value.
    dpi: f32,
    /// `(face, ppem, char)` to pen metrics; never touches the GPU, so the VM's measurer fills it.
    chars: HashMap<(usize, u16, char), CharCell>,
    /// [`GlyphKey`] to cell; `None` for no ink or no room, so a miss is paid once.
    cells: HashMap<GlyphKey, Option<GlyphInfo>>,
    /// `(face, raster ppem, radius)` already reported by [`LOUD_CELL_SHARE`], so a display-size
    /// string names itself once and not once per letter per frame.
    loud_cells: HashSet<(fontdb::ID, u16, u8)>,
    sheet: Sheet,
    /// Bumped on a [reset][Sheet::reset], the only event that moves a UV, so it is what a
    /// cross-frame holder of glyph UVs ([`crate::nameplates`]) watches.
    generation: u64,
    /// Set when an allocation failed; acted on at the frame boundary, never mid-string.
    reset_pending: bool,
    complained: HashSet<char>,
    substituted: HashSet<usize>,
    over_ceiling: bool,
    stats: CacheStats,
    /// The script VM's `C_Texture.RegisterAtlas` names, which `|A` markup resolves through;
    /// seated with the measurer ([`crate::ui_script::extract::seat_text_measurer`]).
    inline_atlases: benilla_ui::markup::InlineAtlases,
}

/// A `cosmic-text` font system over an empty database: the client's faces are the only faces.
/// `FontSystem::new()` loads the system fonts, and `get_font_matches` shapes with the first face in
/// the database that can draw a character, so a system face would silently stand in for a client
/// face. A character no client or addon face carries draws nothing, as in the reference, and
/// measures 0. The locale only picks which language's family name a face answers to.
fn client_font_system() -> FontSystem {
    FontSystem::new_with_locale_and_db("en-US".to_string(), fontdb::Database::new())
}

impl TextEngine {
    /// Register the client TTFs off the patch chain; `None`, and no text, without Friz Quadrata.
    fn load(world_assets: &WorldAssets, images: &Assets<Image>, dpi: f32) -> Option<Self> {
        let mut font_system = client_font_system();
        let mut faces: Vec<Face> = Vec::new();
        let mut path_to_face = HashMap::new();
        for &path in CLIENT_FONTS {
            let bytes = {
                let chain = world_assets.chain.lock_recover();
                match chain.read(path) {
                    Ok(b) => b,
                    Err(e) => {
                        warn!("ui_text: failed to read {path} from the patch chain: {e:#}");
                        continue;
                    }
                }
            };
            let ascent_ratio = hhea_ascent_ratio(&bytes).unwrap_or(0.794);
            match register_font(&mut font_system, path, bytes) {
                Ok(r) => {
                    path_to_face.insert(path.to_ascii_lowercase(), faces.len());
                    faces.push(Face {
                        id: r.id,
                        path: path.to_string(),
                        family: r.family,
                        weight: r.weight,
                        style: r.style,
                        stretch: r.stretch,
                        ascent_ratio,
                    });
                }
                Err(e) => warn!("ui_text: failed to register {path}: {e:#}"),
            }
        }
        let default_face = *path_to_face.get(&CLIENT_FONTS[0].to_ascii_lowercase())?;
        info!(
            "ui_text: font engine ready — {} face(s), glyphs rasterized on demand at {dpi}× \
             device pixels",
            faces.len()
        );
        Some(Self {
            font_system,
            swash: SwashCache::new(),
            faces,
            path_to_face,
            source: Some(FontSource {
                chain: world_assets.chain.clone(),
                loose_root: crate::ui_script::addons::root(),
            }),
            missing_fonts: HashSet::new(),
            default_face,
            dpi,
            chars: HashMap::new(),
            cells: HashMap::new(),
            loud_cells: HashSet::new(),
            sheet: Sheet::new(images),
            generation: 0,
            reset_pending: false,
            complained: HashSet::new(),
            substituted: HashSet::new(),
            over_ceiling: false,
            stats: CacheStats::default(),
            inline_atlases: benilla_ui::markup::InlineAtlases::default(),
        })
    }

    /// The face a font path resolves to, loading it on first use: `SetFont`, `<FontString font=>`
    /// and `CreateFont` take any path, an addon's own TTF included. A path that will not load
    /// warns once and falls back to Friz; the reference leaves the string on the font object it
    /// inherits when a `CGxFont` fails to build.
    pub(super) fn face_for(&mut self, path: Option<&str>) -> usize {
        let Some(p) = path.filter(|p| !p.is_empty()) else {
            return self.default_face;
        };
        let key = p.to_ascii_lowercase();
        if let Some(&i) = self.path_to_face.get(&key) {
            return i;
        }
        if self.missing_fonts.contains(&key) {
            return self.default_face;
        }
        match self.load_face(p, &key) {
            Some(i) => i,
            None => {
                warn!(
                    "ui_text: font miss: '{p}' does not resolve in the patch chain or the AddOns \
                     folder — falling back to {}",
                    CLIENT_FONTS[0]
                );
                self.missing_fonts.insert(key);
                self.default_face
            }
        }
    }

    fn load_face(&mut self, path: &str, key: &str) -> Option<usize> {
        let source = self.source.as_ref()?;
        let bytes = read_font_bytes(source, path)?;
        let ascent_ratio = hhea_ascent_ratio(&bytes).unwrap_or(0.794);
        let r = register_font(&mut self.font_system, path, bytes)
            .inspect_err(|e| warn!("ui_text: failed to register {path}: {e:#}"))
            .ok()?;
        let index = self.faces.len();
        self.faces.push(Face {
            id: r.id,
            path: path.to_string(),
            family: r.family,
            weight: r.weight,
            style: r.style,
            stretch: r.stretch,
            ascent_ratio,
        });
        self.path_to_face.insert(key.to_string(), index);
        info!(
            "ui_text: loaded font face {path} — it declares family {:?}, registered as {:?}",
            r.declared, self.faces[index].family
        );
        Some(index)
    }

    /// The size law: a logical height becomes the integer device-pixel size it is rasterized,
    /// measured and drawn at, the reference's `round((height/768)·deviceH)` with the 768 seam
    /// already folded into `logical` by [`super::drawn_px`].
    pub(super) fn ppem(&mut self, logical: f32) -> u16 {
        let px = (logical * self.dpi).round();
        if !px.is_finite() {
            return MIN_PPEM;
        }
        if px > f32::from(MAX_PPEM) && !self.over_ceiling {
            self.over_ceiling = true;
            warn!(
                "ui_text: a {logical} logical-px request rasterizes at {px} device px, past the \
                 {MAX_PPEM} ceiling — clamped. A size this large is an upstream bug, not a font."
            );
        }
        (px as i64).clamp(i64::from(MIN_PPEM), i64::from(MAX_PPEM)) as u16
    }

    /// The logical height a ppem draws at. Pitch, block height and every measured extent use it,
    /// not the requested height, so they match the rounded size on screen.
    pub(super) fn logical_size(&self, ppem: u16) -> f32 {
        f32::from(ppem) / self.dpi
    }

    /// Physical px per logical px, the divisor that brings cell metrics into logical space.
    pub(super) fn dpi(&self) -> f32 {
        self.dpi
    }

    /// The face's ascender fraction, the `[CGxFont+0x17c]` term each line's baseline seats on.
    pub(super) fn ascent_ratio_of(&self, face: usize) -> f32 {
        self.faces.get(face).map_or(0.794, |f| f.ascent_ratio)
    }

    /// The logical size a request actually draws at, for world-pass callers that normalize their
    /// own geometry against the size law ([`crate::nameplates`]).
    pub(crate) fn drawn_size(&mut self, logical: f32) -> f32 {
        let ppem = self.ppem(logical);
        self.logical_size(ppem)
    }

    /// [`Self::ascent_ratio_of`] by font path, for a caller that already holds the lock.
    pub(crate) fn ascent_ratio(&mut self, path: Option<&str>) -> f32 {
        let face = self.face_for(path);
        self.ascent_ratio_of(face)
    }

    /// Shape and rasterize whatever `text` lacks at this `(face, ppem, radius)`, so every lookup
    /// after it hits; the reference does this per character in its layout kernels (`0x5cabd0`).
    /// `AllGlyphsCached` (`0x5c9fa0`) is not this: it gates geometry invalidation after eviction.
    pub(super) fn ensure_str(&mut self, face: usize, ppem: u16, radius: u8, text: &str) {
        for ch in text.chars() {
            self.ensure_char(face, ppem, Some(radius), ch, text);
        }
    }

    /// [`Self::ensure_str`] without the raster: shape what is missing, so a string that is measured
    /// and never drawn never touches the sheet. Deviation: the reference's measure kernels
    /// (`0x5c6940`, `0x5c6b70`, `0x5c6c50`, `0x5c7300`, `0x5c7470`) rasterize each character, but
    /// the step law reads only the advance, so skipping the bitmap changes no width.
    pub(super) fn ensure_metrics(&mut self, face: usize, ppem: u16, text: &str) {
        for ch in text.chars() {
            self.ensure_char(face, ppem, None, ch, text);
        }
    }

    /// The atlas names `|A` markup resolves through.
    pub(super) fn inline_atlases(&self) -> &benilla_ui::markup::InlineAtlases {
        &self.inline_atlases
    }

    /// Seat the VM's atlas registry ([`benilla_ui::script::UiScript::inline_atlases`]).
    pub(crate) fn set_inline_atlases(&mut self, atlases: benilla_ui::markup::InlineAtlases) {
        self.inline_atlases = atlases;
    }

    /// Set the DPI under a test. Otherwise only `gpu::publish_sheet` sets it, at the frame
    /// boundary: a mid-frame change would put two raster sizes in one laid-out string.
    #[cfg(test)]
    pub(super) fn set_dpi_for_test(&mut self, dpi: f32) {
        self.dpi = dpi;
    }

    /// One character: shape it alone into its [`CharCell`] and rasterize its glyphs at `radius`.
    /// Alone, so the width sum holds each face's own advance with no neighbour term (kerning is
    /// dropped, per the `ui_text` module doc) and one table answers a measure and a draw.
    ///
    /// `owner` is the whole string `ch` came out of, carried for the diagnostics below and read
    /// nowhere else. A character alone does not say where it came from: two of these warnings are
    /// about a character that should not be in a 1.12 string at all, and the string names the
    /// producer where `U+FFFD` on its own named nothing for a whole session's log; the third
    /// ([`LOUD_CELL_SHARE`]) is about a *size*, and there the string is the only thing that says
    /// which region asked.
    fn ensure_char(&mut self, face: usize, ppem: u16, radius: Option<u8>, ch: char, owner: &str) {
        if let Some(known) = self.chars.get(&(face, ppem, ch)) {
            let Some(radius) = radius else { return };
            // The pen metrics are cached; the cells for this radius may not be.
            let glyphs = known.glyphs.clone();
            let Some(id) = self.faces.get(face).map(|f| f.id) else {
                return;
            };
            for g in &glyphs {
                self.ensure_cell(id, ppem, radius, g, ch, owner);
            }
            return;
        }
        // An inline icon's stand-in character is priced by the layout, never shaped.
        if super::markup::icon_width(ch).is_some() {
            return;
        }
        // A control character (`\n`, which the markup parser takes as a line break) has no glyph
        // by design: an empty cell, before any shaping, so it neither re-shapes nor warns.
        if ch.is_control() {
            self.chars.insert(
                (face, ppem, ch),
                CharCell {
                    glyphs: Vec::new(),
                    floor_sum: 0.0,
                },
            );
            return;
        }
        let Some(f) = self.faces.get(face) else {
            return;
        };
        let (face_id, family, weight, style, stretch) =
            (f.id, f.family.clone(), f.weight, f.style, f.stretch);
        let attrs = Attrs::new()
            .family(Family::Name(&family))
            .weight(weight)
            .style(style)
            .stretch(stretch);
        let px = f32::from(ppem);
        let mut glyphs: Vec<GlyphRef> = Vec::new();
        let mut floor_sum = 0.0f32;
        let mut shaped_by = None;
        {
            let mut buf = Buffer::new(&mut self.font_system, Metrics::new(px, px));
            buf.set_wrap(&mut self.font_system, Wrap::None);
            let mut one = [0u8; 4];
            buf.set_text(
                &mut self.font_system,
                ch.encode_utf8(&mut one),
                &attrs,
                Shaping::Advanced,
                None,
            );
            buf.shape_until_scroll(&mut self.font_system, false);
            for run in buf.layout_runs() {
                for g in run.glyphs {
                    // A lone first glyph sits at x = y = 0: the zero-subpixel raster key.
                    let physical = g.physical((0.0, 0.0), 1.0);
                    shaped_by.get_or_insert(g.font_id);
                    glyphs.push(GlyphRef {
                        glyph_id: g.glyph_id,
                        key: physical.cache_key,
                        advance: g.w,
                        y_off: g.y,
                    });
                    floor_sum += g.w.floor();
                }
            }
        }
        // The family named here is this face's own ([`faces::register_font`]), so a collision with
        // another file's name table can no longer put a sibling in front. What is left is the
        // shaper's per-character fallback: it walks the rest of the database for a face that has
        // the codepoint, and that face's metrics are what this character draws and measures at.
        if let Some(got) = shaped_by.filter(|&got| got != face_id) {
            if self.substituted.insert(face) {
                let got_name = self
                    .font_system
                    .db()
                    .face(got)
                    .map_or_else(|| format!("{got:?}"), |i| i.post_script_name.clone());
                let want = self.faces.get(face).map_or("?", |f| f.path.as_str());
                warn!(
                    "ui_text: '{want}' (weight {}, style {style:?}) has no glyph for {ch:?} in \
                     {} — the shaper fell back to {got_name}, so this character draws and \
                     measures in another face",
                    weight.0,
                    owner_context(owner, ch)
                );
            }
        }
        if glyphs.is_empty() {
            // No face shaped it: it draws and measures nothing, and warns once.
            if self.complained.insert(ch) {
                warn!(
                    "ui_text: no glyph for {ch:?} in any registered face, in {}",
                    owner_context(owner, ch)
                );
            }
            // Cache the miss as an empty cell, or every frame's pre-warm shapes it again.
            self.chars.insert(
                (face, ppem, ch),
                CharCell {
                    glyphs,
                    floor_sum: 0.0,
                },
            );
            return;
        }
        self.stats.chars_shaped += 1;
        if let Some(radius) = radius {
            for g in &glyphs {
                let g = *g;
                self.ensure_cell(face_id, ppem, radius, &g, ch, owner);
            }
        }
        self.chars
            .insert((face, ppem, ch), CharCell { glyphs, floor_sum });
    }

    /// Rasterize and pack one glyph's cell at [`raster_ppem`]`(ppem)`, unless it is already there.
    /// `ch` and `owner` only name the producer in the [`LOUD_CELL_SHARE`] line.
    fn ensure_cell(
        &mut self,
        face_id: fontdb::ID,
        ppem: u16,
        radius: u8,
        g: &GlyphRef,
        ch: char,
        owner: &str,
    ) {
        let raster_px = raster_ppem(ppem);
        let key: GlyphKey = (face_id, g.glyph_id, raster_px, radius);
        if self.cells.contains_key(&key) {
            return;
        }
        // `g.key` is the zero-phase raster key the shaper handed back at the *requested* size; a
        // quantized raster asks swash for the same glyph of the same face at the rung's size
        // instead, every other dimension of the key untouched. At a size the ladder does not
        // touch the key is passed through, so the exact path is bit-for-bit what it always was.
        let mut raster_key = g.key;
        if raster_px != ppem {
            raster_key.font_size_bits = f32::from(raster_px).to_bits();
        }
        let raster = {
            let Self {
                swash, font_system, ..
            } = self;
            swash
                .get_image(font_system, raster_key)
                .as_ref()
                .map(|i| (i.placement, i.data.clone()))
        };
        let Some((placement, cov)) = raster else {
            self.cells.insert(key, None);
            return;
        };
        let (w, h) = (placement.width, placement.height);
        if w == 0 || h == 0 {
            // Whitespace / zero-ink glyph: real metrics, no cell.
            self.cells.insert(key, None);
            return;
        }
        self.stats.cells_rasterized += 1;
        // An outlined cell grows by `pad` each side and its bearings move out; the advance stays.
        let (uv, cell_w, cell_h, bx, bt) = if radius == 0 {
            (
                self.sheet.alloc(w, h, &Cell::Coverage(&cov)),
                w,
                h,
                placement.left as f32,
                placement.top as f32,
            )
        } else {
            let (rgba, ow, oh, pad) = outlined_cell(&cov, w, h, radius, self.dpi);
            (
                self.sheet.alloc(ow, oh, &Cell::Rgba(&rgba)),
                ow,
                oh,
                placement.left as f32 - pad as f32,
                placement.top as f32 + pad as f32,
            )
        };
        self.note_loud_cell(face_id, raster_px, radius, cell_w, cell_h, ppem, ch, owner);
        match uv {
            Some(uv) => {
                self.cells.insert(
                    key,
                    Some(GlyphInfo {
                        uv,
                        px_w: cell_w as f32,
                        px_h: cell_h as f32,
                        bearing_x: bx,
                        bearing_top: bt,
                    }),
                );
            }
            None => self.note_exhausted(key),
        }
    }

    /// One letter taking [`LOUD_CELL_SHARE`] of the whole glyph sheet, named with the string that
    /// asked for it, once per `(face, raster size, radius)`.
    ///
    /// Why: the sheet filling says only *that* it filled. A whole session's log said it 27 times
    /// and named nothing, and finding the producer meant reasoning backwards from a canvas scale
    /// in another subsystem's trace to an addon's source. The string is what identifies it:
    /// `"35.1, 63.9"` is Atlas-CFM's map cursor readout (`CFMAtlas/AtlasUI.lua:609`) and nothing
    /// else, where "a 128 px cell" names every FontString in the interface at once.
    #[expect(
        clippy::too_many_arguments,
        reason = "a diagnostic, and every term is in the line"
    )]
    fn note_loud_cell(
        &mut self,
        face_id: fontdb::ID,
        raster_px: u16,
        radius: u8,
        cell_w: u32,
        cell_h: u32,
        ppem: u16,
        ch: char,
        owner: &str,
    ) {
        let (_, total) = self.sheet.occupancy();
        let texels = u64::from(cell_w) * u64::from(cell_h);
        if texels * LOUD_CELL_SHARE < total || !self.loud_cells.insert((face_id, raster_px, radius))
        {
            return;
        }
        let path = self
            .faces
            .iter()
            .find(|f| f.id == face_id)
            .map_or("?", |f| f.path.as_str());
        let drawn = if raster_px == ppem {
            String::new()
        } else {
            format!(", drawn at {ppem} px")
        };
        warn!(
            "ui_text: a {raster_px} px cell for {ch:?} in '{path}' (outline radius {radius}) is \
             {cell_w}×{cell_h} texels, 1/{} of the glyph sheet{drawn} — asked for by {}. \
             Display-size text: a FontString inside a zoomed canvas, a SetTextHeight, or a large \
             screen.",
            total / texels.max(1),
            owner_context(owner, ch)
        );
    }

    /// The sheet could not fit a cell: record it empty, so the glyph is missing for at most one
    /// frame, and ask for a reset at the frame boundary, not here, where glyphs already pushed this
    /// frame hold UVs into the sheet. Deviation: the reference evicts the least recently used glyph
    /// and repacks its hole (`0x5cad2b`, over `[CGxFont+0x64..0x6c]`); this drops every cell,
    /// because a shelf allocator cannot reclaim an interior cell and the sheet is far larger than
    /// the reference's 256×256 pages.
    ///
    /// It stays a `warn!`, and should stay rare: what used to fill the sheet was one zooming
    /// canvas minting a new raster size per frame, which [`raster_ppem`] now folds into six, and
    /// the line above it names any single cell big enough to matter ([`LOUD_CELL_SHARE`]). A reset
    /// still costs the next frame every glyph on screen, so it is not an `info!`.
    fn note_exhausted(&mut self, key: GlyphKey) {
        self.cells.insert(key, None);
        if !self.reset_pending {
            self.reset_pending = true;
            let (used, total) = self.sheet.occupancy();
            warn!(
                "ui_text: glyph sheet full ({used}/{total} texels, {} cells) — resetting at the \
                 frame boundary",
                self.cells.len()
            );
        }
    }

    /// One character's pen metrics, once ensured; a character no face shapes has no glyphs.
    pub(super) fn char_cell(&self, face: usize, ppem: u16, ch: char) -> Option<&CharCell> {
        self.chars.get(&(face, ppem, ch))
    }

    /// One glyph's cell, in the requested size's device px; `None` for a zero-ink glyph, and for
    /// one frame after the sheet fills.
    ///
    /// Above [`EXACT_PPEM`] the cell was rasterized at a [`RASTER_LADDER`] rung, so every term of
    /// the returned [`GlyphInfo`] — extent and both bearings — scales by `ppem / rung` here, and
    /// no caller learns that the bitmap is another size: the quad lands on the same device pixels
    /// and samples a cell at most a third of an octave off. The pen step is untouched, because it
    /// comes off the shaper at the true `ppem` ([`CharCell`]), which is what keeps a measure, a
    /// wrap and a drawn line in agreement through a zoom.
    pub(super) fn cell(
        &self,
        face: usize,
        ppem: u16,
        radius: u8,
        glyph_id: u16,
    ) -> Option<GlyphInfo> {
        let id = self.faces.get(face)?.id;
        let raster_px = raster_ppem(ppem);
        let info = self
            .cells
            .get(&(id, glyph_id, raster_px, radius))
            .copied()
            .flatten()?;
        if raster_px == ppem {
            return Some(info);
        }
        let s = f32::from(ppem) / f32::from(raster_px);
        Some(GlyphInfo {
            uv: info.uv,
            px_w: info.px_w * s,
            px_h: info.px_h * s,
            bearing_x: info.bearing_x * s,
            bearing_top: info.bearing_top * s,
        })
    }

    /// The one texture every glyph quad samples.
    pub(super) fn sheet_image(&self) -> Handle<Image> {
        self.sheet.handle()
    }
}

// ── The Bevy face of it ──

/// The font engine as the app holds it: one [`TextEngine`] behind one lock, shared with the
/// script VM's synchronous measurer ([`super::AtlasMeasurer`]), plus the per-region ellipsis memo.
#[derive(Resource)]
pub(crate) struct UiFontAtlas {
    engine: Arc<Mutex<TextEngine>>,
    /// Mirrored from the engine each frame, so the extract gate reads it without the lock.
    pub(crate) generation: u64,
    /// Per-region ellipsis display strings, the reference's `CGxString+0xf8` cache.
    pub(super) ellipsis: super::EllipsisMemo,
}

impl UiFontAtlas {
    /// Take the engine lock; release it before anything that can re-enter through the measurer.
    pub(crate) fn lock(&self) -> MutexGuard<'_, TextEngine> {
        self.engine
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The shared engine, for the VM's measurer.
    pub(crate) fn engine(&self) -> Arc<Mutex<TextEngine>> {
        Arc::clone(&self.engine)
    }

    /// The one texture every glyph draws from, stable for the life of the process, for world-pass
    /// consumers ([`crate::nameplates`]) that bind glyph cells onto 3-D geometry.
    pub(crate) fn image(&self) -> Handle<Image> {
        self.lock().sheet_image()
    }
}

/// How much of the owning string a glyph diagnostic prints, in characters.
const OWNER_CONTEXT_CHARS: usize = 80;

/// The string a warned-about character sits in, as a diagnostic phrase.
///
/// Why it exists: a session logged `'Fonts\FRIZQT__.TTF' … has no glyph for '\u{fffd}'` and that
/// was the whole line. `U+FFFD` is *minted*, never typed — something decoded bytes that were not
/// UTF-8 — and the character alone names neither the decoder nor the string, so the hunt had
/// nowhere to start. Ruled out by hand, so the next log does not repeat the work: the realm's own
/// FrameXML chain (297 `.lua`/`.xml`/`.toc` winners), all 155 `DBFilesClient` string blocks,
/// every installed addon's sources and this player's whole `benilla-config` are each valid UTF-8
/// end to end, and nothing on disk holds the `EF BF BD` bytes. So the producer builds its string
/// at runtime — a `strsub` through the middle of a multi-byte sequence, a `\ddd` escape, or one of
/// the engine's own lossy decodes (`protocol::wire::read_cstring`,
/// `binding_abi::text_arg`) — and the string is the thing that identifies it.
///
/// `escape_debug` so a control byte or a `|c` colour code cannot forge log structure, and the
/// character's own byte offset so a long string still says *where*.
fn owner_context(owner: &str, ch: char) -> String {
    let at = owner.find(ch).map(|b| b.to_string());
    let head: String = owner.chars().take(OWNER_CONTEXT_CHARS).collect();
    let elided = if head.len() < owner.len() { "…" } else { "" };
    format!(
        "\"{}{elided}\" (byte {})",
        head.escape_debug(),
        at.as_deref().unwrap_or("?")
    )
}

/// Read one font path by the rule every by-path addon asset follows, chain first
/// ([`benilla_assets::read_chain_or_loose`]).
fn read_font_bytes(source: &FontSource, path: &str) -> Option<Vec<u8>> {
    benilla_assets::read_chain_or_loose(&source.chain, source.loose_root.as_deref(), path)
}

/// A real-font engine for a test, the client faces off the patch chain; `None` without an install
/// or when the chain or a face will not open, and every caller then skips.
#[cfg(test)]
pub(crate) fn test_engine(dpi: f32) -> Option<TextEngine> {
    let data = benilla_formats::wow_data()?;
    let chain = benilla_formats::open_chain(&data).ok()?;
    let mut font_system = client_font_system();
    let mut faces: Vec<Face> = Vec::new();
    let mut path_to_face = HashMap::new();
    for &path in CLIENT_FONTS {
        let Ok(bytes) = chain.read(path) else {
            continue;
        };
        let ascent_ratio = hhea_ascent_ratio(&bytes).unwrap_or(0.794);
        let r = register_font(&mut font_system, path, bytes).ok()?;
        path_to_face.insert(path.to_ascii_lowercase(), faces.len());
        faces.push(Face {
            id: r.id,
            path: path.to_string(),
            family: r.family,
            weight: r.weight,
            style: r.style,
            stretch: r.stretch,
            ascent_ratio,
        });
    }
    let default_face = *path_to_face.get(&CLIENT_FONTS[0].to_ascii_lowercase())?;
    Some(TextEngine {
        font_system,
        swash: SwashCache::new(),
        faces,
        path_to_face,
        // The same chain the four client faces were just read from, so a test can ask for a fifth.
        source: Some(FontSource {
            chain: Arc::new(Mutex::new(chain)),
            loose_root: None,
        }),
        missing_fonts: HashSet::new(),
        default_face,
        dpi,
        chars: HashMap::new(),
        cells: HashMap::new(),
        loud_cells: HashSet::new(),
        sheet: Sheet::new(&Assets::<Image>::default()),
        generation: 0,
        reset_pending: false,
        complained: HashSet::new(),
        substituted: HashSet::new(),
        over_ceiling: false,
        stats: CacheStats::default(),
        inline_atlases: benilla_ui::markup::InlineAtlases::default(),
    })
}

/// The client font paths, for tests that name a face.
#[cfg(test)]
pub(super) const TEST_FACES: &[&str] = CLIENT_FONTS;

#[cfg(test)]
impl UiFontAtlas {
    /// [`test_engine`] as the app holds it, for a host test that draws text; `None` as there.
    pub(crate) fn for_test(dpi: f32) -> Option<Self> {
        Some(UiFontAtlas {
            engine: Arc::new(Mutex::new(test_engine(dpi)?)),
            generation: 0,
            ellipsis: crate::ui_text::EllipsisMemo::default(),
        })
    }
}

#[cfg(test)]
mod differential_tests {
    use super::*;

    /// Names, item names, prose, ligature and kerning bait, the Latin-1 tail and the money digits.
    const CORPUS: &[&str] = &[
        "",
        " ",
        "Onewarrior",
        "Probezero",
        "Small Brown Pouch",
        "Staff of the Shadow Flame",
        "The affluent fiend's fickle offer",
        "fi fl ffi ffl ff",
        "AV Ta Wo Yo LT P, r. v.",
        "0123456789",
        "Grüße, Ärger; élan côté",
        "!@#$%^&*()_+-=[]{}|;':\",./<>?",
    ];

    /// In the client fonts a string's glyphs are its characters' glyphs concatenated, the property
    /// [`TextEngine::ensure_char`] rests on; a ligature or contextual substitution would break it.
    #[test]
    fn a_character_walk_selects_what_the_whole_string_selects() {
        let Some(mut e) = test_engine(1.0) else {
            eprintln!("skipping: no install / patch chain");
            return;
        };
        let mut checked = 0usize;
        for dpi in [1.0f32, 2.0] {
            e.set_dpi_for_test(dpi);
            for face in 0..e.faces.len() {
                let family = e.faces[face].family.clone();
                // A small and a large size, so a size-dependent substitution cannot hide.
                for ppem in [10u16, 20] {
                    for text in CORPUS {
                        let (want, _) = shape_whole(&mut e, &family, ppem, text);
                        e.ensure_metrics(face, ppem, text);
                        let got: Vec<u16> = text
                            .chars()
                            .filter_map(|c| e.char_cell(face, ppem, c))
                            .flat_map(|c| c.glyphs.iter().map(|g| g.glyph_id))
                            .collect();
                        assert_eq!(
                            got, want,
                            "{family} @{ppem} dpi {dpi}: {text:?} — the character walk and the \
                             whole-string shaping must select the same glyphs"
                        );
                        checked += 1;
                    }
                }
            }
        }
        assert!(
            checked > 0,
            "no client font was readable — nothing was proven"
        );
    }

    /// The width is the sum of per-glyph steps off each glyph's own advance, and differs from
    /// whole-string shaping, which kerns: the reference kerns only negative pairs, rounded up
    /// (`ComputeStep`, `0x5ca2d0`), and this drops even those, so shaping whole runs is no fix.
    #[test]
    fn the_width_is_the_unkerned_per_character_sum() {
        let Some(mut e) = test_engine(1.0) else {
            eprintln!("skipping: no install / patch chain");
            return;
        };
        let mut kerning_seen = 0usize;
        for dpi in [1.0f32, 2.0] {
            e.set_dpi_for_test(dpi);
            for face in 0..e.faces.len() {
                let family = e.faces[face].family.clone();
                for ppem in [10u16, 20] {
                    // Both step biases: plain/NORMAL (+1) and THICK (+2).
                    for step_extra in [1.0f32, 2.0] {
                        for text in CORPUS {
                            let got = super::super::layout::measure_line_width_for_test(
                                &mut e, face, ppem, step_extra, text,
                            );
                            let by_glyph: f32 = text
                                .chars()
                                .filter_map(|c| e.char_cell(face, ppem, c))
                                .flat_map(|c| c.glyphs.iter())
                                .map(|g| g.advance.floor() + step_extra)
                                .sum::<f32>()
                                / dpi;
                            assert_eq!(
                                got, by_glyph,
                                "{family} @{ppem} dpi {dpi} extra {step_extra}: {text:?} — the \
                                 pre-summed floor must be the per-glyph sum"
                            );
                            let (_, kerned) = shape_whole(&mut e, &family, ppem, text);
                            let kerned =
                                kerned + step_extra * kerned_glyphs(&mut e, face, ppem, text) / dpi;
                            if (kerned - got).abs() > 1e-3 {
                                kerning_seen += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(
            kerning_seen > 0,
            "the corpus is full of kerning pairs — if the shaped sum never differs from ours, \
             either kerning stopped being dropped or this test stopped measuring it"
        );
    }

    /// Glyph count of `text` at `(face, ppem)`, which the step bias multiplies.
    fn kerned_glyphs(e: &mut TextEngine, face: usize, ppem: u16, text: &str) -> f32 {
        e.ensure_metrics(face, ppem, text);
        text.chars()
            .filter_map(|c| e.char_cell(face, ppem, c))
            .map(|c| c.glyphs.len() as f32)
            .sum()
    }

    /// The whole string shaped in one buffer: its glyph ids and kerned, floored advance sum.
    fn shape_whole(e: &mut TextEngine, family: &str, ppem: u16, text: &str) -> (Vec<u16>, f32) {
        if text.is_empty() {
            return (Vec::new(), 0.0);
        }
        let attrs = Attrs::new().family(Family::Name(family));
        let px = f32::from(ppem);
        let mut buf = Buffer::new(&mut e.font_system, Metrics::new(px, px));
        buf.set_wrap(&mut e.font_system, Wrap::None);
        buf.set_text(&mut e.font_system, text, &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut e.font_system, false);
        let (mut ids, mut w) = (Vec::new(), 0.0f32);
        for run in buf.layout_runs() {
            for g in run.glyphs {
                ids.push(g.glyph_id);
                w += g.w.floor() / e.dpi;
            }
        }
        (ids, w)
    }
}

#[cfg(test)]
mod ppem_tests {
    use super::*;

    fn engine_or_skip() -> Option<TextEngine> {
        match test_engine(1.0) {
            Some(e) => Some(e),
            None => {
                eprintln!("skipping: no client install / patch chain");
                None
            }
        }
    }

    /// A glyph warning has to carry the string, because the character cannot name its producer.
    ///
    /// The line that prompted this said only `has no glyph for '\u{fffd}'`. A replacement
    /// character is minted by a lossy decode and the hunt for the decoder came up empty against
    /// every file on disk (see [`owner_context`]), so the string it sits in is the next fact the
    /// log can carry — escaped, so a `|c` colour code or a control byte cannot forge log
    /// structure, and with the byte offset so a long string still says where.
    #[test]
    fn a_glyph_warning_carries_the_string_the_character_came_out_of() {
        let ctx = owner_context("Level 60 J\u{fffd}ger", '\u{fffd}');
        assert!(
            ctx.contains("Level 60 J"),
            "the string is what identifies the producer: {ctx}"
        );
        assert!(
            ctx.contains("(byte 10)"),
            "…and the offset says where in it: {ctx}"
        );

        // Escaped: a tab, a newline or a `|` sequence must not break the line into two.
        let escaped = owner_context("a\tb\nc\u{fffd}", '\u{fffd}');
        assert!(
            !escaped.contains('\n') && !escaped.contains('\t'),
            "a region's text is addon-controlled and must not forge log structure: {escaped}"
        );

        // Long strings are cut, and say so.
        let long: String = std::iter::repeat_n('x', 200).chain(['\u{fffd}']).collect();
        let cut = owner_context(&long, '\u{fffd}');
        assert!(cut.contains('…'), "an elision marks the cut: {cut}");
        assert!(
            cut.len() < 140,
            "a whole quest description per warning is the noise this replaced: {}",
            cut.len()
        );
        assert!(
            cut.contains("(byte 200)"),
            "the offset is the real string's, not the excerpt's: {cut}"
        );
    }

    /// The ladder's own arithmetic: exact where it matters, few rungs where it does not, and
    /// never more than an eighth off the size it stands in for.
    #[test]
    fn the_raster_ladder_is_exact_below_display_sizes_and_coarse_above_them() {
        for ppem in MIN_PPEM..=EXACT_PPEM {
            assert_eq!(
                raster_ppem(ppem),
                ppem,
                "{ppem} px is under the display-size floor and must be its own raster"
            );
        }
        let band: HashSet<u16> = (EXACT_PPEM + 1..=MAX_PPEM).map(raster_ppem).collect();
        assert!(
            band.len() <= RASTER_LADDER.len(),
            "the {} sizes above {EXACT_PPEM} px must fold into the ladder's rungs, not {band:?}",
            MAX_PPEM - EXACT_PPEM
        );
        assert!(
            band.iter().all(|r| RASTER_LADDER.contains(r)),
            "every raster above the floor is a rung: {band:?}"
        );
        // What a canvas zoom actually walks: a scale glide of 1× to 4.8× on grom's 2560×1440
        // screen is `round(32 · 1440/768 · 0.9 · s)`, which is 193 distinct device sizes.
        let glide: HashSet<u16> = (100u16..=480)
            .map(|hundredths| {
                let px = 32.0 * (1440.0 / 768.0) * 0.9 * f32::from(hundredths) / 100.0;
                (px.round() as u16).clamp(MIN_PPEM, MAX_PPEM)
            })
            .collect();
        assert!(
            glide.len() > 100,
            "a glide is supposed to walk many sizes, else this proves nothing: {}",
            glide.len()
        );
        // Only the display-size half is folded: below the floor the glide's sizes are their own
        // rasters, and a 60 px cell is a thousandth of the sheet, so there is nothing to save.
        let big: HashSet<u16> = glide.iter().copied().filter(|&p| p > EXACT_PPEM).collect();
        let rasters: HashSet<u16> = big.iter().copied().map(raster_ppem).collect();
        assert!(
            big.len() > 100 && rasters.len() <= RASTER_LADDER.len(),
            "{} display-size device sizes over one glide must share at most {} rasters, not {}",
            big.len(),
            RASTER_LADDER.len(),
            rasters.len()
        );
        // The magnification or minification a quad pays for the rung it lands on.
        for ppem in MIN_PPEM..=MAX_PPEM {
            let r = f64::from(raster_ppem(ppem));
            let p = f64::from(ppem);
            let ratio = if p > r { p / r } else { r / p };
            assert!(
                ratio <= 1.13,
                "{ppem} px draws off a {r} px cell, a {ratio:.3}× resample — the rungs are a \
                 third of an octave apart, so half a step is the most a request can be off"
            );
        }
    }

    /// Two sizes a third of an octave apart share one cell, and the quad is still the size the
    /// request asked for: the whole bargain of [`raster_ppem`].
    #[test]
    fn a_quantized_cell_is_shared_and_still_draws_at_the_requested_size() {
        let Some(mut e) = engine_or_skip() else {
            return;
        };
        let face = e.face_for(None);
        // 203 is a rung; 190 and 215 sit either side of it and are not.
        for ppem in [190u16, 203, 215] {
            e.ensure_str(face, ppem, 0, "M");
        }
        let gid = |e: &TextEngine, ppem: u16| {
            e.char_cell(face, ppem, 'M').expect("shaped").glyphs[0].glyph_id
        };
        let (g190, g215) = (gid(&e, 190), gid(&e, 215));
        let a = e.cell(face, 190, 0, g190).expect("a cell at 190");
        let b = e.cell(face, 215, 0, g215).expect("a cell at 215");
        let rung = e.cell(face, 203, 0, gid(&e, 203)).expect("a cell at 203");
        assert_eq!(a.uv, rung.uv, "190 px draws off the 203 px cell");
        assert_eq!(b.uv, rung.uv, "…and so does 215 px: one bitmap, not three");

        // The quad is the requested size, not the rung's: extent and both bearings scale.
        let s = 190.0 / 203.0;
        assert!(
            (a.px_h - rung.px_h * s).abs() < 1e-3 && (a.px_w - rung.px_w * s).abs() < 1e-3,
            "the quad scales the cell: {a:?} against {rung:?} × {s}"
        );
        assert!(
            (a.bearing_top - rung.bearing_top * s).abs() < 1e-3,
            "…bearings with it, or the ink sits off the baseline: {a:?}"
        );
        assert!(
            a.px_h < rung.px_h && rung.px_h < b.px_h,
            "and the three sizes still draw at three heights: {} {} {}",
            a.px_h,
            rung.px_h,
            b.px_h
        );

        // The pen is untouched: it comes off the shaper at the true size, so a measure, a wrap
        // and a drawn line still agree at every frame of a glide.
        let step_at = |ppem: u16| e.char_cell(face, ppem, 'M').expect("shaped").floor_sum;
        assert!(
            step_at(190) < step_at(203) && step_at(203) < step_at(215),
            "quantizing the raster must not quantize the advance: {} {} {}",
            step_at(190),
            step_at(203),
            step_at(215)
        );
    }

    /// The defect: a canvas zoom used to fill the sheet every ~20 frames, and each reset dropped
    /// every cached glyph in the interface. grom's 2026-11-04 session logged 27 of them in four
    /// minutes, clustered on the frames after each `world map art: … scale 3.68` line.
    #[test]
    fn a_whole_canvas_zoom_glide_no_longer_fills_the_glyph_sheet() {
        let Some(mut e) = engine_or_skip() else {
            return;
        };
        let face = e.face_for(None);
        // A hovered zone name at `WorldMapTextFont`'s one-to-one size (102 units capped to 32,
        // `super::super::fontstring_em`) through a 1× to 4.8× canvas scale, THICK as the font
        // object declares it.
        for hundredths in 100u16..=480 {
            let px = 32.0 * (1440.0 / 768.0) * 0.9 * f32::from(hundredths) / 100.0;
            let ppem = (px.round() as u16).clamp(MIN_PPEM, MAX_PPEM);
            e.ensure_str(face, ppem, 2, "Dun Morogh");
            assert!(
                !e.reset_pending,
                "the sheet filled at {ppem} px, {} cells in — a glide must not cost the \
                 interface its whole glyph cache",
                e.cells.len()
            );
        }
        let (used, total) = e.sheet.occupancy();
        assert!(
            used * 2 < total,
            "a zone name through a whole glide should leave the sheet half empty: {used}/{total}"
        );
    }

    /// A single letter taking a 256th of the sheet names itself in the log; ordinary text does
    /// not. The session this came from said `glyph sheet full` 27 times and named nothing.
    #[test]
    fn a_display_size_cell_is_reported_once_and_ordinary_text_is_not() {
        let Some(mut e) = engine_or_skip() else {
            return;
        };
        let face = e.face_for(None);
        e.ensure_str(face, 14, 2, "Dun Morogh");
        // `ZoneTextFont` at one-to-one on grom's 2560×1440 screen: 32 units capped, × 1440/768,
        // × a 0.9 uiScale. The stock interface's largest text must not be mistaken for a defect.
        e.ensure_str(face, 54, 2, "Dun Morogh");
        assert!(
            e.loud_cells.is_empty(),
            "chat-size text and the stock zone banner must be silent: {:?}",
            e.loud_cells
        );
        // Atlas-CFM's map cursor readout at the canvas scale a zoom glide reaches.
        e.ensure_str(face, 128, 0, "35.1, 63.9");
        assert_eq!(
            e.loud_cells.len(),
            1,
            "one line per (face, raster size, radius), not one per letter: {:?}",
            e.loud_cells
        );
        e.ensure_str(face, 135, 0, "41.7, 12.0");
        assert_eq!(
            e.loud_cells.len(),
            1,
            "135 px lands on the same rung, so it is the same report"
        );
        e.ensure_str(face, 203, 2, "Dun Morogh");
        assert_eq!(
            e.loud_cells.len(),
            2,
            "another rung with another radius is another report: {:?}",
            e.loud_cells
        );
    }

    #[test]
    fn a_logical_height_becomes_whole_device_pixels() {
        let Some(mut e) = engine_or_skip() else {
            return;
        };
        assert_eq!(e.ppem(12.0), 12, "an exact size is itself");
        assert_eq!(e.ppem(12.48), 12, "…and a fractional one rounds, not snaps");
        assert_eq!(e.ppem(12.5), 13);
        // `ERA_WINDOW_SCALE` (0.78), which the Options window and the Game Menu wear.
        assert_eq!(e.ppem(16.0 * 0.78), 12);
        e.dpi = 2.0;
        assert_eq!(e.ppem(12.0), 24);
        assert_eq!(e.ppem(16.0 * 0.78), 25);
        assert_eq!(e.ppem(0.0), MIN_PPEM);
        assert_eq!(e.ppem(-3.0), MIN_PPEM);
        assert_eq!(e.ppem(f32::NAN), MIN_PPEM);
        assert_eq!(e.ppem(10_000.0), MAX_PPEM);
    }

    #[test]
    fn the_drawn_logical_size_is_the_ppem_back_again() {
        let Some(mut e) = engine_or_skip() else {
            return;
        };
        assert_eq!(e.drawn_size(12.0), 12.0);
        e.dpi = 2.0;
        assert_eq!(e.drawn_size(12.0), 12.0);
        // 12.3 at dpi 2 rounds to 25 device px, which draws at 12.5.
        assert_eq!(e.drawn_size(12.3), 12.5);
    }

    #[test]
    fn a_character_is_shaped_once_and_cached_per_size_and_radius() {
        let Some(mut e) = engine_or_skip() else {
            return;
        };
        let face = e.face_for(None);
        e.ensure_str(face, 14, 0, "Ab");
        let (shaped, cells) = (e.stats.chars_shaped, e.stats.cells_rasterized);
        assert_eq!(shaped, 2, "two characters");
        assert_eq!(cells, 2, "two plain cells");

        e.ensure_str(face, 14, 0, "Ab");
        assert_eq!(e.stats.chars_shaped, shaped, "a repeat costs no shaping");
        assert_eq!(e.stats.cells_rasterized, cells, "…and no raster");

        e.ensure_str(face, 14, 1, "Ab");
        assert_eq!(
            e.stats.chars_shaped, shaped,
            "the pen metrics were already there"
        );
        assert_eq!(
            e.stats.cells_rasterized,
            cells + 2,
            "…but the ring is a new cell"
        );

        e.ensure_str(face, 15, 0, "Ab");
        assert_eq!(e.stats.chars_shaped, shaped + 2);

        for ppem in [14u16, 15] {
            for ch in "Ab".chars() {
                let c = e.char_cell(face, ppem, ch).expect("shaped");
                for g in &c.glyphs {
                    assert!(e.cell(face, ppem, 0, g.glyph_id).is_some(), "{ch} @{ppem}");
                }
            }
        }
    }

    #[test]
    fn a_zero_ink_character_keeps_its_advance() {
        let Some(mut e) = engine_or_skip() else {
            return;
        };
        let face = e.face_for(None);
        e.ensure_str(face, 14, 0, " ");
        let c = e.char_cell(face, 14, ' ').expect("a space still shapes");
        assert_eq!(c.glyphs.len(), 1);
        assert!(c.floor_sum > 0.0, "a space is wide");
        assert!(
            e.cell(face, 14, 0, c.glyphs[0].glyph_id).is_none(),
            "…and has no ink"
        );
        let raster = e.stats.cells_rasterized;
        e.ensure_str(face, 14, 0, " ");
        assert_eq!(e.stats.cells_rasterized, raster, "the miss is paid once");
    }

    /// A `\n` is cached as an empty cell before any shaping, so the pre-warm never shapes it.
    #[test]
    fn an_unshapeable_character_is_cached_as_a_miss() {
        let Some(mut e) = engine_or_skip() else {
            return;
        };
        let face = e.face_for(None);
        let shaped = e.stats.chars_shaped;
        e.ensure_str(face, 14, 0, "\n");
        let c = e
            .char_cell(face, 14, '\n')
            .expect("the miss is cached, so the second ask short-circuits");
        assert!(c.glyphs.is_empty(), "a newline draws nothing");
        assert_eq!(c.floor_sum, 0.0, "…and steps nothing");
        assert_eq!(
            e.stats.chars_shaped, shaped,
            "a control character is answered before the shape, not by failing one"
        );
    }

    #[test]
    fn a_font_path_resolves_to_its_own_face() {
        let Some(mut e) = engine_or_skip() else {
            return;
        };
        let friz = e.face_for(Some(TEST_FACES[0]));
        assert_eq!(friz, e.face_for(None), "Friz is the fallback");
        assert_eq!(friz, e.face_for(Some("Fonts\\NOSUCH.TTF")));
        assert_eq!(friz, e.face_for(Some("fonts\\frizqt__.ttf")), "case-folded");
        assert_ne!(friz, e.face_for(Some(TEST_FACES[1])), "ARIALN is its own");
    }

    /// Overwrite `OS/2.usWeightClass` (table offset 4) in a raw sfnt, making a bold face out of a
    /// client one; `false` without an `OS/2` table.
    fn set_weight_class(bytes: &mut [u8], weight: u16) -> bool {
        let Some(num) = bytes.get(4..6) else {
            return false;
        };
        let num = u16::from_be_bytes(num.try_into().unwrap()) as usize;
        for i in 0..num {
            let Some(rec) = bytes.get(12 + 16 * i..12 + 16 * i + 16) else {
                return false;
            };
            if &rec[0..4] != b"OS/2" {
                continue;
            }
            let off = u32::from_be_bytes(rec[8..12].try_into().unwrap()) as usize;
            let Some(slot) = bytes.get_mut(off + 4..off + 6) else {
                return false;
            };
            slot.copy_from_slice(&weight.to_be_bytes());
            return true;
        }
        false
    }
    #[test]
    fn the_font_pool_holds_only_the_clients_own_faces() {
        let Some(e) = engine_or_skip() else {
            return;
        };
        assert_eq!(
            e.font_system.db().len(),
            e.faces.len(),
            "the database must hold exactly the faces we registered — a system font in the pool \
             is a face the shaper can silently substitute"
        );
    }

    /// A bold face named by path is the face that shapes, where default attrs (weight 400) would
    /// let a normal-weight face answer. The fixture is a client TTF patched to `usWeightClass` 700.
    #[test]
    fn a_bold_addon_face_is_the_face_that_shapes() {
        let Some(mut e) = engine_or_skip() else {
            return;
        };
        let mut bytes = {
            let source = e.source.as_ref().expect("the test engine carries a chain");
            let chain = source.chain.lock_recover();
            chain.read(TEST_FACES[2]).expect("MORPHEUS is in the chain")
        };
        assert!(
            set_weight_class(&mut bytes, 700),
            "patched OS/2 usWeightClass"
        );
        let root = std::env::temp_dir().join(format!("benilla-bold-font-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let fonts = root.join("Bolded").join("Fonts");
        std::fs::create_dir_all(&fonts).unwrap();
        std::fs::write(fonts.join("heavy.ttf"), &bytes).unwrap();
        e.source.as_mut().unwrap().loose_root = Some(root.clone());

        let bold = e.face_for(Some("Interface\\AddOns\\Bolded\\Fonts\\heavy.ttf"));
        assert_ne!(bold, e.default_face, "the bold face registered");
        assert_eq!(
            e.faces[bold].weight,
            fontdb::Weight(700),
            "and fontdb read the patched weight — otherwise this test proves nothing"
        );
        e.ensure_metrics(bold, 18, "Rage");
        assert!(
            e.substituted.is_empty(),
            "the shaper answered with a different face for a face we named"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// An addon's TTF (a copied client face) loads from the AddOns root and registers, requested
    /// with a different case from the folder's on every component, as addons spell their paths.
    #[test]
    fn an_addon_shipped_font_loads_out_of_the_addons_root() {
        let Some(mut e) = engine_or_skip() else {
            return;
        };
        let bytes = {
            let source = e.source.as_ref().expect("the test engine carries a chain");
            let chain = source.chain.lock_recover();
            chain.read(TEST_FACES[2]).expect("MORPHEUS is in the chain")
        };
        let root = std::env::temp_dir().join(format!("benilla-addon-font-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let fonts = root.join("MikScrollingBattleText").join("Fonts");
        std::fs::create_dir_all(&fonts).unwrap();
        std::fs::write(fonts.join("porky.TTF"), &bytes).unwrap();
        e.source.as_mut().unwrap().loose_root = Some(root.clone());

        let friz = e.face_for(Some(TEST_FACES[0]));
        let addon = e.face_for(Some(
            "Interface\\Addons\\mikscrollingbattletext\\fonts\\porky.ttf",
        ));
        assert_ne!(
            friz, addon,
            "an addon's own face must not fall back to Friz"
        );
        assert!(
            e.missing_fonts.is_empty(),
            "and it must not be recorded as a miss"
        );
        // A path under the same root that is not there is still a miss.
        assert_eq!(
            friz,
            e.face_for(Some(
                "Interface\\Addons\\MikScrollingBattleText\\Fonts\\nope.ttf"
            ))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A face read from the AddOns root takes the outline path: one cell per radius, each grown by
    /// `pad` on every side with its bearings moved out, and the plain cell untouched.
    #[test]
    fn an_addon_shipped_face_rasterizes_an_outlined_cell() {
        let Some(mut e) = engine_or_skip() else {
            return;
        };
        let bytes = {
            let source = e.source.as_ref().expect("the test engine carries a chain");
            let chain = source.chain.lock_recover();
            chain.read(TEST_FACES[2]).expect("MORPHEUS is in the chain")
        };
        let root =
            std::env::temp_dir().join(format!("benilla-addon-outline-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let fonts = root.join("MikScrollingBattleText").join("Fonts");
        std::fs::create_dir_all(&fonts).unwrap();
        std::fs::write(fonts.join("porky.ttf"), &bytes).unwrap();
        e.source.as_mut().unwrap().loose_root = Some(root.clone());

        let face = e.face_for(Some(
            "Interface\\Addons\\MikScrollingBattleText\\Fonts\\porky.ttf",
        ));
        assert_ne!(face, e.face_for(None), "the addon's own face, not Friz");
        // The addon's default, `SetFont(porky, 18, "OUTLINE")`: radius 1 (`outline::radius_of`).
        let ppem = e.ppem(18.0);
        e.ensure_str(face, ppem, 0, "6");
        e.ensure_str(face, ppem, 1, "6");
        let g = e.char_cell(face, ppem, '6').expect("shaped").glyphs[0].glyph_id;
        let plain = e.cell(face, ppem, 0, g).expect("a plain cell");
        let ringed = e.cell(face, ppem, 1, g).expect("an outlined cell");
        // `dpi` is 1 here, so NORMAL is one dilation pass: `pad` = 1 texel every side.
        assert_eq!(
            (ringed.px_w, ringed.px_h),
            (plain.px_w + 2.0, plain.px_h + 2.0),
            "the ring grows the cell by pad on every side"
        );
        assert_eq!(
            (ringed.bearing_x, ringed.bearing_top),
            (plain.bearing_x - 1.0, plain.bearing_top + 1.0),
            "…and the bearings move out with it, so the ink sits where it did"
        );
        // THICK is two passes and a third cell.
        e.ensure_str(face, ppem, 2, "6");
        let thick = e.cell(face, ppem, 2, g).expect("a THICK cell");
        assert_eq!(
            (thick.px_w, thick.px_h),
            (plain.px_w + 4.0, plain.px_h + 4.0)
        );
        assert_ne!(thick.uv, ringed.uv, "each radius packs its own cell");
        assert_ne!(plain.uv, ringed.uv);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_unresolvable_font_path_is_remembered_as_missing() {
        let Some(mut e) = engine_or_skip() else {
            return;
        };
        let friz = e.face_for(Some(TEST_FACES[0]));
        let bogus = "Interface\\Addons\\NoSuchAddon\\Fonts\\nope.ttf";
        assert_eq!(friz, e.face_for(Some(bogus)));
        assert!(e.missing_fonts.contains(&bogus.to_ascii_lowercase()));
        assert_eq!(friz, e.face_for(Some(bogus)), "and the second ask is free");
        // An empty path, `SetFont("")`, names no face and is not a miss.
        assert_eq!(friz, e.face_for(Some("")));
        assert!(!e.missing_fonts.contains(""));
    }
}

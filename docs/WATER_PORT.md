# Porting Improved Water from deepthought84/benilla-watershader

grom, 2026-11-09: *"this guy has nicer looking water than we do after we messed with it, so I
want to replace our water visuals with his"*.

This is the measurement, the method and what is left to do. Nothing here is a plan in the
abstract: every number below was taken off the two trees.

## What his fork is

A fork of samwhosung/benilla that adds **Improved Water**: planar mirrors for lakes, rivers and
sea, fixed cube probes for falls, rapids and small pools, a screen-space march, a wave
simulation, shoreline foam and per-zone water colour on the clock. No ray tracing — every
reflection is rasterized. It is off by default behind an options checkbox, and the look lives in
its own crate, `crates/benilla-water`, behind a seam at `crates/benilla-world/src/liquid/hooks.rs`.

## The measurement

Both forks descend from samwhosung/benilla, so a real common ancestor exists even though our own
history is one squash and git cannot see it. `scripts/water-port-merge.sh` stitches one together
and runs the merge; these numbers come from that.

| | |
| --- | --- |
| merge base | `3f777291` (`loading_screen: hold a cross-map screen...`), 4 commits behind upstream/main |
| his delta | **203 commits, 168 files, +46 240 / −742** |
| of those, brand-new files | **98 files, 28 382 lines** — graft, no merge |
| of those, files that already existed | **70 files, 18 600 changed lines** |
| files we have *also* changed | **59** |
| **conflicts after a real three-way merge** | **34 files, 82 hunks, 3 831 lines** |

134 of his 168 files merge clean. The whole job is those 82 hunks, plus a compile loop, plus
taking our own water out.

Only 742 deletions on his side: he *adds* a parallel system and leaves the reference water
standing. That is what makes the graft possible at all.

### Where the conflicts are

```
 11 hunks  crates/benilla-world/src/water_fx/mod.rs
  9        crates/benilla-app/src/capture/mod.rs
  8        crates/benilla-world/src/static_gx/render.rs
  7        crates/benilla-world/src/liquid/surface.rs
  4        crates/benilla-app/src/game_plugins.rs
  4        README.md
  3        crates/benilla-world/src/lighting/mod.rs
  3        crates/benilla-app/src/ui_script/options_tests.rs
  3        crates/benilla-world/src/sky.rs
  3        crates/benilla-world/src/ffx_glow.rs
  3        crates/benilla-assets/src/shaders/liquid.wgsl
  2        liquid/mod.rs, pipe_warm/menagerie.rs, portrait/mod.rs, shaders/sky.wgsl
  1        lifecycle.rs, terrain_stream.rs, video.rs, capture/scenarios.rs, sun/mod.rs,
           water_fx/params.rs, gates.sh, world_assets/images.rs, liquid/query.rs, .gitignore,
           cover_input_wall.rs, OptionsFrame.xml, minimap/blips/mod.rs, assets/lib.rs,
           sun/follow.rs, minimap/mod.rs
  DU       cvars/mod.rs, cvars/table.rs, portrait/panes.rs   (we deleted, he changed)
```

Three of the small ones are not small: both forks added a parameter to the same `SystemParam`
tuple in `minimap/blips/mod.rs`, which our own comment already says is **full at 16**, so taking
both sides needs the tuple nested rather than extended. The three `DU` files are code we moved
somewhere else; his change has to be routed to wherever it went.

### What of ours it replaces

These five files are ours alone — not upstream's, not his — and they are our water look. "Replace
ours with his" means they go:

```
crates/benilla-assets/src/shaders/enhanced_water.wgsl
crates/benilla-world/src/liquid/reflect.rs        (planar water)
crates/benilla-world/src/liquid/scene_depth.rs
crates/benilla-world/src/liquid/waves.rs
crates/benilla-world/src/liquid/lod.rs
```

with `WaterQuality`, the `waterReflection` CVar and every call site. `water_fx/` stays: it is
upstream's and both forks changed it, which is why it carries the most conflicts.

## Two decisions taken, not asked

1. **Ours goes, his stays.** That is what "replace" means, and keeping both would leave two
   systems fighting over the same seam — the 11 hunks in `water_fx/mod.rs` are already that
   fight.
2. **His option row stays, defaulted ON.** He ships Improved Water off by default because his
   fork is a fork; here it is the water. The checkbox stays because this project does not ship a
   hidden graphics setting, and because "draw it the way 1.12 does" is worth keeping reachable.

## Still to do

1. Resolve the 82 hunks (`scripts/water-port-merge.sh` puts a mid-merge tree in front of you).
2. Delete our five files and their call sites.
3. Compile. The merge brings his `benilla-assets`/`benilla-world` API with it, so the symbols his
   crate reaches for (`materials::LiquidKey`, `ATTRIBUTE_WOW_PLANAR`, `liquid::{WaterQuality,
   ProbeMarks, MIRROR*, PROBE_SLOT_MAX, CLOCK_LANES, DOME_LANES, LOOK_WATER_RECT}`,
   `formats::{WaterClasses, ProbeSpot, CellWater, NO_SPOT, adt_liquids}`) arrive with it — but
   every one of them lands next to our own version of the same file.
4. Re-apply our own liquid work onto his 9 707-line `liquid.wgsl`: the hook modules
   (`emissive_hook`, `fog_hook`, `moonlight_hook`, `shadow_hook`, `wet_hook`, `wind_hook`) and
   the Ironforge magma palette (`MagmaTone`), neither of which exists in his tree.
5. The options row, the CVar, the `benilla-config/Cache/` classification pass, the debug panel's
   Water section.
6. Re-capture the water scenarios and re-record whatever goldens move.

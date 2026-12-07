# Proposal: parallax occlusion mapping from generated depth maps

Status: **approved**. Depth generation (`benilla-depthgen`) is done; the game loading `DepthMaps` is next.

## Goal

Stone walls, cobbles, rock faces and bark look like they have real depth: grooves and gaps sink
in and shift as the camera moves, stones in front hide the mortar behind them. The geometry stays
flat (silhouettes do not change); the effect is in the texture lookup.

## What we have to work with

- Every normal map has a height map beside it (`foo_n.png` / `foo_h.png`, 53,805 each).
- **The normal maps were generated from those height maps.** Measured on Ironforge ground
  textures, the normal map's slope matches the height map's gradient at 0.91 to 0.96 correlation
  (green-down). So depth taken from the heights will agree with the lighting relief we already
  draw. Depth taken from anything else would fight it.
- **The raw heights are not usable as depth.** They read as brightness (seen with height
  blending): solid snow is ~0.95 everywhere with almost no detail, a cobble road ~0.37, and dark
  paint (stains, soot, shadows painted into the texture) reads as a hole. Used raw, parallax would
  sink stains into the surface and push bright paint out of it.
- Terrain already carries a height per layer in the alpha of its normal array (height blending).
  The static scenery pool and the model path load normal maps through `NormalMapLoader`, whose
  alpha is a constant 255 today, so it's free.
- The screen-derivative tangent frame is now precise up close (the stipple fix), which parallax
  needs: it steps along that frame.

## Part 1: generate the depth maps (ahead of time)

**Decided:** depth is generated **offline**, once, by `benilla-depthgen` (a tool in this repo).
The game only loads finished files and does simple lookups at runtime: no image processing at load.

```bash
cargo run --release -p benilla-depthgen     # finds NormalMaps, writes DepthMaps beside it
```

Output: `DepthMaps/<same path>_d.png` beside `NormalMaps`, one per normal map, 8-bit grey + alpha:

- **grey = parallax depth** (0 = top, 255 = deepest), from `_h.png`:
  1. de-lit (a wide blur subtracted, so painted shading stops being slope),
  2. normalised on the 2nd..98th percentile,
  3. shaped: the stones' form kept and most of the grain painted on them dropped, smoothed one
     texel, and curved (`(1 - height)²`) so tops rise to the surface while gaps keep full depth.
     Raw grain turned into spikes under parallax (seen in game on Goldshire's cobbles),
  4. scaled by how bumpy `_n.png` says the surface is (mean slope 0.35 = full depth; flat snow ~0).
- **alpha = height-blend height**, centred on 128 with a common spread (what terrain height
  blending needs; the load-time normalisation in the game moves here too).

`crates/benilla-depthgen/overrides.txt` lists textures whose height map reads inside out (gaps
painted lighter than the stones) or should get less or no depth. Editing it, or bumping the
format version, makes the next run rebuild everything; otherwise only maps whose sources changed
are rebuilt. A `VERSION` file in `DepthMaps` records what built it.

The game will look for `DepthMaps` the same way it looks for `NormalMaps` (`WOW_DEPTHMAPS` overrides; `WOW_DEPTH` is already taken by the depth probe),
and binds a depth map only where the file exists, so a missing folder just means no parallax.

## Part 2: the shader (parallax occlusion mapping)

Standard steep parallax with refinement, in the fragment shader:

- The view direction goes into tangent space using the existing screen-derivative frame.
- March along it through the depth map in layers: 8 steps looking straight down, up to 24
  (terrain) or 48 (buildings) at grazing angles. The last two samples are interpolated for a smooth result (no stair steps).
- The resulting UV offset is used for **every** texture fetch of that surface: colour, normal
  map, sheen mask.
- Inside the loop, samples use explicit gradients (`textureSampleGrad`, from the original UV), so
  mip selection stays stable and the loop is legal in non-uniform control flow.
- **Fades out** with distance (full to ~20 yd, gone by ~50 yd: beyond that the offset is
  sub-pixel and only costs time) and at grazing angles: terrain between view-surface cosines
  0.25 and 0.08; buildings only between 0.05 and 0.02 (just before looking exactly along the
  surface, where the offset grows without bound), so their relief stays whole at shallow angles.
- On buildings the ray follows the **triangle's real plane** (from screen derivatives), not the
  model's normal: many WMO blocks average their vertex normals across corners, and the march
  smeared flat faces with them. Lighting keeps the model normal.
- Depth is relative to the texture's size: a texture spread smaller than the ground's gets
  proportionally less, never more (more smeared low-resolution textures).
- The march lives in one shared shader module, `parallax_hook.wgsl`; on buildings the depth rides
  in the normal maps' alpha.
- Depth is not written. The surface stays where the mesh is, so shadows, AO, water refraction and
  decals are unaffected.

### Per surface

| Surface | Shader | Plan |
|---|---|---|
| Terrain | `terrain.wgsl` | Parallax on the **height-blended** surface. Weigh only the two strongest layers at each pixel (2 depth fetches per step, not 4). All layers share one tiling UV, so one offset moves them all. |
| Buildings, walls, cobbled city floors, props | `static_gx.wgsl` | Per item, through the pool's normal array (depth in its alpha). This is where most of the visible stone and brick is. |
| Models drawn through `WowModelExt` | `wow_model.wgsl` | Last, and only where it pays: doodads with stone/wood textures. Skipped for characters and creatures (atlas-packed skins would bleed across atlas edges) and clutter. |

### Later (Phase 4, optional)

- **Self-shadowing:** a short march toward the sun, so deep grooves fall into shade. Costs about
  as much again, so it's a separate switch.

## Settings

- One CVar, `parallax`, 0..2 (1 = full depth, 12 cm; 2 = double; 0 = off, the image exactly as
  before). It rides
  `MonkeyFrame` row 18 (`relief.z` = strength, `relief.w` = fade distance), so it changes live
  with no material rebuild.
- Presets: Off on Classic, Low and Medium; on at High and Ultra (it's the most GPU-expensive of
  the surface features).
- Options slider under Terrain Height Blending, with English and Russian tooltips, like the others
  (added in phase 4).
- Needs `normalMaps` > 0 (it shares the tangent frame and the maps).

## Cost

Estimated 0.5 to 2 ms per frame at 1080p on the RTX 3070, mostly terrain. Kept down by the
distance fade, the two-layer limit on terrain, adaptive step counts, and skipping pixels whose
depth map is flat. Each phase is measured with the FPS journal (Ironforge gate, the same spot
as the renderScale numbers).

## Phases (each a commit, each checked in-game by you)

1. **Generator** (`benilla-depthgen`, done) and the game loading `DepthMaps`; height blending
   switched to its alpha.
2. **Terrain parallax** + the `parallax` CVar and presets. Test: the cobble road at the Ironforge
   gate, Elwynn's dirt paths.
3. **Static scenery parallax** (`static_gx`). Test: Ironforge's walls and floors, Stormwind's
   cobbles. **Done** (2026-12-06, checked in Ironforge).
3.5. **Better maps with DeepBump** (planned): the remaining artifacts on buildings are the
   brightness-derived maps (painted dark frames read as pits; thin deep rims at texture edges).
4. **Models**, the Options slider, tuning; then optional self-shadowing.

## Risks

- **Brightness-derived heights:** de-lighting reduces the problem but can't remove it fully.
  Some textures may need their depth turned down or off: `crates/benilla-depthgen/overrides.txt`
  fixes those, one line each.
- **Swimming at grazing angles:** handled by the step count (and, on terrain, the angle fade);
  tuned in-game.
- **Texture seams on atlased textures:** why characters are excluded.
- **Cost on weaker GPUs:** off below High.

## Decisions for you

1. ~~Order~~: **decided, terrain first**, then buildings (`static_gx`), then models.
2. ~~Depth source~~: **decided, offline** (`benilla-depthgen`, a `DepthMaps` folder).
3. **Self-shadowing:** plan for it now, or leave it until parallax itself looks right?

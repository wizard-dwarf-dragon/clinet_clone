# Proposal: parallax occlusion mapping from generated depth maps

Status: **proposal, for approval**. Nothing here is implemented yet.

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

## Part 1: generate the depth maps

Built into the game, per the "it all lives in the app" rule: a depth generator in
`benilla-assets`, run when a normal map is loaded (on the asset threads, as height blending
already does). It needs no new download and no new files to share: it works from the
`NormalMaps` folder players already have.

For each texture, from its `_h.png`:

1. **Remove painted shading (de-light).** Subtract a wide blur of the map (about 1/8 of the
   texture across). Large brightness changes (a darker half, a painted gradient) stop being
   slopes; local relief (the edge of a stone, a crack) stays.
2. **Normalise robustly.** Stretch the 2nd to 98th percentile to 0..1, so one texture's overall
   brightness no longer matters, and a few stray pixels cannot squash the range.
3. **Set how deep this texture is, from its normal map.** The average steepness of `_n` says how
   bumpy the surface really is: cobbles and brick get their full depth, near-flat snow or plaster
   gets almost none. Lighting and parallax then agree about which surfaces are rough.
4. **Smooth lightly** (one texel), because single-pixel noise makes parallax shimmer.
5. **Store depth = 1 - height** with a box-filtered mip chain, in the **alpha channel of the
   normal map** it belongs to. That means no new textures, bindings or samplers anywhere (the
   Metal 16-sampler limit stays safe), and memory use doesn't change.

Terrain height blending moves to the same generated map (as `1 - depth`), so both features read
one cleaned-up source.

**Inspection first:** `WOW_DEPTH_DUMP=<folder>` writes every generated depth map as a PNG beside
its source, so we can look at them before any shader uses them. Stains turning into holes,
or flat textures getting fake relief, will show there.

## Part 2: the shader (parallax occlusion mapping)

Standard steep parallax with refinement, in the fragment shader:

- The view direction goes into tangent space using the existing screen-derivative frame.
- March along it through the depth map in layers: 8 steps looking straight down up to 24 at
  grazing angles. The last two samples are interpolated for a smooth result (no stair steps).
- The resulting UV offset is used for **every** texture fetch of that surface: colour, normal
  map, sheen mask.
- Inside the loop, samples use explicit gradients (`textureSampleGrad`, from the original UV), so
  mip selection stays stable and the loop is legal in non-uniform control flow.
- **Fades out** with distance (full to ~20 yd, gone by ~50 yd: beyond that the offset is
  sub-pixel and only costs time) and at very grazing angles (where parallax smears).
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

- One CVar, `parallax`, 0..1 (strength; 0 = off, the image exactly as today). It rides
  `MonkeyFrame` row 18 (`relief.z` = strength, `relief.w` = fade distance), so it changes live
  with no material rebuild.
- Presets: Off on Classic, Low and Medium; on at High and Ultra (it's the most GPU-expensive of
  the surface features).
- Options slider under Terrain Height Blending, with English and Russian tooltips, like the others.
- Needs `normalMaps` > 0 (it shares the tangent frame and the maps).

## Cost

Estimated 0.5 to 2 ms per frame at 1080p on the RTX 3070, mostly terrain. Kept down by the
distance fade, the two-layer limit on terrain, adaptive step counts, and skipping pixels whose
depth map is flat. Each phase is measured with the FPS journal (Ironforge gate, the same spot
as the renderScale numbers).

## Phases (each a commit, each checked in-game by you)

1. **Generator + dump.** Depth maps built at load, height blending switched to them, the dump for
   inspection. No visual change except height blending reading the cleaner source.
2. **Terrain parallax** + the `parallax` CVar and presets. Test: the cobble road at the Ironforge
   gate, Elwynn's dirt paths.
3. **Static scenery parallax** (`static_gx`). Test: Ironforge's walls and floors, Stormwind's
   cobbles.
4. **Models**, the Options slider, tuning; then optional self-shadowing.

## Risks

- **Brightness-derived heights:** de-lighting reduces the problem but can't remove it fully.
  Some textures may need their depth turned down or off. Phase 1's dump shows which ones before
  any shader uses them, and a small per-texture override list can fix stragglers.
- **Swimming at grazing angles:** handled by the angle fade and step count; tuned in-game.
- **Texture seams on atlased textures:** why characters are excluded.
- **Cost on weaker GPUs:** off below High.

## Decisions for you

1. **Order:** terrain first (as above), or buildings first (`static_gx`, where most stone and
   brick is)?
2. **Depth source:** generated in the game at load (recommended: nothing extra to download or
   share), or an offline tool that writes a `DepthMaps` folder once (allows slower, fancier
   processing, but it's one more folder to ship)?
3. **Self-shadowing:** plan for it now, or leave it until parallax itself looks right?

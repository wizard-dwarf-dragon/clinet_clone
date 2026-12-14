# Proposal: parallax occlusion mapping from generated depth maps

Status: **done** (2026-12-08). Steps 1 to 5 are built; parallax is now part of the modern lighting work
(see [MODERNIZE_PROPOSAL.md](MODERNIZE_PROPOSAL.md)).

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

`crates/tools/benilla-depthgen/overrides.txt` lists textures whose height map reads inside out (gaps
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

- One CVar, `parallax`, 0..2 (1 = full depth, 0.15 yd since step 3.8 (was 0.12); 2 = double; 0 = off, the image exactly as
  before). It rides
  `MonkeyFrame` row 18 (`relief.z` = strength, `relief.w` = fade distance), so it changes live
  with no material rebuild.
- Presets: Off on Classic, Low and Medium; on at High and Ultra (it's the most GPU-expensive of
  the surface features).
- Options slider under Terrain Height Blending, with English and Russian tooltips, like the others
  (added in phase 5).
- Needs `normalMaps` > 0 (it shares the tangent frame and the maps).

## Cost

Estimated 0.5 to 2 ms per frame at 1080p on the RTX 3070, mostly terrain. Kept down by the
distance fade, the two-layer limit on terrain, adaptive step counts, and skipping pixels whose
depth map is flat. Each phase is measured with the FPS journal (Ironforge gate, the same spot
as the renderScale numbers).

## Phases (each a commit, each checked in game)

1. **Generator** (`benilla-depthgen`, done) and the game loading `DepthMaps`; height blending
   switched to its alpha.
2. **Terrain parallax** + the `parallax` CVar and presets. Test: the cobble road at the Ironforge
   gate, Elwynn's dirt paths.
3. **Static scenery parallax** (`static_gx`). Test: Ironforge's walls and floors, Stormwind's
   cobbles. **Done** (2026-12-06, checked in Ironforge).
3.5. **Better maps with DeepBump** (planned): the remaining artifacts on buildings are the
   brightness-derived maps (painted dark frames read as pits; thin deep rims at texture edges).
3.75. **A complete march** (planned, after 3.5), in `parallax_hook.wgsl`, so terrain and buildings
   both get it:
   - **Refinement:** after the linear march, 3 to 5 binary or secant steps between the last
     sample above the relief and the first below it, in place of the single interpolation.
     Removes the sliced layering on deep relief at steep angles (parallax 2, raw DeepBump depth).
   - **Steps by texels crossed:** the step count follows how many depth-map texels the ray's
     shift covers, not the viewing angle alone, within today's caps (24 terrain, 48 buildings).
     Sharp textures at shallow angles stop skipping thin ridges; blurry ones stop over-marching.
   - **Terrain check:** the march mixes the two heaviest layers' depths by splat weight, while the
     colour follows height blending. Look at a road edge; if the relief and the colour come from
     different layers there, march the height-blended surface instead.
   Test: the same view with parallax off and on, close and at a steep angle, at the Ironforge
   gate and on Goldshire's cobbles; the FPS journal for the cost.
3.8. **More dramatic relief** (planned, after 3.75; the relief looked subtle next to
   reference parallax images, 2026-12-08):
   - **Depth tuning:** try deeper settings with `WOW_PARALLAX_DEPTH` (restart, no code), pick a new
     default (`PARALLAX_DEPTH`, was 0.12 yd) and raise the `parallax` cap above 2 if needed.
     **Chosen 2026-12-08: 0.15 yd** (0.6 tore small props in Ironforge at their corners and waved the floors;
     0.3 still smeared steep rock at the Gates of Ironforge).
     Check Ironforge's low-res forge textures for streaks at each depth.
   - **Self-shadowing** (decided: yes, no longer optional): a short march toward the sun from the
     hit point, so grooves fall into shade. Its own setting, since it costs about as much again.
   - **Depth occlusion:** darken by the depth at the hit point, a cheap stand-in for dark grooves.
     **Decided 2026-12-08: keep both** (occlusion shades where the sun does not reach); presets
     High/Ultra take occlusion at 0.5. Watch for muddy sunlit grooves and dark patches on broad low
     areas of the DeepBump maps (then darken by depth relative to the surroundings instead).
   Out of reach: silhouettes (outlines at edges) stay flat; only real displacement changes them.
4. **Models** and tuning. **Done** (2026-12-08):
   - `wow_model.wgsl` marches like static_gx (`parallax_march_flat`, `parallax_self_shadow_flat`: the
     normal map's alpha in a single texture). It covers what static_gx does not draw: game objects,
     doodads inside their fade band, and the batches static_gx declines. `model_render::marches`
     picks the batches: opaque, lit, a repeating texture with a map, never `Creature/`, `Character/`
     or `Item/` (atlases).
   - Depth occlusion darkens by depth **below the surroundings** (a coarse mip of the same depth
     map, about 32 texels across the texture), not by absolute depth: Elwynn's grass map sits at
     ~0.6 depth everywhere, and absolute occlusion darkened the lawn 35 % and flattened it.
   - The ground has its own depth, `PARALLAX_DEPTH_GROUND` = 0.3 yd (`relief_b.z`,
     `$WOW_PARALLAX_GROUND_DEPTH`); buildings and props keep 0.15 yd. Chosen in Goldshire: the ground
     looked flat at 0.15, and what limits buildings (torn prop corners, smeared steep rock) is not on
     open ground.
   - Interior relief (`interiorRelief` 0..2, presets 0/0/1/1/1, `relief_b.w`): indoors the room's
     fill glow is most of the light and has no direction, so the normal maps did nothing there
     (measured in the Lion's Pride Inn: normal maps off changed the wall and floor by 0.15 %). The
     fill now tilts toward the fixture it comes from: `1 + k (N·l − N_flat·l)` (`relief_tilt`), so a
     flat map is unchanged and the room keeps its level. Not yet checked in game.
   - `benilla-extract textures --all` also exports `Interface\` textures the world draws (30: the
     login scenes' art, e.g. Elwynn's tall tree trunk), so they get DeepBump maps.
   - Trial (outside the repo, not yet adopted): `~/tools/depth-highpass.py` writes a depth set with
     DeepBump's broad hills and bowls removed (`DepthMaps-DeepBumpHP`): finer grass and bark. Known
     map fault it does not fix: building textures where DeepBump read the relief backwards (the
     inn's timber frame deeper than its plaster).
5. **The Options sliders** for `parallax`, `parallaxShadows` and `parallaxOcclusion` (moved here
   from step 4, 2026-12-08; the two shading sliders added 2026-12-08: both kept).

## Risks

- **Brightness-derived heights:** de-lighting reduces the problem but can't remove it fully.
  Some textures may need their depth turned down or off: `crates/tools/benilla-depthgen/overrides.txt`
  fixes those, one line each.
- **Swimming at grazing angles:** handled by the step count (and, on terrain, the angle fade);
  tuned in-game.
- **Texture seams on atlased textures:** why characters are excluded.
- **Cost on weaker GPUs:** off below High.

## Decisions

1. ~~Order~~: **decided, terrain first**, then buildings (`static_gx`), then models.
2. ~~Depth source~~: **decided, offline** (`benilla-depthgen`, a `DepthMaps` folder).
3. ~~Self-shadowing~~: **decided, yes**, in step 3.8 (2026-12-08).

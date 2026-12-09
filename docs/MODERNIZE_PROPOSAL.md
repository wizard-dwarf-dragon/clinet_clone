# Proposal: modernize the client's graphics

Status: **plan agreed, not started** (2026-12-09). Phase 1 waits for your go. Classic stays at least
while Modern is built; the tone curve is chosen by eye at step 1.

## Goal

The world and its characters look like a modern game, not a 2004 one, while staying recognisably
Azeroth: surfaces show their material (stone is rough, metal shines, wet cobbles reflect), relief and
armour detail are visible in any light, sunlight is bright without washing out, and shade has depth.

From 2026-12-09 faithfulness to the 1.12 look is **no longer a goal**. Comments in the code that cite
"the reference" or mark a "Deviation" describe the old look, not rules. A **Classic** switch keeps the
old look available exactly as it is today, for comparison while we build and for anyone who prefers it.

## Why lighting first

The armour work of 2026-12-09 showed it: strong normal maps on player armour changed the picture by
about 2/255 on screen. The maps were fine; the lighting hid them. Today every lit surface uses the 1.12
recipe:

- **Gamma-space maths, clamped at 1.0.** Lighting runs on the texture bytes as stored, and the sum is
  clipped at 1.0, so anything sunlit and already bright cannot show a bump (measured: the red channel
  clips on every sun-facing surface at the Dun Kithas login spot).
- **Mostly directionless light.** Characters and props are lit by a soft spherical-harmonics lobe:
  a large constant part (ambient 40-60 % there) that no bump can change, plus a sun part capped at
  intensity 1.0 whose response is nearly flat on the shadowed half.
- **No shine on models.** `wow_model.wgsl` has no specular term at all.

Everything we add on top (normal maps, parallax, armour maps, shine, reflections) is limited by that.
A modern lighting model is the foundation the other phases stand on.

**Measured offline (2026-12-09).** Three real textures with their DeepBump maps (normalMaps 2), lit by
today's floor/wall recipe and by a first-guess modern one (Lambert + GGX, sky/ground hemisphere, ACES,
exposure matched so a flat surface is equally bright). How much of the normal map reaches the image
(mean |mapped − flat| luminance, 0..255):

| Texture | Sun from the side: Classic → Modern | In shade: Classic → Modern |
|---|---|---|
| Ironforge floor (`mm_irnfg_floor_01`) | 3.8 → 13.7 | 0.0 → 4.0 |
| Ironforge stone wall (`mm_irnfg_stone_01`) | 5.5 → 15.3 | 0.0 → 4.4 |
| Elwynn cobblestone (`elwynncobblestonedarker`) | 14.0 → 31.3 | 0.1 → 8.4 |

In sunlight the same maps show 2-3.5× more; in shade today's recipe shows none of them at all. The
detail is already in the maps; the lighting is what hides it. **Decided (2026-12-09): Phase 1 comes
first**, because it returns the most on the work already done.

## What we have to work with

- **An HDR-capable target already.** The world camera renders to `Rgba16Float` with `Tonemapping::None`
  (`player/setup.rs`); the shaders just never exceed 1.0. The final `ffx_glow` pass clamps every read
  to 1.0 and does its maths on gamma values.
- **Post effects in place:** bloom, auto-exposure, grading, RCAS sharpening, sun shafts
  (`benilla-app/src/post/`), volumetric fog and light, SSAO, sun/torch/moon shadows.
- **Three lit surface shaders**, each with its own copy of the light recipe:
  `terrain.wgsl` (1,078 lines), `static_gx.wgsl` (most static scenery, 2,342), `wow_model.wgsl`
  (characters, gear, game objects, fading doodads, 2,018). Plus `liquid.wgsl` (water, 9,849) and the sky.
- **Shared hooks** already imported by all three: `shadow_hook`, `fog_hook`, `parallax_hook`,
  `wet_hook`, `moonlight_hook`, `emissive_hook`. A new `light` hook fits that pattern.
- **Surface data:** DeepBump normal and height maps for 53,805 textures.
- **The scene's light comes from the game data** (Light.dbc: ambient, sun colour and direction, fog,
  sky colours per zone and time of day). It is authored for the clamped gamma recipe, so Modern needs
  its own conversion of it, not the raw values.

## The plan in four phases

| Phase | What | Why this order |
|---|---|---|
| 1 | **Modern lighting model**: linear HDR light, a real sun with shine (GGX), sky light that follows the bumps, a filmic tone curve, a Classic/Modern switch | Everything else is invisible without it |
| 2 | **Material maps**: roughness and metal for every texture, generated offline like DeepBump; armour and weapons first | Shine needs to know what is metal and how rough |
| 3 | **Reflections**: the sky and surroundings in metal, water and wet stone (a sky environment map first, screen-space reflections after) | Shiny surfaces look like plastic without something to reflect |
| 4 | **Higher-resolution textures**: AI-upscaled, then normal, depth and material maps regenerated from them | Fixes soft maps at the source (the 128×64 armour pieces) |

Each phase is a separate proposal section, approved by you before it starts and checked in game.
Phase 1 is designed in detail below; 2 to 4 get their own write-ups when we reach them.

## Phase 1 design: the modern lighting model

### The switch

`lightingModel` 0 = **Classic** (today's look, bit for bit: every Classic path stays as it is),
1 = **Modern**. Live, no restart: the shaders branch on one value in the per-frame block, so you can flip
it at the same spot and compare. Not in the presets until Modern is finished.

### One shared light recipe (`light_hook.wgsl`)

Terrain, static scenery and models call the same function, so the three cannot drift apart again:

- **In:** albedo (decoded from sRGB to linear), the bumped normal, view direction, the sun's
  direction and radiance, the sky and ground light, shadow and occlusion terms, roughness and metal
  (fixed defaults per surface kind until Phase 2: rough stone and ground, slightly smoother wood,
  armour and weapons smoother still).
- **Sun:** Lambert diffuse times the shadow, plus GGX specular (the standard modern highlight, with
  Smith shadowing and Schlick Fresnel). Not clamped: bright stays bright and the tone curve handles it.
- **Sky and ambient:** a hemisphere light, the sky's colour from above and a darker ground bounce
  from below, picked by the **bumped** normal, so detail reads in shade too. Times the existing
  ambient occlusion and parallax occlusion.
- **Torches and fires:** inverse-square falloff with a smooth cut at the light's range, diffuse plus
  specular, through the same function.
- **Out:** linear radiance, written to the HDR target.

### Light levels from the game data

The zone's Light.dbc colours stay the source, so zones and times of day keep their mood: converted to
linear, the sun scaled to a radiance that, after the tone curve, lands near today's brightness on a
mid-grey surface. Night, interiors and the moon get the same treatment. A few global gains
(`modernSun`, `modernSky`) for tuning, removed or hidden once settled.

### The end of the frame

Today the world image reaches the screen as the **first draw of the interface pass**
(`world_backdrop.rs`, the FFX glow combine as `FfxBackdrop`), into the interface's 8-bit
`Rgba8UnormSrgb` target, and the interface blends over it in gamma values on purpose: a translucent
chat tab must leave the scene at 60 %, which a linear blend would lighten to 77.5 %. Modern keeps that
hand-over: the tone curve ends by encoding to the same gamma values, so the interface and its blending
do not change at all.

Modern: linear HDR → bloom and auto-exposure (already there) → **tone curve** (AgX or ACES-like; you
pick by eye) → gamma encode → the same backdrop draw → UI. The 1.12 `ffx_glow` clamp is skipped in Modern; bloom replaces it. Water, sky,
fog and particles are brought into linear so they sit correctly in the same image (step 1.6).

### Steps (each a commit, each checked in game by you)

1. **The pipe:** the switch, linear output, tone curve and the end-of-frame order, with the light
   maths still the old recipe. Modern should look close to Classic here; this step proves the
   plumbing before any look changes.
2. **Models** (characters, gear, game objects): the new recipe. Judged on your armour first, where
   we know exactly what Classic hides.
3. **Static scenery** (`static_gx`): buildings, props, doodads.
4. **Terrain.**
5. **Torches, fires and interiors:** the point lights and the interior light lanes in the new recipe.
6. **Water, sky, fog, particles:** into linear, so nothing looks pasted on.
7. **Tuning pass** in a few known places (Goldshire noon, Ironforge forge, a night zone, an inn)
   and, once you are happy, Modern into the High and Ultra presets.

### Settings

| Setting | Range | Default |
|---|---|---|
| `lightingModel` | 0 Classic / 1 Modern | 0 until step 7 |
| `modernSun`, `modernSky` | 0..2 (tuning) | 1 |
| Tone curve choice | AgX / ACES-like | decided by you at step 1 |

### Cost

- **GPU:** a GGX term and a hemisphere lookup per pixel, per light: well under 1 ms at 1080p on the
  RTX 3070 (today's GPU time is 7 to 9 ms). The tone curve is one full-screen pass, replacing FFX glow.
- **CPU:** none per frame beyond today. (The 2026-12-09 slowdown was background compiling, not shaders.)
- **Classic:** unchanged, so low-end machines keep today's cost.

### Risks

- **Brightness and colour shifts:** the zone lights were authored for the clamped recipe. Some zones
  may come out too dark, too bright or too saturated and need per-zone gains. Step 7 is for that.
- **Many lanes to convert:** interiors, torches, moonlight, wetness, fog, water each assume gamma
  today. Missing one shows as a surface that looks pasted in; step 6 is a checklist for exactly that.
- **Painted lighting:** 1.12 textures have shading painted in. Real light on top can double it
  (dark crevices getting darker twice). The occlusion terms may need to be gentler in Modern.
- **Without Phase 2 materials,** shine is a guess per surface kind; metal will not look fully right
  until the metal maps exist.

## Decisions for you

1. Go for Phase 1 as designed, starting with step 1 (the pipe)?
2. Keep Classic permanently as a choice, or only while we build Modern?
3. The tone curve: decide at step 1 by looking at both, or do you already prefer one?

## Related work

- Player armour normal sheets and the groove darkening (`armourCavity`) were built and tried on
  2026-12-09, then dropped as not meaningful enough under the current lighting. They are kept in a git
  stash ("dropped 2026-12-09: player armour normal sheets + armourCavity ..."); worth revisiting only
  once Modern lighting exists, where armour detail can actually show.
- The stronger armour trial maps (`~/tools/armour-normals-trial.py`, 14 pieces): superseded by Phase 4.
- The shine plan (metal masks for armour) is Phase 2.

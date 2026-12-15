# Proposal: modernize the client's graphics

Status: **Phase 1 paused** (2026-12-15). Steps 1 to 4, A, B1 to B2b and the leftover removals L0
to L2b are done. Step M (M1 to M4) was built around the rendering interface instead of through it,
so it does not count as done. The lighting work resumes inside the Bevy adapter once the rendering
interface exists ([restructure-plan.md](architecture/restructure-plan.md), phase 5). Phase 1
revised: no Classic switch, the maps drive every light.

**Where this proposal sits.** Realistic lighting is goal 5 of our goals
([architecture/goals.md](architecture/goals.md)). Well-engineered software, an engine that comes
with us, and the interfaces as its specification come first: the lighting is the demanding work
that proves them, built only through the rendering interface.

## Goal

The world and its characters look like a modern game, not a 2004 one, while staying recognisably
Azeroth: surfaces show their material (stone is rough, metal shines, wet cobbles reflect), relief and
armour detail are visible in any light, sunlight is bright without washing out, and shade has depth.

From 2026-12-09 faithfulness to the 1.12 look is **no longer a goal**. Comments in the code that cite
"the reference" or mark a "Deviation" describe the old look, not rules. The old look is **not kept**
(decided 2026-12-10): the new lighting replaces it, and progress is compared against screenshots of
the previous build.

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
| 1 | **Modern lighting model**: linear HDR light, a real sun with shine (GGX), sky light that follows the bumps, a filmic tone curve; the surface maps drive every light | Everything else is invisible without it |
| 2 | **Material maps**: roughness and metal for every texture, generated offline like DeepBump; armour and weapons first | Shine needs to know what is metal and how rough |
| 3 | **Reflections and global illumination**: the sky and surroundings in metal, water and wet stone (a sky environment map first, screen-space reflections after); real-time bounced light (irradiance probes for sky blocked by trees and roofs and for interiors, screen-space GI for contact bounce and colour bleed) | Shiny surfaces look like plastic without something to reflect, and shade looks flat without bounced light; both need Phase 1's correct direct light first |
| 4 | **Higher-resolution textures**: AI-upscaled, then normal, depth and material maps regenerated from them | Fixes soft maps at the source (the 128×64 armour pieces) |

Each phase is a separate proposal section, agreed before it starts and checked in game.
Phase 1 is designed in detail below; 2 to 4 get their own write-ups when we reach them.

## Phase 1 design: the modern lighting model

Revised 2026-12-10: **no Classic switch** (the old recipe is replaced, not kept beside the
new one; progress is judged against screenshots of the previous build), **no pipe-only step**, and
the surface maps drive every light, not only the sun.

### The idea: the maps drive the light

We already hold the surface's shape for 53,805 textures: a DeepBump normal map and a depth map
(the depth rides in the normal map's alpha). Today's lighting uses a small part of it. Phase 1 makes
every light term read it:

| Light | Today | Phase 1 |
|---|---|---|
| Sun | the normal map, in gamma, clamped at 1.0, no shine | diffuse + GGX shine from the bumped normal, linear, unclamped |
| Sky and ambient (most of the light) | a mostly directionless lobe: bumps show 0 % in shade | sky from above, ground bounce from below, picked by the bumped normal |
| Torches and room fixtures | per-fixture direct under a directionless fill, plus the `interiorRelief` tilt trick | real point lights on the bumped normal, with shine |
| Depth map | parallax, a self-shadow march toward the sun only, "darker when deeper" on all light | parallax; self-shadow toward every strong light; crevice occlusion on indirect light only; no shine out of crevices |
| Roughness | none (models have no shine at all) | a first estimate from the maps: the more the normal changes across a patch, the rougher it reads |

Real metal and roughness maps are Phase 2; until then the maps give the estimate and everything is
treated as non-metal (4 % reflectance at normal incidence).

### One shared light recipe (`light_hook.wgsl`)

Terrain, static scenery and models call the same functions, so the three cannot drift apart:

- **In:** albedo decoded from sRGB to linear, the bumped normal, the view direction, the sun's
  direction and colour, the sky colour, shadow terms (realtime map and the parallax self-shadow),
  the crevice term and the roughness estimate.
- **Sun:** Lambert diffuse plus GGX specular (Smith height-correlated visibility, Schlick Fresnel),
  times the shadow. Not clamped.
- **Sky:** a hemisphere, sky colour from above and a darker ground bounce from below, picked by the
  bumped normal, times the crevice term; a sky-tinted specular share by Fresnel, times the crevice
  term (no shine from inside a groove).
- **Point lights:** inverse-square falloff with a smooth cut at the light's range, diffuse plus
  specular, through the same function (step 4).
- **Out:** linear radiance. While the other shaders are still being converted, the world target
  keeps storing values in the sRGB encoding, extended above 1.0; every post pass decodes to linear
  first. Step 5 switches the target itself to linear once every writer is converted.

### Light levels from the game data

The zone's Light.dbc colours stay the source, so zones and times of day keep their mood: decoded
to linear, sun and sky gains (`modernSun`, `modernSky`) tuned so a mid-grey surface lands near
today's brightness, then left to the tone curve.

### The end of the frame

The post chain today follows the 1.12 convention: gamma values in 0..1, and anything above 1.0 means
"glow" (the auto-exposure deliberately never exceeds 1.0; bloom extracts only `value - 1`). With
real light, a sunlit surface is brighter than 1.0 and must not glow for that reason. So:

- **Auto-exposure:** meters linear light without the 1.0 clamp, and applies a plain multiply.
- **Bloom:** physically shaped, in linear: a small share of every bright pixel's energy spreads,
  so the sun on armour blooms slightly and a fire strongly, as with a camera lens.
- **Tone curve** (new, after bloom): AgX or ACES, picked by eye, then sRGB encode.
- **Grading, FFX glow (death and haze), sharpening, interface:** unchanged, they now receive the
  toned 0..1 image. The 1.12 zone glow is a candidate to retire at the tuning step.

### Steps (each a commit, each checked in game against the previous build)

1. **The pipe and models:** linear post chain, tone curve, and the new recipe on models (characters,
   gear, game objects, fading doodads). Judged on a player's armour first. Until steps 2-5 land, the
   unconverted surfaces pass through the tone curve unchanged in their maths.
   *Done 2026-12-10.* In game (Ashenvale): ACES crushed the shadows and oversaturated the greens,
   AgX did not (the same view 26 % brighter on average): **AgX chosen**, the default. A plain
   sky/ground split left the shaded side to the sun alone (doubling the sky barely helped); the
   sky is now calibrated around the zone's ambient: a sideways face gets it exactly, an upward
   one 1.5×, a downward one 0.5× plus the sunlit ground's bounce.
2. **Static scenery** (`static_gx`): buildings, props, doodads.
3. **Terrain.**
4. **Torches, fires and interiors:** real local lights, self-shadow toward them, the fill becomes a
   bump-following bounce; `interiorGain` / `interiorFill` retuned or retired.
5. **Water, sky, fog, particles:** into linear; the world target becomes linear.
6. **Tuning pass** in known places (Goldshire noon, Ironforge forge, a night zone, an inn).

### Settings

| Setting | Range | Default |
|---|---|---|
| `toneCurve` | 0 ACES / 1 AgX | 1 (AgX, chosen 2026-12-10) |
| `modernSun`, `modernSky` | 0..2 (tuning) | 1, hidden or removed once settled |

### Cost

- **GPU:** a GGX term, a hemisphere lookup and one extra normal-map read (the roughness estimate) per
  pixel, per light: well under 1 ms at 1080p on the RTX 3070. The tone curve is one full-screen pass.
- **CPU:** none per frame.
- Low-end machines lose the old cheaper path (no Classic); the new recipe is still cheap.

### Risks

- **Brightness and colour shifts:** the zone lights were authored for the clamped recipe. Some zones
  may come out too dark, too bright or too saturated: the tuning step.
- **A mixed picture until step 5:** converted and unconverted surfaces side by side for a while.
- **Painted lighting:** 1.12 textures have shading painted in; real light on top can double it.
  The crevice term may need to be gentler.
- **Without Phase 2 materials,** shine is an estimate; metal will not look fully right yet.

## Decisions (2026-12-10)

1. Phase 1 goes ahead as revised above, step 1 = the pipe plus models.
2. No Classic: the old recipe is replaced.
3. The tone curve: AgX (chosen in game at step 1).
4. Real-time global illumination joins Phase 3 beside reflections. (Later the same day: GI moves
   forward into the interior work, see "Realistic interiors and global illumination".)
5. Realistic, no baked lighting; screen-space Radiance Cascades for GI; everything built so full ray
   tracing can replace it piece by piece.

## Realistic interiors and global illumination (decided 2026-12-10)

After looking at Phase 1 step 4 part 3 in game, we set the direction: **realistic light, Path of Exile
or better, with no baked lighting**. The inherited interior system fakes light transport with
patches: the artists' MOCV vertex bake, rooms that claim their lights (a light "stays in its room"),
fixtures planted in doorways to stand in for daylight and for light from the next room, and five
hand-tuned floors and gains. A real scene has none of that: walls stop light because they cast
shadows, daylight comes in because the sun's shadow map says where the roof is, and rooms are filled
by light bouncing off what the lamps hit.

### The plan

| Step | What | Replaces |
|---|---|---|
| A | **One lighting law indoors and out.** The sun, sky, moon and every light reach every surface; the sun's shadow map decides what is under a roof. The old baked path and its switch (`interiorLight`) go, with the room claims, the daylight and bleed fixtures, the day/bake floors, the doorway blends and the patch settings. Kept: light reach, light strength, the shadow dials. | the baked interiors, `interiorLight`, `interiorRoomGate`, `interiorAmbient`, `interiorDaylight`, `interiorBakeFloor`, `interiorGain`, `interiorFill` |
| B | **Every significant light casts shadows**: a shadow atlas with a budget, cube maps sized by how much each light shows on screen, so walls stop light and doorways let it through. Lights below the budget are the far, weak ones. | the 16-caster limit and the room gate |
| C | **Real-time GI: screen-space Radiance Cascades** (the Path of Exile 2 method): bounced light, colour bleed and sky occlusion from what is actually lit; cost independent of the number of lights. Later a world-space probe cache for what is off screen. | the bake, the ambient floors, the bounce knob |
| D | Phase 1 step 4 part 4 (parallax self-shadow toward lights), then tuning. | |
| E | **Glowing surfaces give light** (after GI): a model's bright, coloured, unlit surfaces (the Deeprun Tram's green glass, the tunnel spotlights' green and yellow lenses, runes, magic stones) light their surroundings, coloured by the texels they show and as strong as their glowing area. In GI they inject radiance directly; any point-light stand-in goes through the one light list. Lava already has its fixtures. | the name-guessed lamp colours |

Step B comes in two parts. **B1 (built 2026-12-10): one shadow list.** Casters are picked from
the packed light list, scored by the receivers' own falloff law, day and night, with no
interior/exterior lanes. Each light carries its shadow slot in the light table, so a surface
finds the light's own cube by index (`point_visibility`, the one visibility seam). The 70% shadow
floor (a fake bounce) is gone, as are `exteriorShadows`, `torchShadowStrength`, the room claims
and the lane classifier. A settled light casts from where its cube was rendered (within 0.1 yd),
and keeps its old cube while a new one uploads, so a swaying lamp never blinks. **B2 (next):** a
depth atlas with a texel budget, cube size by screen contribution, and many more shadowed lights.

Between A and C rooms are lit by direct light only (plus a small constant fill): correct but
high-contrast, darker than the old bake until GI lands.

### Built for ray tracing later

Full ray tracing is the end point. Bevy 0.18.1 already carries an experimental ray-traced lighting
module (Solari, wgpu 27's experimental ray queries; the RTX 3070 has the hardware). So every piece is
built behind a seam that a ray-traced version can replace without touching the rest:

- **One light list.** All lights (sun, moon, every fixture, spells) in one GPU table with physical
  units, no interior/exterior lanes. A ray tracer samples the same table (ReSTIR).
- **Visibility is one question**: "how much of light L reaches point P?" Today shadow maps answer it;
  later a shadow ray does. Shaders call one function, never a shadow map directly.
- **Indirect light is one input**: the GI pass writes radiance the materials read. Radiance Cascades
  trace their rays through a tracer function: the screen (depth buffer) now, hardware rays later; the
  cascade structure stays.
- **The scene stays traceable**: static geometry and materials stay in shared GPU buffers (static_gx's
  pooled textures and records) with per-instance transforms, which is the shape an acceleration
  structure is built from. No new lighting data is baked into vertices.
- **Materials are physical**: albedo, normal, roughness, metal (Phase 2), the same inputs a path tracer
  needs.

## Related work

- Player armour normal sheets and the groove darkening (`armourCavity`) were built and tried on
  2026-12-09, then dropped as not meaningful enough under the current lighting. They are kept in a git
  stash ("dropped 2026-12-09: player armour normal sheets + armourCavity ..."); worth revisiting only
  once Modern lighting exists, where armour detail can actually show.
- The stronger armour trial maps (`~/tools/armour-normals-trial.py`, 14 pieces): superseded by Phase 4.
- The shine plan (metal masks for armour) is Phase 2.

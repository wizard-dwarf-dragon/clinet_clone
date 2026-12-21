# One sun, and how far light and rain reach (design)

Status: **Draft, 2026-12-14; decisions accepted.** The near map is built (L3.1 and L3.2,
[l3-sun-shadows.md](l3-sun-shadows.md)); the rest is not yet. It is built when the lighting
resumes, inside the Bevy adapter and through the rendering interface
([restructure-plan.md](restructure-plan.md), phase 5); M4's part was built around the interface and
does not count as done. Every diagram is Mermaid (GitHub draws it).
No Rust in this file on purpose. It extends two steps already in our plan, **M4** (sun and moon as
physical lights) and **L3** (our own GPU sun shadows), and it closes leftovers row 32. It follows
the rules of [renderer-interface.md](renderer-interface.md).

## In one paragraph

Every light and every kind of weather asks the same question: **how much of direction d reaches
point P?** Call the answer **V(P, d)**: 1 when nothing is in the way, 0 when something is, and
in between at a soft edge. The sun asks it toward the sun, the moon toward the moon, and rain
asks it toward where the rain comes from. Today we answer it in two separate, limited ways: the
sun's shadow map covers 80 yards around the camera, and the rain's shelter map covers 48 yards.
Past those edges everything counts as open: far valleys stay sunlit at sunset, and far rooms
would get wet. We also have **three suns** that disagree with each other. This design makes
**one sun** (and one moon) in the Model. The sun is a disc at infinity, about half a degree wide,
moving east to west with the server's clock. **One visibility system** in the renderer answers
V(P, d) for every source out to the view distance. Near the camera it calculates everything every
frame. Further out it sends a **rotating disc** of sparse rays from the source: a different few
each frame, refreshed over time, which spreads the cost. Shadow edges are as soft as the source's
real size makes them. The moon follows every one of these rules. Wherever this work is the same
for other lights (the torches' shadow cubes already do much of it), one shared piece of code does
it for all of them. Real ray tracing can later answer the same question without
anything else changing.

## 1. The problem

### Three suns

| Sun | What it does | How it moves | Where (today) |
|---|---|---|---|
| The lighting sun | Shades every surface | Never sets: a fixed 225° bearing, its height wobbles about 20° over the day; night comes only from darker colours | `lighting/daynight.rs` `sun_direction` |
| The shadow sun | Aims the shadow map | Follows the visible sun, held between 18° and 65° above the horizon | `shadow_core.rs` `shadow_sun_travel` |
| The visible sun | The disc in the sky | Rises and sets, nearly overhead at noon | `lighting/daynight.rs` `celestial_sun_direction`, drawn by `sun/` |

A surface can be shaded as if the sun stood in one place while its shadow falls as if it stood in
another, under a disc in a third place.

### Light and rain stop at the edge of a cached region

| | Rain: shelter map | Sun: shadow map |
|---|---|---|
| Direction | fixed, straight up | changes over the day |
| Covers | ±48 yd around the camera | up to `shadowDistance` (80 yd default, 40–200) |
| Built by | the CPU casting rays at the collision world | the GPU drawing CPU-copied caster meshes |
| Past the edge | counts as open: wet | fades to fully lit |

Formally: for a surface point P on screen and a direction d, we want V(P, d). We need it for every
visible pixel, every frame, on the GPU, while geometry streams and the camera moves. P can lie
anywhere out to the view distance (350 yd by default, up to 1,497). Today both systems keep V in a
region R around the camera and assume **open** outside it. They go wrong when P is on screen,
outside R, and really covered. A bigger R is coarser and costs more. This is not an indoor
problem: outdoors, past the shadow distance, mountains, trees and buildings cast no shadow at all,
and the volumetric fog's light shafts stop with them.

### What the code checks found (2026-12-14)

- **Geometry is loaded far enough.** The detailed world (terrain, buildings, doodads) is resident
  around the camera out to the view distance (`terrain_stream/window.rs`: `1 + farclip/33.3`
  chunks, plus a margin). Past it, the coarse distant terrain (WDL) is loaded ±5 tiles, about
  2,700 yd (`wdl.rs`). So what we see can be shaded by what is loaded, and far mountains toward the
  sun are there to cast shadows. The only gap: a tall building just outside the loaded window,
  under a low sun. We accept that.
- **The falling rain has its own "wind".** The drops lean with the player's own running speed
  (`weather/precip/wind.rs`, the 1.12 behaviour), not with the shared wind field
  (`wind/mod.rs`). The world wind and the drops never agree today.

## 2. Decisions

1. **One sun and one moon, in the Model, under the same rules.** One `Sky` class owns them. The
   moon is a disc at infinity too (about half a degree wide), its direction is a function of the
   server time, and it gets the same near map, far map and soft edges as the sun. Shading, shadows, the sky
   disc, fog shafts, rain and later GI all read the same sun. The three suns above go.
2. **The sun is a disc at infinity.** It has a direction, not a position: its rays arrive
   parallel, which is exact for a sun this far away. It is about 0.5° wide, and that width is what
   softens shadows the further they fall. The record keeps the option of a light with a real
   position (a flag: direction or point), so a nearby sun stays possible for other games; this
   client does not use it.
3. **The sun's direction is a function of the server time.** It rises in the east and sets in the
   west, as on the in-game map. Every player sees the same sun at the same moment. One fixed
   path for the whole world: due east at sunrise, a peak of about 55° in the south at noon, due
   west at sunset. Sunrise and sunset come from WoW's own dawn and dusk times in its light tables,
   so the sun sets when the sky turns. No seasons for now: the date can be added later as one more
   input to the same function, without changing the design.
   The sun and the moon travel the same kind of tilted circle, so their height above the horizon
   follows a sine curve: zero at rising, highest at the top, zero at setting. The moon runs half a
   turn behind the sun (it rises in the east as the sun sets, sets in the west as it rises), with a
   peak of about 45°. Lit by the sun from the opposite side of the sky, it is always full; phases
   would come later by letting that half turn drift over a cycle of days.
   Low in the sky, the sun and moon grow dimmer and redder, because their light crosses much more
   air, which scatters the blue away. This is physics, not a colour curve: the same law for both,
   for the disc we see and for the light it casts. Until the atmosphere step (W1) we use the plain
   form (how much air the light crosses, how much each colour loses); W1 replaces it behind the
   same function, and each zone's dust and haze set how orange or pink it turns.
4. **The renderer asks one question, V(P, d).** In the shaders it is one named function in
   `scene.wgsl`. What answers it is the engine's business: our ray grids now, hardware ray tracing
   later.
5. **Rays go from the source, and only the first hit counts.** Everything behind the first hit is
   in shadow (or dry) without further work, so the cost depends on the number of rays, never on
   what lies behind them.
6. **Near the camera: everything, every frame.** A dense map handles the area around the camera and
   every moving thing. Each frame's answers are worked out fresh from it; its pictures are kept
   while nothing in them changes and drawn again the moment anything does (l3-sun-shadows.md,
   section 9).
7. **Further out: the rotating disc.** Sparse rays land in a ring around the camera out to the view
   distance, denser where the camera looks and sparser further away. Each frame sends a different
   subset of ray lanes, the disc turned by the golden angle (about 137.5°) so the pattern never
   repeats, until every lane is fresh. This holds the static world only; far moving things cast
   shadows too small to matter.
   **The soft edge.** A shadow map stores distances (where each ray first hit something), and
   distances sent from different points of the disc cannot be averaged into a soft edge. The
   averaging has to happen on the answer (lit or not) for each pixel. Two ways:
   (a) one map from the disc's centre, with the soft edge computed from the source's real size
   and how far the shadow falls (the torches' contact-hardening filter, already in
   `light_shadow.wgsl`, made physical: its tuned constants become the light's size);
   (b) each lane sent from a different point of the disc and tagged with it, and each pixel's answer
   averaged over frames on screen (as ray-traced soft shadows are), which needs the frames
   re-projected onto each other (for the static world the previous camera is enough; the fog
   volume already does this);
   (c) the same averaging, but kept at fixed points of the world instead of on screen: a
   visibility cache over the far ground (the terrain has a natural grid), each point averaging the
   answers from many points of the disc over frames. The far world is static and the sun moves
   slowly, so no re-projection is needed.
   (b) and (c) are the exact physical result (sampling the disc); (a) is a fast estimate of it.
   **Decided:** the rotating disc gives the soft edge by itself wherever its answers can wait
   between frames, so the **far map uses (c)**: the far world is static, the answers are kept on
   the ground, and the edge softens as the disc turns, with no extra work. **Near the player**
   things move (characters, swaying trees, the camera), so answers kept from earlier frames would
   go stale; the near map's answers are worked out every frame, from pictures drawn again whenever
   what they hold changes (l3-sun-shadows.md, section 9), and use **(a)**, the same code as the
   torches. If near edges ever look wrong, the near map upgrades to several disc points every
   frame (exact, no history, a few near maps' cost); (b) waits for temporal anti-aliasing.
8. **On the GPU.** The CPU is our bottleneck (Anvilmar: GPU 4.9 ms, main thread 6.8 ms; busy spots
   use 7.5–11.5 ms of the GPU's 16.7). The rays are sent by **drawing** the world from the source
   into a depth image, which every GPU does fast, and the drawing is **GPU-driven** from the
   start: one GPU table of every object in the world (its mesh, placement and bounds), a small
   GPU program that picks what falls inside each view and writes its own draw list, and one
   command from the CPU per map, however big the world. Characters are posed on the GPU from the
   same bone data the main picture uses; the CPU copies nothing. Vulkan and DX12 do this
   natively; on Metal wgpu replays it as ordinary draws (it works, the CPU saving is smaller).
   Why drawing before hardware ray tracing: the world table is the foundation both need (ray
   tracing builds its searchable copy of the world from the same table); ray tracing first would
   need drawing as a fallback for cards without it, two answers to one question from day one;
   and in our wgpu (27) ray queries are experimental and Vulkan-only. Hardware ray tracing comes
   later as its own step, with GI, replacing the answer behind the same question. The fog volume
   and its light shafts read the same visibility, so they reach as far.
9. **Rain uses the same system.** Its direction is gravity plus the shared world wind (its slow
   heading and veer, not single gusts). Its spread of directions plays the part of the sun's disc.
   The falling drops and the wet surfaces use the same direction; the drops add the viewer's own
   motion on top, as rain seen while running really does.
10. **Every light has a real size, and one law makes its shadows soft.** The sun's and moon's
   discs, a torch's flame, a lantern's glass: every light record carries its size, every
   shadow's softness comes from that size and the distances, and no light keeps a tuned
   softness constant. The shaders ask one question for every light ("how much of this light,
   with its size, reaches P?"). **How** each kind of light gets its answer is the visibility
   system's choice, by cost: the estimate (way (a) in decision 7) for the many torches, whose
   small flames make it nearly exact and whose cached cube faces could not afford redrawing from
   many points; for the sun and moon, the estimate near the player (where things move) and the
   exact way (c) in the far map (where the rotating disc fills it by itself). With hardware ray tracing later, every light
   uses the same exact method (a ray per pixel toward a random point of the light, built up over
   frames), as a change inside the visibility system only.

### What this changes in earlier decisions

- **L3's shadow reach (decided 2026-12-10).** That decision said: sun shadows reach the view
  distance through 4 cascades of 2048² each, the far ones drawing only casters big enough to show.
  This design keeps the reach and changes the far end: the near map may still be split into
  cascades (tuned while building), but the outermost cascades become the **far map**, built up
  over frames from the rotating disc, instead of redrawn every frame. Why: redrawing the far
  world every frame costs draw commands on the CPU, our bottleneck. Building it up over frames
  costs a fraction of that.
- **The "live terrain heightfield trace past the view distance"** (same decision, marked later)
  is not needed: the far map already reads the coarse distant terrain as a caster.
- **The top-down sky-visibility view after L3** (agreed 2026-12-10, to be folded into GI later)
  is this same system with the direction straight up.
- Unchanged: M4 before L3; the moon shares the map with the sun; the fog volume and light shafts
  move onto the same visibility (decision 8 above); no on/off switch for sun shadows, cost
  settings only.

## 3. Where it sits in the packages

```mermaid
flowchart LR
    subgraph Model["«package» Model: every ground truth"]
        TIME[(Server time)]
        SKY[Sky<br/>sun and moon from the time:<br/>direction, size, colour, strength]
        WEATHER[Weather<br/>wind field, rain or snow:<br/>direction, spread, wetness]
        SNAP[Scene snapshot]
        TIME --> SKY
        TIME --> WEATHER
        SKY --> SNAP
        WEATHER --> SNAP
    end
    subgraph Controller["«package» Controller: delivers"]
        FEED[Renderer feeder]
    end
    subgraph View["«package» View, Visual half"]
        RIF{{"«interface» Renderer<br/>records: FrameLight, FrameWeather"}}
        subgraph Adapter["the adapter (Bevy today, ours later)"]
            VIS[Visibility<br/>answers V for each source]
            NEAR[Near map<br/>true every frame:<br/>drawn again on any change]
            FAR[Far map<br/>rotating disc, built up]
            SCENE[scene.wgsl<br/>visibility P, source]
            SHADERS[Every surface shader,<br/>fog shafts, rain]
        end
    end
    SNAP -- snapshot --> FEED
    FEED -- FrameDescription --> RIF
    Adapter -- implements --> RIF
    VIS --> NEAR
    VIS --> FAR
    SHADERS -- ask --> SCENE
    SCENE -- reads --> NEAR
    SCENE -- reads --> FAR
```

In plain words:

- **The Model decides where the sun is.** `Sky` turns the server time into a sun and a moon.
  `Weather` turns the wind field and the weather into a rain or snow direction. Neither knows
  anything about maps, rays or the GPU.
- **The records carry sources, not shadows.** The frame description says "the sun is here, this
  big, this bright" and "rain comes from there, this spread out". Each is a **source**: a direction
  and an angular size.
- **Visibility is an engine internal.** The adapter decides how to answer V: the near map, the far
  map, how many rays and how often. A wgpu or C++ engine can answer it differently, including with
  ray tracing, and nothing outside the adapter changes.

## 4. The records

```mermaid
classDiagram
    direction LR
    class FrameDescription {
        light : FrameLight
        weather : FrameWeather
    }
    class FrameLight {
        sun : SkySource
        moon : SkySource
        sky : colours
        fog : colour, distances
    }
    class FrameWeather {
        precipitation : SkySource
        wetness : 0 to 1
    }
    class SkySource {
        direction : unit vector toward the source
        kind : direction, or point at a position
        angular size : degrees
        colour, strength : for lights, linear units
        visibility : wanted, or not
    }
    class PointLight {
        position, colour, strength, reach
        radius : the light's real size, NEW
        casts shadows
    }
    FrameDescription *-- FrameLight
    FrameDescription *-- FrameWeather
    FrameDescription *-- PointLight : the light table
    FrameLight *-- SkySource : sun, moon
    FrameWeather *-- SkySource : rain or snow
```

- **SkySource** is one record for anything that arrives from the sky: the sun, the moon, rain,
  snow. Visibility treats them all the same way; only lights carry a colour.
- **The moon** is a source with its own direction from the time, drawn as a sphere lit by the sun
  (its phase follows from where the sun is: always full while it runs half a turn behind).
- **PointLight gains a radius,** its real size. It sets how soft that light's shadows are,
  under the same law as the sun's angular size (decision 10). The size comes from data, in this
  order: the light's own authored size (mod lights made in Blender carry one); else the size of
  its flame, the spawn area of the fire effect on its model (a light placed on its own in a
  building takes the nearest flame's, found at load); else one small default, about a hand's
  width, tuned in game. No guessing a light's kind from file names.
- **FrameLight's other fields** (sky colours, fog, exposure) are M4's and later steps' business.
  This design only replaces `sun_direction`, `directional_shadow` and `shadow_distance`.

## 5. How a far map is built over frames

```mermaid
flowchart TB
    A[Frame starts] --> B[Turn the disc<br/>by the golden angle]
    B --> C[Pick this frame's subset<br/>of ray lanes in the ring]
    C --> D[Send them from this frame's point<br/>on the source's disc]
    D --> E[Keep each ray's first hit]
    E --> F[Write the first hits into<br/>the far map's lanes;<br/>the old map stays until<br/>its replacement is complete]
    F --> F2[Each far ground point adds<br/>its lit-or-not answer<br/>from this disc point<br/>to its running average]
    F2 --> G[Shaders read V: near map close by<br/>soft edge estimated from the size;<br/>beyond it the far ground's average,<br/>other far surfaces estimated<br/>from the far map]
    H[Source moved, or<br/>geometry streamed in] -.-> F
```

- **Over a few frames every lane is refreshed.** The current map keeps serving until its
  replacement is complete, then they cross-fade, the same rule the torch shadows follow (a light
  never loses its shadow for a frame).
- **The soft edge** comes from the disc itself (way (c) in decision 7): each lane is sent from a
  different point of the disc, and each point of the far ground averages the lit-or-not answers
  it receives, so where an object blocks only part of the disc the ground is partly lit, wider
  the further the shadow falls. Far surfaces that are not ground (a wall, a room seen through a
  door) have no point in that cache; they read the far map's latest first hits with the estimate
  (a), the same code the near map uses.
- **The sun's next direction is known** (it is a function of the time), so the map is always
  built for where the sun is going. A source that changes suddenly (a weather change) fades in
  over a few frames.
- **Near and far use the same softening law,** so they meet at the seam without a line.

## 6. One piece of code for every light

Our torch shadows (steps B1 and B2) already do much of this for point lights. Where the work is the
same, the sun, the moon, rain and the torches share one piece of code:

| The work | Already done for torches | Shared with the sun, moon and rain |
|---|---|---|
| Draw the GPU's own copy of the world into a depth view, picking regions and items on the GPU, matrices in double precision (`static_gx/torch_casters.rs`) | yes, cube faces | the same drawing with a parallel projection (L3 already planned to generalise it) |
| Keep the static world cached and redraw only what moved (`static_gx/torch_depth.rs`) | static faces cached, moving things overlaid on the nearest lights | the far map is the cached static part; the near map adds moving things |
| Keep the old map until the new one is complete (the B1 flicker lesson) | yes | the far map's background rebuild and cross-fade |
| One atlas, each map sized by how much of the screen it serves (`static_gx/torch_atlas.rs`) | cube faces 64–1024 | sun and moon maps become larger entries of the same allocator |
| Soft edges that grow with distance from the blocker (`light_shadow.wgsl`) | yes, with tuned constants | one physical law for every light: softness from the source's real size (a torch's flame, the sun's disc); the torches lose their tuned constants |
| Re-project the last frames onto this one (`froxel.rs`, the fog volume's history) | (the fog volume) | the pattern for way (b) |
| One question per light in `scene.wgsl` (`point_visibility`) | yes | becomes one visibility question for every source: torch, sun, moon, rain |

New code is only what no light does yet: the parallel projection's ring of lanes and its refresh
order. The step that adds the sun to a shared piece takes the torch-only version out in the same
step, so no two copies exist.

## 7. What it replaces

| Today | After |
|---|---|
| Three sun directions | One `Sky` sun, plus the moon |
| Torch shadows softened by tuned constants | Softness from each light's real size, one law for every light |
| The shadow sun's 18°–65° clamp | Gone: a low sun casts long shadows, and the far map carries them |
| Sun shadows end at `shadowDistance` | Near map, then far map out to the view distance |
| The CPU shelter grid (±48 yd, straight down) | The same visibility system, on the GPU, along the wind-slanted rain direction |
| The drops leaning only with the player's speed | The world's rain direction, plus the viewer's motion |
| Rain and sun answered by unrelated code | One V(P, d) for every source |
| The raindrops' own CPU rays straight down, to land drops on roofs (`weather/precip/pool.rs`, `HeightCache`) | The rain map's first hit along the rain direction, which is where a drop lands |
| Four kinds of light shaft: `volumetric_fog.rs`, `volumetric_light.rs`, the fog volume (`froxel.rs`) and a screen-space blur from the visible sky (`post/sun_shafts.rs`) | One volume of air reading the shared visibility (step W2, leftovers row 18, which now lists all four) |

Leftovers this closes or narrows: row 32 (visibility past the cached region), row 6 (CPU sun
shadows, with L3), the sun half of row 13 (with M4), and it unblocks M3b (rows 17 and 30), whose
rain rule then rests on real visibility everywhere.

## 8. Order of work

```mermaid
flowchart LR
    M4[M4: one sun and moon<br/>in the Model, physical lights,<br/>rows 13 + 15] --> L3[L3: the GPU world table,<br/>GPU-driven drawing,<br/>our own near map from the one sun,<br/>row 6]
    L3 --> L3b[L3b: the far map,<br/>the rotating disc,<br/>row 32 for the sun]
    L3b --> L3c[L3c: rain and snow<br/>on the same system,<br/>wind-slanted; CPU shelter grid deleted]
    L3c --> M3b[M3b: rows 17 + 30,<br/>the indoor gates go]
    L3 --> L4[L4: torch cubes on<br/>L3's GPU-driven drawing;<br/>characters posed on the GPU,<br/>row 8]
```

Each step is a visible change, judged in game, with an FPS journal against the step before.
M4 is the most visible: the shading sun starts to rise and set.

## 9. Questions (all decided)

1. ~~How high the sun climbs at noon.~~ Decided: one fixed path, peak about 55°, sunrise and
   sunset from WoW's dawn and dusk (decision 3). Seasons later if wanted.
2. ~~The moon's path and phase.~~ Decided: the same sine-curve path, half a turn behind the sun,
   always full for now; low in the sky it dims and reddens by the same air law as the sun
   (decision 3).
3. ~~The soft edge.~~ Decided: (c) in the far map (the rotating disc), (a) near the player
   (decision 7).
4. ~~Rays by drawing or by hardware ray tracing first?~~ Decided: drawing, GPU-driven from the
   start, on one GPU world table that ray tracing reuses later (decision 8).
5. ~~Does night come only from the sun setting?~~ Decided: yes. Night is caused, not painted:
   the sun really sets (dimming and reddening by the air law, no light below the horizon); the
   sky stays lit for a while after sunset (twilight: W1's atmosphere; until then WoW's colour
   tables, which turn at the same dusk as our sun); the moon takes over as the night's
   directional light, always on, shadows by the sun's rules. Night's blue is the eye's night
   vision (the Purkinje shift), applied in step H's tone step by how dark the scene is, the same
   for moonlight, caves and dark rooms; WoW's blue night colours become data W1 fits each zone's
   air to, never a tint on the light. The moon keeps its real ratio to the sun (about
   1 : 400,000); H's eye adaptation brings night to a playable level, its range tuned in game.
6. ~~Where a lamp's size comes from.~~ Decided: from data (section 4): the authored size, else
   its flame's spawn area, else one small default.

## 10. Tuned while building, not decided here

The sun's and moon's peak heights (about 55° and 45° to start), the ray spacing near and far, the ring's size and the view wedge, how many lanes each frame
sends, how fast old samples fade, the seam width, the self-shadow margin (it grows as the source
gets lower), the rain's spread, the default lamp size, and (in H) how far the eye adapts at
night.

## 11. Modding check

- A mod changes the time of day or the sun's path: it changes the Model's `Sky` through a
  command; everything that reads the sun follows. **Yes.**
- A mod adds weather (a sandstorm slanting sideways): a new `Weather` source with its own direction
  and spread; visibility answers it like rain. **Yes.**
- A mod replaces the renderer: it answers V(P, d) its own way. **Yes.**

## 12. What these techniques are called

So the design can be checked against the literature:

| Part of the design | Usual name |
|---|---|
| Rays from the light, first hit kept | **shadow mapping** (Williams, 1978) |
| Dense near map, coarser maps further out | **cascaded shadow maps** |
| Far maps refreshed a slice at a time and kept between frames | **cached / time-sliced shadow cascades**; tiled versions are **virtual shadow maps** |
| The soft edge from the light's size and the distance to the blocker | **PCSS**, percentage-closer soft shadows (Fernando, 2005); the torches' filter is one |
| Averaging the answers from many points of the light | **area-light sampling**, Monte Carlo integration over the light; with shadow maps, Heckbert & Herf (1997) |
| Points spread by the golden angle | a **Vogel disc** (a Fibonacci spiral), a low-discrepancy pattern |
| Turning the pattern each frame and building up the result | **temporal accumulation** (with re-projection, as in temporal anti-aliasing and ray-traced soft shadows) |
| Shadow maps that can be blurred directly | **variance / moment shadow maps**: an approximation that leaks light at overlaps, not used here |

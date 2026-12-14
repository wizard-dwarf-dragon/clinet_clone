# One sun, and how far light and rain reach (design)

Status: **Draft, 2026-12-14.** Nothing here is built. Every diagram is Mermaid (GitHub draws it).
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
each frame, built up over time. That spreads the cost and gives the physically correct soft edge
of a sun that is not a point. Real ray tracing can later answer the same question without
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

1. **One sun and one moon, in the Model.** One `Sky` class owns them. Shading, shadows, the sky
   disc, fog shafts, rain and later GI all read the same sun. The three suns above go.
2. **The sun is a disc at infinity.** It has a direction, not a position: its rays arrive
   parallel, which is exact for a sun this far away. It is about 0.5° wide, and that width is what
   softens shadows the further they fall. The record keeps the option of a light with a real
   position (a flag: direction or point), so a nearby sun stays possible for other games; this
   client does not use it.
3. **The sun's direction is a function of the server time.** It rises in the east and sets in the
   west, as on the in-game map. Every player sees the same sun at the same moment.
4. **The renderer asks one question, V(P, d).** In the shaders it is one named function in
   `scene.wgsl`. What answers it is the engine's business: our ray grids now, hardware ray tracing
   later.
5. **Rays go from the source, and only the first hit counts.** Everything behind the first hit is
   in shadow (or dry) without further work, so the cost depends on the number of rays, never on
   what lies behind them.
6. **Near the camera: everything, every frame.** A dense map, recalculated each frame, handles the
   area around the camera and every moving thing.
7. **Further out: the rotating disc.** Sparse rays land in a ring around the camera out to the view
   distance, denser where the camera looks and sparser further away. Each frame sends a different
   subset, from a different point on the source's disc, turned by the golden angle (about 137.5°),
   so the pattern never repeats. Results build up over frames and old ones fade. This holds the
   static world only; far moving things cast shadows too small to matter.
8. **On the GPU.** The CPU is our bottleneck (Anvilmar: GPU 4.9 ms, main thread 6.8 ms; busy spots
   use 7.5–11.5 ms of the GPU's 16.7). The first way of sending the rays is to draw the world
   from the source into a depth image, which every GPU does fast. Hardware ray queries replace it
   later. The fog volume and its light shafts read the same visibility, so they reach as far.
9. **Rain uses the same system.** Its direction is gravity plus the shared world wind (its slow
   heading and veer, not single gusts). Its spread of directions plays the part of the sun's disc.
   The falling drops and the wet surfaces use the same direction; the drops add the viewer's own
   motion on top, as rain seen while running really does.

### What this changes in earlier decisions

- **L3's shadow reach (decided 2026-12-10).** That decision said: sun shadows reach the view
  distance through 4 cascades of 2048² each, the far ones drawing only casters big enough to show.
  This design keeps the reach and changes the far end: the near map may still be split into
  cascades (tuned while building), but the outermost cascades become the **far map**, built up
  over frames from the rotating disc, instead of redrawn every frame. Why: redrawing the far
  world every frame costs draw commands on the CPU, our bottleneck. Building it up over frames
  costs a fraction of that, and gives the soft edge as well.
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
            NEAR[Near map<br/>every frame]
            FAR[Far map<br/>rotating disc, built up]
            SCENE[scene.wgsl<br/>visibility P, source]
            SHADERS[Every surface shader,<br/>fog shafts, rain]
        end
    end
    SNAP -- snapshot --> FEED
    FEED -- FrameDescription --> RIF
    RIF -- passes calls to --> VIS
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
    FrameDescription *-- FrameLight
    FrameDescription *-- FrameWeather
    FrameLight *-- SkySource : sun, moon
    FrameWeather *-- SkySource : rain or snow
```

- **SkySource** is one record for anything that arrives from the sky: the sun, the moon, rain,
  snow. Visibility treats them all the same way; only lights carry a colour.
- **The moon** is a source with its own direction from the time, lit by the sun (its phase follows
  from where the sun is). Whether it is drawn as a lit sphere is open (section 8).
- **FrameLight's other fields** (sky colours, fog, exposure) are M4's and later steps' business.
  This design only replaces `sun_direction`, `directional_shadow` and `shadow_distance`.

## 5. How a far map is built over frames

```mermaid
flowchart TB
    A[Frame starts] --> B[Turn the disc<br/>by the golden angle]
    B --> C[Pick this frame's subset<br/>of ray lanes in the ring]
    C --> D[Send them from this frame's point<br/>on the source's disc]
    D --> E[Keep each ray's first hit]
    E --> F[Blend into the far map:<br/>new in, old fading out]
    F --> G[Shaders read V from the<br/>near map close by,<br/>the far map beyond,<br/>blended at the seam]
    H[Source moved, or<br/>geometry streamed in] -.-> F
```

- **Over a few frames every lane is visited from many points of the disc.** Where an object
  blocks only part of the disc, the average is a partial shadow: the real soft edge, wider the
  further the shadow falls.
- **The sun's next direction is known** (it is a function of the time), so the map is always
  built for where the sun is going. A source that changes suddenly (a weather change) fades in
  over a few frames.
- **Near and far use the same softening law,** so they meet at the seam without a line.

## 6. What it replaces

| Today | After |
|---|---|
| Three sun directions | One `Sky` sun, plus the moon |
| The shadow sun's 18°–65° clamp | Gone: a low sun casts long shadows, and the far map carries them |
| Sun shadows end at `shadowDistance` | Near map, then far map out to the view distance |
| The CPU shelter grid (±48 yd, straight down) | The same visibility system, on the GPU, along the wind-slanted rain direction |
| The drops leaning only with the player's speed | The world's rain direction, plus the viewer's motion |
| Rain and sun answered by unrelated code | One V(P, d) for every source |

Leftovers this closes or narrows: row 32 (visibility past the cached region), row 6 (CPU sun
shadows, with L3), the sun half of row 13 (with M4), and it unblocks M3b (rows 17 and 30), whose
rain rule then rests on real visibility everywhere.

## 7. Order of work

```mermaid
flowchart LR
    M4[M4: one sun and moon<br/>in the Model, physical lights,<br/>rows 13 + 15] --> L3[L3: our own GPU near map<br/>from the one sun, disc softening,<br/>row 6]
    L3 --> L3b[L3b: the far map,<br/>the rotating disc,<br/>row 32 for the sun]
    L3b --> L3c[L3c: rain and snow<br/>on the same system,<br/>wind-slanted; CPU shelter grid deleted]
    L3c --> M3b[M3b: rows 17 + 30,<br/>the indoor gates go]
    L3 --> L4[L4: torch cubes on<br/>L3's depth-view system]
```

Each step is a visible change, judged in game, with an FPS journal against the step before.
M4 is the most visible: the shading sun starts to rise and set.

## 8. Open questions

1. **How high the sun climbs at noon.** One fixed arc (we suggest a peak of about 55°), or
   seasons from the server date later?
2. **The moon's path and phase,** and whether it is drawn as a sphere lit by the sun.
3. **Rays by drawing or by hardware ray queries first?** We suggest drawing (every GPU), with ray
   queries as a later upgrade behind the same question.
4. **Does night come only from the sun setting?** M4 decides how the sky's colours and the moon
   take over once the sun is below the horizon.

## 9. Tuned while building, not decided here

The ray spacing near and far, the ring's size and the view wedge, how many lanes each frame
sends, how fast old samples fade, the seam width, the self-shadow margin (it grows as the source
gets lower), and the rain's spread.

## 10. Modding check

- A mod changes the time of day or the sun's path: it changes the Model's `Sky` through a
  command; everything that reads the sun follows. **Yes.**
- A mod adds weather (a sandstorm slanting sideways): a new `Weather` source with its own direction
  and spread; visibility answers it like rain. **Yes.**
- A mod replaces the renderer: it answers V(P, d) its own way. **Yes.**

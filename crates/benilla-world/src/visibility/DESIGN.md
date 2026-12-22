# Visibility, step L3: our own sun shadows (design)

Status: **Superseded** by [l3-sun-shadows.md](../../../../docs/architecture/l3-sun-shadows.md),
which is built. This draft of 2026-12-15 is kept for its reasons only. It was written before the restructure plan:
it is redone inside the Bevy adapter, through the rendering interface, when the lighting resumes
([restructure-plan.md](../../../../docs/architecture/restructure-plan.md), phase 5). This file
then moves to the adapter's folder. Diagrams are Mermaid (GitHub draws
them). No Rust here on purpose. L3 builds the near half of
[sun-and-visibility.md](../../../../docs/architecture/sun-and-visibility.md) (decisions 4 to 8,
10) under the rules of [renderer-interface.md](../../../../docs/architecture/renderer-interface.md).
It closes leftovers row 6. **It is a visible change**, judged in game.

## In one paragraph

Today the sun's shadow is drawn by Bevy's own directional light on a private layer, from copies
of the world that the main thread builds and re-uploads (the CPU is our bottleneck). Past 80 yards
it fades to fully lit. Units sample it once at their feet. L3 replaces all of that with one
**visibility system inside the renderer's adapter**. It keeps a **GPU world table** of everything
that can block light. A small **GPU program** picks, for each shadow view, what lies inside it and
writes its own draw list. The CPU sends **one command per shadow view and vertex layout**, however
big the world is. The **near map** (a few cascades around the camera, redrawn every frame) is
drawn from that table. Every surface asks **one question in `scene.wgsl`**: how much of this
source reaches this point? The answer's soft edge comes from the source's real size (the sun's
0.53°), through the same softening code the torches use. Nothing in the Model changes except that
the shadow **cost settings** become a record. Sun shadows are always on.

## What is wrong before L3

| Today | Why it is wrong |
|---|---|
| Bevy `DirectionalLight` on private layer 31, cascades from Bevy (`shadow_core.rs`) | An engine detail we do not own: one cascade, Bevy's filter, a two-frame handshake to re-aim it (`ShadowHandover`) |
| Casters are CPU copies: static world (`world_shadow.rs`, `static_gx/shadow.rs`: 350k triangles in a city, 5 to 9 ms of vertex work on a task), characters CPU-skinned into one mesh (`character_shadow.rs`), leaf canopies one mesh per texture | Main-thread and upload cost; rebuilt at a capped rate (30 Hz), so shadows lag; caster reach is a setting |
| Casters do not sway: trees move in the wind, their shadows do not | The copies are frozen vertex positions |
| A unit samples the shadow once at its feet and dims as a whole (`WOW_RIG_SKIN` in `wow_model.wgsl`) | A workaround: the CPU copy of the unit shadows itself per pixel. A unit half in a sunbeam is all lit or all dark |
| Past `shadowDistance` (80 yd) the shadow fades to lit | Far interiors get full sun (row 6's known symptom). L3 does not fix the far end yet: that is L3b's far map. L3 makes the near end ours |
| On/off switches `worldShadows`, `characterShadows`; rates `worldShadowRate`, `characterShadowRate`; `shadowCasterReach` | Switches choose the model (not allowed); rates and reach exist only because of the CPU copies |
| Fog shafts (`volumetric_fog.rs`, `froxel.rs`, `volumetric_light.rs`) read Bevy's cascade texture directly | They must read our map once Bevy's light is gone |

## Decided (the user, 2026-12-15)

1. **Sun shadows are always on.** No switch; only cost settings. What blocks light is the real
   geometry, as before.
2. **L4 comes straight after L3, before L3b.** Until L4 the torch cubes keep their own drawing
   (`static_gx/torch_casters.rs`, the CPU picks regions in the render world); the sun uses the new
   GPU-driven drawing. Two ways to draw the world into a depth view exist for one step only; L4
   moves the torches onto L3's drawing and deletes theirs.
3. **The sun's maps get their own texture in L3** and join the shared shadow atlas in L4 (the
   atlas's live half, 4096², would be filled by four 2048² sun maps alone).
4. **One softening law, taking the source's size.** L3 changes the torches' soft-edge code to take
   the light's size. The sun passes its real 0.53°. Torches pass today's tuned softness written as
   a size, recorded as a leftovers row that L4 closes when lamps get their real size from data.
5. **Settings after L3:** `shadowDistance` (the old map's reach; the near map reaches the view
   distance, docs/architecture/l3-sun-shadows.md), `shadowMapSize` (each
   cascade's edge) and `shadowFilter` (the filter's sample count). Deleted: `worldShadows`,
   `characterShadows`, `worldShadowRate`, `characterShadowRate`, `shadowCasterReach`.

## The design

### Where L3 sits in the packages

```mermaid
flowchart LR
    subgraph Model["«package» Model"]
        SKY[Sky<br/>sun + moon:<br/>direction, size, colour]
        SET[(Settings<br/>shadow cost:<br/>reach, map size, filter)]
        WORLD[World<br/>objects, what is shown]
        SCENE[Scene snapshot]
        SKY -- read --> SCENE
        SET -- read --> SCENE
        WORLD -- read --> SCENE
    end
    subgraph Controller["«package» Controller"]
        FEED[Renderer feeder<br/>triggers, translates,<br/>no game decisions]
    end
    IFACE{{"«interface» Renderer<br/>the rendering interface"}}
    subgraph View["«package» View, Visual half"]
        subgraph Adapter["Bevy adapter"]
            TABLE[World table<br/>every piece that can<br/>block light, on the GPU]
            VIS[Visibility<br/>plans the shadow views<br/>for the source]
            NEAR[Near map<br/>cascades, every frame]
            SC[scene.wgsl<br/>'how much of this source<br/>reaches this point?']
            SH[Every surface shader,<br/>water, wet, fog shafts]
        end
    end
    FEED -- "1. build the snapshot" --> SCENE
    SCENE -- "2. snapshot (read only)" --> FEED
    FEED -- "3. FrameLight, ShadowSettings,<br/>instances and changes" --> IFACE
    Adapter -- implements --> IFACE
    VIS -- "draws from" --> TABLE
    VIS --> NEAR
    SH -- ask --> SC
    SC -- reads --> NEAR
```

In plain words:

- **The Model does not know shadows exist.** It holds the sun and moon (`Sky`, since M4), the
  objects and whether each is shown (the World), and the player's settings. Shadow cost settings
  are settings like any other: the Options window edits them, they are saved, so they are Model
  truth. Nothing in the Model names a map, a cascade or a GPU table.
- **The records carry sources and settings, not shadows.** `FrameLight` says where the sun is and
  how big it looks. A new small record, `ShadowSettings`, carries the three cost settings: the first piece of the
  frame description's `RenderSettings` (renderer-interface.md, 3b). The
  feeder delivers them; it decides nothing.
- **Everything else is the adapter's business.** Which body the map holds, how many cascades,
  what is drawn into them, how the soft edge is computed: all inside the adapter, behind the rendering interface.
  A wgpu or C++ engine (or hardware ray tracing) can answer the same question its own way, and
  nothing outside the adapter changes.
- **What casts a shadow follows from facts the adapter is already handed,** never from markers
  that game code puts on objects: an instance casts when it is shown in the world (the Model's
  fact) and its material blocks light (opaque or cut-out; blended, additive and multiply surfaces
  do not). Where the camera looks does not matter: a wall behind the camera still blocks the sun.

### The adapter's classes

```mermaid
classDiagram
    direction TB
    class FrameLight {
        <<record>>
        sun : SkySource
        moon : SkySource
        sky, fog, far clip, night, glow tier
    }
    class SkySource {
        <<record>>
        direction
        angular size
        colour, strength
    }
    class ShadowSettings {
        <<record, NEW>>
        near reach : yards
        map edge : texels per cascade
        filter samples
    }
    class Visibility {
        chooses the source the map holds
        plans the cascades around the camera
        keeps the old map until the new is drawn
    }
    class WorldTable {
        one entry per piece that can block light
        updated by changes only
    }
    class TableEntry {
        geometry : which shared buffer, which range
        placement : matrix, near the camera's origin
        bounds
        pose : bone set, or none
        surface : solid, or cut out by a texture layer
        wind : how it sways, or none
    }
    class CasterCull {
        <<GPU program>>
        one run per shadow view
        tests bounds against the view
        skips pieces too small to show
        writes the draw lists
    }
    class CasterDraw {
        <<GPU drawing>>
        one command per view and vertex layout
        poses and sways like the main picture
        cut-outs test their texture
    }
    class NearMap {
        cascades around the camera
        redrawn every frame
        own texture until L4
    }
    class SceneQuestions {
        <<scene.wgsl>>
        visibility of a source at P
    }
    class SoftEdge {
        <<light_shadow.wgsl>>
        one law: blocker distance and source size
        shared with the torch cubes
    }
    FrameLight *-- SkySource : sun, moon
    Visibility ..> FrameLight : reads the source
    Visibility ..> ShadowSettings : reads the costs
    Visibility --> NearMap : plans and owns
    WorldTable *-- TableEntry
    CasterCull ..> WorldTable : reads
    CasterCull ..> NearMap : one run per cascade
    CasterDraw ..> CasterCull : draws its lists
    CasterDraw --> NearMap : writes depth
    SceneQuestions ..> NearMap : reads
    SceneQuestions ..> SoftEdge : calls with the source size
```

In plain words:

- **`FrameLight`, `SkySource` and `ShadowSettings` are records** (plain data in `render-records`,
  readable from C). Only `ShadowSettings` is new. `FrameLight` loses two fields that were shadow
  details: `directional_shadow` (which body casts, and the hand-over weight) and
  `shadow_distance` (now `ShadowSettings`' near reach).
- **`Visibility`** is the one class that decides how the question is answered. For L3 it picks the
  source the map holds (the body sending more light; sun and moon are half a turn apart, so the
  other is at or below the horizon), lays out the cascades over the near reach, and asks for them
  to be drawn. It follows the torch rule from B1: a map is never empty for a frame. Because the
  map is redrawn the same frame the sun moves, the two-frame aim-and-acknowledge handshake that
  Bevy's light needed is gone.
- **`WorldTable`** is the adapter's own list of everything that can block light, kept on the GPU.
  Each entry says where its triangles are (which shared buffer and which index range), where it
  stands, how big it is, its bone set if it is posed, whether it is solid or cut out by a texture
  (leaves), and how it sways in the wind. It is updated by changes only: a doodad arriving, a unit
  moving, a region baked. Static scenery and terrain almost never change it.
- **`CasterCull`** is a small GPU program. For each cascade it tests every entry's bounds against
  the cascade's box, drops pieces too small to cover a texel, and writes the draw list itself.
- **`CasterDraw`** draws those lists into the near map: one command per cascade and per vertex
  layout. It poses characters from the same bone data the main picture uses and sways trees and
  grass with the same wind code, so a shadow always matches what is seen (today's shadows do
  neither). Cut-outs test their texture, so leaves cast leaf-shaped shadows.
- **`SceneQuestions`** is `scene.wgsl`: surfaces ask one question, how much of the source reaches
  this point, and get 0 to 1. Inside, the near map is read and the edge softened by
  **`SoftEdge`**, the one law in `light_shadow.wgsl` that the torch cubes use too: the soft
  border grows with the distance from the blocker and with the source's size.

### One frame, in order

```mermaid
sequenceDiagram
    autonumber
    participant F as Renderer feeder<br/>(Controller)
    participant M as Scene snapshot<br/>(Model)
    participant D as «interface» Renderer
    participant V as Visibility<br/>(adapter)
    participant T as World table<br/>(adapter, GPU)
    participant G as GPU
    participant S as Surface shaders
    F->>M: build this frame's snapshot
    M-->>F: sun, moon, settings, what changed
    F->>D: instance changes, FrameLight, ShadowSettings
    D->>T: instance changes
    D->>V: FrameLight, ShadowSettings
    T->>G: upload changed entries only
    V->>V: pick the source, lay out the cascades
    loop each cascade
        V->>G: run CasterCull for this cascade
        G->>G: write this cascade's draw lists
        V->>G: one draw command per vertex layout
    end
    G->>G: near map complete
    S->>G: scene question: how much of the sun reaches P?
    G-->>S: 0 to 1, soft edge from the sun's size
```

In plain words:

- **Steps 1 to 5 are the agreed flow.** The feeder asks the Model, then delivers through the rendering interface.
  The Model is never called by the renderer.
- **Steps 6 to 13 run in the render world** (Bevy runs it beside the next frame's game update),
  and most of the work is on the GPU. The main thread's part is the instance changes it already
  sends today.
- **The CPU's commands do not grow with the world:** per cascade, one cull run and one draw
  command per vertex layout (a handful: static scenery, terrain, models, posed models).

### Not done

- **The rendering interface has only the light calls so far** (`submit_sky`, `submit_light`;
  renderer-interface.md, section 3b). `FrameLight` reaches the adapter through them; `ShadowSettings`
  and the instance calls do not exist yet, and
  the settings come from today's settings code (`VideoConfig`) through the describe step in the
  mixed `benilla-world` crate.
- **The adapter is not its own crate yet.** Its render code lives in the mixed crates. L3's code
  goes in one new folder, `crates/benilla-world/src/visibility/` (this file sits there), beside
  `static_gx`, whose baked regions it reads. It moves with the Bevy adapter when that crate is
  born.
- **Instances are not handles yet.** Entities are still Bevy entities that game code spawns (the
  reach-ins listed in renderer-interface.md). The world table is filled in the render world from
  what Bevy has already extracted (its mesh instances and materials) and from static_gx's baked
  regions. It adds no new marker component to any game object.
- **"Shown in the world"** is today the `ShadowOccluder` walk (a part hidden by the game, not by
  the camera). The table reads it as the Model's shown fact; it becomes `InstanceChange.visible`
  with the Appearance step.
- **The torches keep their own drawing until L4** (decided above), and their `TorchTerrainCell`
  marker, a reach-in, goes with it.

### Spike first

As in M2: before any other code, a short proof that our versions of Bevy (0.18.1) and wgpu (27)
allow each piece, on this machine (Vulkan):

1. A compute program writing draw lists that a draw command reads (indirect drawing with
   `first_instance`, so each drawn piece finds its table entry).
2. One command drawing many pieces (multi-draw indirect; Metal replays it as plain draws).
3. Reading Bevy's shared mesh buffers and its extracted mesh instances from our render code.

**If any piece is not supported, we stop and bring you the alternative.** No silent workaround.

### What L3 deletes

| Deleted | Where |
|---|---|
| The shadow rig: Bevy `DirectionalLight`, private layer 31, proxy caster material, sun aiming, the demand/frame handshake | `benilla-app/src/shadow_core.rs` |
| The world lane: static and leaf caster meshes, their task, the streamed refresh | `benilla-app/src/world_shadow.rs`, `benilla-world/src/static_gx/shadow.rs`, `shaders/shadow_caster_cutout_prepass.wgsl` |
| The character lane: CPU-skinned unit casters | `benilla-app/src/character_shadow.rs`, `shaders/shadow_caster.wgsl` |
| Bevy's shadow fetch in our shaders | `shadow_hook.wgsl` (replaced by the scene question) |
| The unit's one-sample-at-the-feet workaround | `wow_model.wgsl` `WOW_RIG_SKIN` branch |
| The hand-over handshake and the sun/moon shadow weights | `ShadowHandover`, `ShadowBody`, `scene::sun_shadow_weight` / `moon_shadow_weight`, `FrameLight.directional_shadow` |
| `ShadowDistance`, `ShadowFilterGaussian` resources | `lighting/global_light.rs` (the values travel in `ShadowSettings`) |
| Settings `worldShadows`, `characterShadows`, `worldShadowRate`, `characterShadowRate`, `shadowCasterReach` | `cvars.rs` (presets, row counts), `video.rs`, Options rows, debug panel |

The fog shafts (`volumetric_fog.rs`, `froxel.rs`, `volumetric_light.rs`) are only re-pointed at
the near map; they are replaced as a whole in W2 (row 18).

### What you will see

- Shadows look the same or sharper near you (cascades instead of one map).
- **Trees' and grass's shadows sway** with the wind, like the trees.
- **Units shadow themselves per pixel:** an arm shades the body; a unit half in a doorway's sunbeam
  is lit only where the beam hits.
- Low sun: no 18°-65° clamp any more (gone in M4a), so long shadows at dawn and dusk.
- Past the near reach the shadow still fades to lit, as today, until L3b.
- No change indoors except what the shadow itself brings (see "How interiors get sunlight").

### How interiors get sunlight

No surface is told it is indoors. Every surface takes sunlight times its visibility of the sun.
Roofs and walls are drawn into the map two-sided (many WoW interior walls are modelled from the
inside only), so they block the sun from either side. A floor under a roof is dark; floor behind a
door or window lined up with the sun is lit, with an edge as soft as the sun's size and the
distance make it. Far rooms get this from L3b's far map. Light bounced into a room is GI (step C);
the indoor sky dimming (row 9) is the last indoor flag and goes with C.

### Checks

- After the spike: build order (1) world table + cull + drawing + near map for static scenery and
  terrain, old rig deleted in the same commit (first in-game check: buildings, ground, a doorway);
  (2) units and leaves (second check: a unit in a sunbeam, a tree in the wind).
- Each commit: the naga shader test, `cargo fmt`, clippy `-D warnings`, workspace tests at the 43
  baseline, a launch log free of shader errors.
- FPS journal at a quiet spot, interleaved with the M4b binary (`target/benilla-m4b-8814a58e`):
  the main thread should drop (no caster copies), the GPU may rise a little.
- Doorway checkpoints (agreed 2026-12-15): sun into the Goldshire inn, the Ironforge bank door,
  a Stormwind window.

### Modding check

- A mod adds a model: it enters the world table like any instance and casts. **Yes.**
- A mod's leaves cut out by their texture cast leaf shapes. **Yes.**
- A mod replaces the renderer: it answers the visibility question its own way. **Yes.**

### For you to decide

1. **Twilight, when sun and moon are both low.** The map holds one body, the one sending more
   light. For the few minutes when both are near the horizon, the other body shines unshadowed,
   but it is sending almost nothing then. Recommended: accept it (a second map would double the
   cost for an invisible difference) and note it in the leftovers table, to close if L3b's far
   map or hardware ray tracing makes a second source cheap.
2. **The folder name** `visibility/` and the class names above (`Visibility`, `WorldTable`,
   `CasterCull`, `CasterDraw`, `NearMap`, `SoftEdge`): the code will use exactly these names.

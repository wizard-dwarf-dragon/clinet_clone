# render-records: the renderer interface's records

This crate holds the **records**: what the game hands a renderer, as plain data. It depends on
nothing, so Bevy's renderer today, a wgpu renderer or a C++ renderer later can all read it. The
**rendering interface**'s calls carry these records, and each **adapter implements** the interface
(the Adapter pattern): a call lands in the adapter, which translates the records into its own
engine. The steps M1 to M4 below were built before either existed, went around them, and **are not
done** (renderer-interface.md, seventh revision). The rendering interface and the Bevy adapter now
exist, with the frame's light as their first calls (renderer-interface.md, sections 3b and 3d); the
rest follows the phases of
[docs/architecture/restructure-plan.md](../../../../docs/architecture/restructure-plan.md). The
whole design is in
[docs/architecture/renderer-interface.md](../../../../docs/architecture/renderer-interface.md); this
file shows what is built so far.

## Step M1: the frame's light

Each frame, the game **describes** its light as two records. An adapter then **packs** them into
whatever its GPU wants. No adapter exists yet: today the packing is done by code in a mixed crate
that becomes the Bevy adapter's (ledger rows L1, F7), into the same rows the shaders have always
read, so nothing on screen changes.

```mermaid
flowchart LR
    S[(Game light state<br/>sun, fog, lamps, torches,<br/>live dials)] --> D[Describe<br/>build_light_data]
    D --> FL[FrameLight<br/>sun, sky, fog,<br/>directional shadow, glow tier]
    D --> LT[LightTable<br/>every point light:<br/>position, reach, colour,<br/>shadow slot]
    FL --> P[Pack<br/>pack_header_rows,<br/>pack_point_rows]
    LT --> P
    P --> G[(GPU light rows)]
    LT --> FX[Fog lamps and<br/>fog volume]
```

```mermaid
classDiagram
    class FrameLight {
        ambient, sun_color, sun_specular
        sun_direction
        fog : Fog
        room_fog : Fog
        fog_enabled, far_clip, night
        directional_shadow
        shadow_distance
        glow_tier
    }
    class Fog {
        color, start, end
    }
    class LightTable {
        as_slice() PointLight[]
    }
    class PointLight {
        position, reach
        color
        shadow_slot
    }
    FrameLight --> Fog
    LightTable o-- PointLight
```

In plain words:

- **FrameLight** is the light every surface shares: the sky, the sun, the two fogs, how strongly
  the sun or the moon casts its shadow (one signed number: positive for the sun, negative for the
  moon) and how far that shadow reaches.
- **LightTable** lists every point light, nearest the camera first. Each light carries its final
  colour (every live gain, flicker and fade already applied) and the shadow cube it casts into.
- **The fog effects read the same table** the shaders are packed from, so they can never see a
  light the world does not.
- **Describe** belongs to the game; **pack** belongs to the Bevy adapter. Only the packer and
  `scene_layout.wgsl` know the GPU row layout (since M2; see below).

### What M1 left for later

- Since step M4b the sun and the moon are physical lights in linear units. The fog colours are
  still Light.dbc's gamma values (ledger row F10c).
- `room_fog` is the fog of the room the camera stands in: a camera-position switch on the
  atmosphere (LEFTOVERS row 21) that goes in step W1.
- The water's colour rows are not frame light. They are packed beside these rows, unchanged,
  until step W moves water's inputs.
- The table still has the hidden admission cap (LEFTOVERS row 26). It stays until the adapter
  bins the lights itself (the restructure plan keeps row 26 open).

## Step M2: one place the shaders read the scene from

Before M2, six shaders each declared their own copy of the light buffer's row layout, three
declared the light-shadow table, and three carried identical copies of the "every point light"
loop. Now the layout is written once, and every shader asks named questions instead of reading
rows. Nothing on screen changes: the bytes, the maths and the order of operations are the same.

```mermaid
classDiagram
    class scene_layout {
        <<WGSL module>>
        FrameRows : rows 0-20, point table, settings, rain shelter
        ModelRegions : rig tables, tints, origins, mat-anim, waterlines
        LightBlob : FrameRows + ModelRegions + palettes
        binding 90 blob
        binding 91 shadow_atlas
        binding 92 shadow_sampler
        binding 93 shadow_table
    }
    class scene {
        <<WGSL module>>
        settings()
        ambient() sun_color() sun_specular()
        to_sun() sun_travel() sun_on() night() glow_tier()
        sun_shadow_weight() moon_shadow_weight() shadow_reach()
        far_clip()
        fog() room_fog() fog_for(in_room)
        water_swatch(i)
        point_count() point_position(i) point_reach(i) point_color(i)
        point_visibility(i, P, N)
        points(surface, P)
        rain_open(P)
    }
    class model_regions {
        <<WGSL module>>
        rig_base(slot) palette_row(i) rig_origin(slot)
        rig_tint(slot) mat_anim(i) water_clip(slot)
    }
    class light_shadow {
        <<WGSL module>>
        TorchTable
        light_shadow(cube, P, N, atlas, sampler)
    }
    class scene_inputs {
        <<Rust module>>
        SCENE_GROUP_DEF
        binding numbers 90 to 93
        set_scene_group(pipeline, group)
        scene_layout_entries()
        scene_material!(light or full)
    }
    scene ..> scene_layout : reads
    model_regions ..> scene_layout : reads
    scene ..> light_shadow : asks visibility
    scene_layout ..> light_shadow : table type
    scene_inputs ..> scene_layout : same numbers
    class Receivers {
        <<the shaders>>
        terrain, wow_model, static_gx
        wdl, liquid, wow_effect
    }
    Receivers ..> scene : ask
    Receivers ..> model_regions : wow_model only
```

In plain words:

- **`scene_layout.wgsl`** is the only file that knows the row layout and declares the bindings.
  Nothing else reads it except the two modules below.
- **`scene.wgsl`** answers every question a surface asks about the scene: the sun and sky, the
  sun shadow's weights and reach, the farclip wall, the fog (the scene's or the room's), the
  water's colour swatches, each point light, how much of a light reaches a point
  (`point_visibility`), all point lights on a surface at once (`points`), and how open a point is
  to the rain. When a renderer answers a question differently (sun cascades in L3, ray-traced
  visibility later), only this file changes.
- **`model_regions.wgsl`** is the model data that rides the same buffer (bone palettes, rig
  tables, mat-anim rows, waterlines). It is not frame light, so it has its own module. The buffer
  itself is split later, when models move behind the renderer interface.
- **`light_shadow.wgsl`** samples a light's shadow cube. It used to live inside `shadow_hook.wgsl`,
  which needs Bevy's view bindings for the sun; split out, it depends on nothing, so every pass can
  use the scene (the particle pass included).
- **The binding numbers are the same everywhere** (90 blob, 91 atlas, 92 sampler, 93 table). Only
  the group differs, and each pipeline names it with the `SCENE_GROUP` shader def: a Bevy
  material uses its own group (3), the static pass group 2, the particle pass group 1.
- **On the Rust side**, `scene_inputs.rs` holds the numbers, the def, the layout for hand-built
  pipelines and the `scene_material!` macro that gives every material the same scene fields.
  Materials whose shaders ask no shadow question (far terrain, water) take the light blob alone.

```mermaid
sequenceDiagram
    participant G as Game (global_light, MonkeyFrame, shelter, rig regions)
    participant B as Light blob + shadow table (GPU buffers)
    participant P as Pipeline (material / static pass / particles)
    participant S as scene.wgsl
    participant R as A receiver shader
    G->>B: pack and upload, once a frame
    P->>P: SCENE_GROUP = its group; bind 90..93 there
    R->>S: to_sun(), fog_for(in_room), points(surface, P) ...
    S->>B: read the rows (only scene_layout names them)
    S-->>R: the answer
```

### Where M2 sits in the packages

```mermaid
flowchart LR
    subgraph Model["«package» Model: decides what is seen"]
        WL[(World light state<br/>sun, moon, time of day,<br/>lamps and torches, fog, rain)]
        SET[(Settings<br/>the graphics options)]
        SNAP[Scene snapshot<br/>lights in game terms]
    end
    subgraph Controller["«package» Controller: delivers"]
        RFEED[Renderer feeder]
    end
    subgraph View["«package» View, Visual half"]
        RIF{{"«interface» Renderer<br/>the rendering interface;<br/>records: FrameLight, LightTable"}}
        subgraph Adapter["Bevy adapter, today's engine"]
            PACK[Pack<br/>rows into the GPU buffers]
            INPUTS[scene_inputs.rs<br/>binding numbers, group def,<br/>scene_material!]
            LAYOUT[scene_layout.wgsl<br/>the one row layout]
            SCENEW[scene.wgsl<br/>the questions]
            MR[model_regions.wgsl]
            LS[light_shadow.wgsl]
            SH[The 6 shaders]
        end
    end
    WL --> SNAP
    SET --> SNAP
    SNAP -- snapshot --> RFEED
    RFEED -- FrameLight + LightTable --> RIF
    Adapter -- implements --> RIF
    PACK -- GPU buffers --> LAYOUT
    INPUTS -. same numbers .- LAYOUT
    SH -- ask --> SCENEW
    SH -- wow_model only --> MR
    SCENEW -- reads --> LAYOUT
    MR -- reads --> LAYOUT
    SCENEW -- visibility --> LS
```

In plain words:

- **All of M2 is inside the View's Visual half, behind the Renderer interface.** The Model and
  the Controller never see a shader, a row or a binding number; they deal in game terms and in the
  interface's records. A wgpu or C++ renderer replaces the whole adapter box and reads the same
  records.
- **The records cross the rendering interface.** `FrameLight` and `LightTable` (M1) are what crosses into the
  View. The adapter translates them: it packs them into GPU rows; `scene_layout.wgsl` is the only shader file that knows
  those rows; every shader asks `scene.wgsl`.

Not done: each of these breaks the architecture and is a row of
[the ledger](../../../../docs/architecture/ledger.md):

- **The packing is not in the adapter yet.** The records now go through the rendering interface
  into the Bevy adapter, but the packer still lives in the mixed `benilla-world` crate and reads the
  adapter's delivered light back (rows L1a and L1b).
- **The snapshot and the feeder are not separate code yet** (row L3). `lighting::global_light`'s describe
  step (in the mixed `benilla-world` crate) reads the game state directly and fills `FrameLight`
  and `LightTable`. Moving that reading into the Model's scene snapshot, and the hand-over into the
  renderer feeder, is part of the Model–View cleanup.
- **Not every row comes through the records yet.** The frame settings block (`MonkeyFrame`), the
  rain shelter grid and the per-model regions (bone palettes, rig tables, mat-anim rows) are still
  packed straight from game state (row L4). The model data joins the records when models move
  behind the interface (phase 4b).
- **The files live in mixed crates** (row F7). `scene_inputs.rs` and the shaders are in
  `benilla-assets`, the packer in `benilla-world`; they move to `bevy-adapter` in phase 3.

## Step M3 (design approved 2026-12-14): general material records

### The rule M3 follows

Three pieces sit on the rendering boundary (fifth revision of
`docs/architecture/renderer-interface.md`):

- **The records** (this crate): plain data with names, no behaviour, no engine.
- **The rendering interface** (its own crate, `renderer`): passes each call on and later retrieves
  the results. It translates nothing. It is built first, before any new rendering work (phase 1 of
  the restructure plan).
- **The adapter**: gets the records as the contents of each call and **translates them into its
  own engine**. It never calls, holds or reads the interface.

And one more rule for what goes **into** the records: **general material terms only**, words any
model format can fill (a WoW model, a mod's glTF model). WoW words stay in the WoW **loaders**,
which translate the file's facts into these general terms. Engine tricks stay in the **adapter**.

### What was wrong before M3

A model's material tells its shader what kind of surface it is through **numbers that stand for
modes**, and most of those modes are WoW words or Bevy tricks:

- "WMO surface" is `model_flags.x > 0.5`. "Additive glow" is bit 2 of a float (`clutter_fade.z`)
  that the shader converts back to an integer. The INT/TRANS batch class is `tint.w` being 1 or
  2, tucked into the colour tint. "Mod2x" is `stage1.x > 1.5`.
- The static pass writes the same facts as real bits, but defines them twice (once in Rust, once
  in `static_gx.wgsl`), at different positions from the model path.
- One lane (`sun_scale.x`, the old terrain-shade selector) is written and never read.

### What each WoW fact really means

We checked what every fact does in the shaders. Each one is a WoW name for a general idea, an
engine trick, or a temporary indoor gate:

| Today | What it really does | In M3 |
|---|---|---|
| WMO | The vertex colours are baked light, not colour: the colour and alpha come from the texture alone | `vertex_colors: BakedLight` (ignored, as our no-baked rule says) |
| MOMT SIDN colour | A glow that comes on at night | `emission` colour with `emission_when: AtNight` |
| CLASS_INT / CLASS_TRANS (indoors) | Only weights that glow: none on INT, by vertex alpha on TRANS | `emission_mask: Full, None or VertexAlpha` |
| WINDOW | A brighter bloom on that glow | `emission_bloom` (a choice: `Standard` or `Window`) |
| M2 render flags, blend modes | Depth write, depth test, Additive, Mod, Mod2x, fog colour | `depth_write`, `depth_test`, `blend`, `fog` |
| Env-mapped batch | Texture coordinates from a reflection, not the mesh | `uv_source: Mesh or SphereReflection` |
| Clutter, leaf batches | Fades out with distance, sways as grass or as a tree | `distance_fade` (near, far), `wind: None, Grass or Tree` |
| WMO batch order | Draw order between coplanar layers | `layer_order` |
| WMO skybox lane | Draws at infinity, behind the world | `draw_at_infinity` |
| INTERIOR | The indoor sky dimming (row 9), the rain gate (row 17), skipping the parallax sun shadow (new row 30) | `INDOORS`, **marked temporary**: deleted with rows 9, 17, 22 and 30 |
| Fade twin, depth-prime twin, twin cutout, far-side copy, opaque guard | Extra draws and guards Bevy needs to fade, prime depth, split at the water plane, and work around Metal | **Not in the records**: the Bevy adapter's own private bits |

### The design

```mermaid
classDiagram
    direction LR
    namespace render_records {
        class MaterialData {
            base_texture, wrap_u, wrap_v
            vertex_colors : None, Tint, BakedLight
            unlit
            blend : Opaque, Cutout, Blended, Additive, Modulate, Modulate2x
            depth_write, depth_test
            fog : Scene, Black, White, Grey, Off
            emission, emission_when, emission_mask
            emission_bloom
            normal_map, relief
            second_layer : None, Modulate, Modulate2x
            uv_source, uv_offset, uv animation
            color_tint, color animation
            distance_fade : near, far
            wind : None, Grass, Tree
            layer_order, draw_at_infinity
            ui_clip
            INDOORS : temporary
        }
    }
    namespace WowLoaders {
        class DescribeWowMaterial {
            M2 batch to MaterialData
            WMO batch to MaterialData
        }
    }
    namespace BevyAdapter {
        class Translate {
            MaterialData to GpuMaterial
        }
        class GpuBits {
            the adapter's own bit table
            its private bits: twins, zfill,
            far side, opaque guard
        }
        class GpuMaterial {
            bits + the named numbers
        }
        class FlagsWgsl {
            generated from GpuBits
        }
    }
    DescribeWowMaterial --> MaterialData : fills, in general terms
    Translate ..> MaterialData : reads what it is handed
    Translate --> GpuMaterial : fills
    GpuMaterial --> GpuBits
    FlagsWgsl ..> GpuBits : generated from
```

In plain words:

- **`MaterialData`** is the record section 3b of the interface design already names. M3 gives it
  its first real fields, all in general terms. A glTF model can fill every one of them; none of
  them says WMO, M2, MOMT or MOBA.
- **The WoW loaders describe.** Reading an M2 or WMO batch, they turn the file's facts into a
  `MaterialData` (the table above). This is the only place WoW words live.
- **The Bevy adapter translates.** It turns a `MaterialData` into its own GPU material and bits,
  adds its private bits (the fade and depth-prime twins, the far-side copy, the Metal guard), and
  generates its shader names from its own bit table, so its Rust and its shaders cannot drift.
  Shaders write `sb::has(m.surface.x, sb::UNLIT)` instead of `model_flags.w > 0.5`.
- **One bit table for both of the adapter's draw paths.** The upper 16 bits are the facts both use,
  so the static pass's per-vertex word (item number in the lower 16 bits) carries them unchanged.
- **Where it lives (built):** the records in `src/material.rs`; the WoW describe step in
  `benilla-world/src/wow_material.rs` (one function, both draw paths take its result); the Bevy
  adapter's bit table in `benilla-assets/src/surface_bits.rs`, which generates the shader module
  `benilla::surface_bits` at start-up (the shader test checks the generated text too).
- **The model path (built):** `model_render::model_material` takes the record, the fade-twin
  choice and the animation loops. The adapter's translator (`WowModelExt::surface_of` and
  `lanes_of` in `benilla-assets/src/materials.rs`) turns the record plus its private choices
  (`ModelDraw`: fade twin, twin cutout, depth-prime twin, Metal opaque guard, bound normal map)
  into named uniforms: `surface` (the bits, the fog colour, the second layer, the coplanar
  layer), `distance_fade`, `uv_offset`, `color_tint`, `emission`, and the animation rows. The
  eight value-coded `Vec4` lanes are gone. The material cache keys on every record field.
- **The bloom is a choice, not a number.** The renderer tunes each glow class's bloom per quality
  tier (a lit window blooms more than an ordinary glow), so the record says which class
  (`emission_bloom`: `Standard` or `Window`) and the adapter keeps the gains. (Built 2026-12-14;
  the approved draft had said "a number".)
- **The test for every field:** anything that decides how much light *reaches* a surface must
  come from geometry (shadows, occlusion, GI), never from a field. A field may only describe the
  surface itself: its colour, where it glows, whether it is unlit.
- **`INDOORS` is the one temporary fact,** and it fails that test on purpose. It is not a material property but today's indoor gate.
  It is named and marked so that rows 9, 17, 22 and 30 delete it, not tuned.
- **Pixel-identical.** Every WoW fact maps to exactly one general setting, so WoW content draws
  with exactly today's maths. Tests check the mapping for every fact.

```mermaid
sequenceDiagram
    participant L as WoW loader (M2 / WMO batch)
    participant A as Bevy adapter
    participant S as Shaders
    Note over A,S: start-up: the adapter generates its shader names from its own bit table
    L->>L: describe the batch in general terms
    L->>A: a MaterialData (vertex_colors = BakedLight, emission_when = AtNight ...)
    A->>A: translate: its bits, its private twin bits, pipeline key
    A->>S: upload
    S->>S: has(flags, UNLIT), blend == ADDITIVE ...
```

### Where M3 sits in the packages

```mermaid
flowchart LR
    subgraph Content["Content loaders"]
        WL[WoW loaders<br/>M2 / WMO batches<br/>WoW words live only here]
        GL[glTF loader, later]
    end
    subgraph Controller["«package» Controller"]
        RF[Renderer feeder]
    end
    RIF{{"«interface» Renderer<br/>the rendering interface: names the calls"}}
    REC[["Record definitions (render-records)<br/>MaterialData, FrameLight, LightTable<br/>shapes only, no data"]]
    subgraph Visual["View, Visual half: rendering side"]
        AD[Bevy adapter<br/>translates the records;<br/>its own bit table, private bits,<br/>generated shader names]
        EN[Bevy's renderer]
    end
    WL -- "materials, in general terms" --> RF
    GL -. later .-> RF
    RF -- "calls, carrying records" --> RIF
    AD -- implements --> RIF
    AD -- "its own engine calls" --> EN
    WL -. uses .-> REC
    RF -. uses .-> REC
    RIF -. uses .-> REC
    AD -. uses .-> REC
```

In plain words:

- **Calls go one way:** loader → feeder → interface → adapter → engine. The adapter implements the
  interface, so a call on the interface lands in the adapter. Nothing on the rendering side calls
  back.
- **The record definitions are shared shapes, not data.** The loaders fill real `MaterialData`
  from them, the interface's calls carry them, the adapter translates them.
- **Not done** (ledger rows M3a to M3d): the interface has no material calls yet (they come with
  phase 4) and the feeder is not separate code yet, and the code that builds materials (`model_render`, `world_assets`, the portrait, spell
  effects, the debug inspector) mixes describing (loader work) with Bevy material building
  (adapter work) in the mixed crates. M3 separates the two inside that code: a describe step that
  fills `MaterialData`, and the adapter's translation. They move to their own folders in phase 3.

### What M3 does not change

- **The look.** Every WoW fact maps to one general setting with today's maths.
- **The indoor gates themselves.** `INDOORS` still drives the sky dimming, the rain gate and the
  parallax gate inside M3. **Step M3b**, right after it (agreed 2026-12-14), deletes the parallax
  gate (row 30: the real sun shadow already decides) and the rain gate (row 17: the rain shelter map
  decides alone), a visible change judged in game. Only the sky dimming (row 9) then reads
  `INDOORS`, until step C's real sky occlusion deletes it and the flag with it.
- **The `MeshTag` bits** (highlight, room fog, alpha, rig slot) are per-unit state the game writes
  every frame, not material facts. They move in phase 4b, with the Appearance fact.
- **Water and lava** (`LiquidExt.kind`, `.path`) keep their lanes until step W rebuilds the
  water's inputs. *(Decided below: in W.)*
- **Terrain** has a single lane (the tiling factor); it becomes a named field.

### How we check it

- **Pixel-identical**, the same way as M2: the M2 binary against the M3 binary at the same spot,
  fixed clock (noon and night), still camera, with repeated shots to measure the noise floor.
- **Tests:** every WoW fact maps to its general setting; the adapter's translation covers every
  `MaterialData` field; the shader test covers the generated names.
- **The usual checks:** clippy, fmt and the workspace tests at the 43-failure baseline.
- **Then we check it in game.**

### Decided: water waits for W

- **Water now or in W?** Water's `kind`/`path` lanes are value-coded the same way (`path.x > 1.5`
  means "indoor pool"). We could describe them in general terms in M3 too (around 40 places in the
  9,000-line water shader), or leave them for step W, which rebuilds the water's inputs anyway.
  **W** (approved with the design): doing it now means touching that shader twice.


## Step M4 (design draft 2026-12-14): one sun, one moon, real lights

M4 builds the first part of
[sun-and-visibility.md](../../../../docs/architecture/sun-and-visibility.md) (decisions 1 and 2,
sections 3 and 4) and closes leftovers rows 13, 15 and 33. **It is a visible change:** the sun
that lights the world starts to rise and set.

### What is wrong before M4

- **Three suns.** One lights the world, but never sets and always shines from the same compass
  point. One casts the shadows, held between 18° and 65° above the horizon. One is the disc drawn
  in the sky. They disagree all day.
- **The moon is a patch.** It is up only from 22:00 to 04:00, it shines from a fixed bearing, and
  its light is a hand-picked blue tint (`MOON_TINT`) added in gamma space with a soft wrap. A dial
  (`moonLight`) turns it on and off.
- **Night is made by dimming, not by the sun setting.** WoW's night colours shine from the
  never-setting sun, and a dial (`nightGain`, default 0.3) darkens them by 70 %.
- **The sun's light is fitted to the old recipe** (`sun_l = lin(amb + sun) - lin(amb)`), and
  carries "extra light the old sum added" (`extra_g`) and a night multiplier (`night_vis`).
- **The glow tier rides a borrowed lane** (`light_diffuse.w`, the old clamp marker, packed as
  "1 + tier").
- **A second, hidden moon** (`moon02`) is drawn every frame but is always black.

### Decided (2026-12-14)

1. **The path.** One fixed path, east to west, about 55° to the south at noon. No seasons yet: the
   date becomes an input later.
2. **Sunrise and sunset**, one pair of times for the whole world: where the game's own visible-sun
   table crosses the horizon, **about 06:10 and 20:30**. Per-zone light tables would make the sun
   jump at zone borders.
3. **The moon** takes the same path, half a turn behind (so it is always full), peaking about 45°.
   It is always on: no switch.
4. **Low in the sky, both dim and redden** by one air rule (below).
5. **Night before step H:** until H brings eye adaptation, the moon's brightness is **WoW's own
   night light colour from Light.dbc** (game data, not a number we pick). A new leftovers row
   records it; H replaces it with the real ratio (about 1 : 400,000 to the sun).
6. **`moon02` is deleted.**

### The design

This follows the approved split in
[renderer-interface.md](../../../../docs/architecture/renderer-interface.md): the **Model decides**
what is seen and builds the scene snapshot; the **renderer feeder** (Controller) triggers it,
translates it into records and delivers them through the rendering interface, with **no game decisions**; the
**adapter** translates the records into its engine.

```mermaid
classDiagram
    direction LR
    namespace Model {
        class World {
            server time
            the zone the camera is in
        }
        class Sky {
            sun : SkyBody
            moon : SkyBody
            at(server time) Sky
            air rule : light lost by height
        }
        class SkyPath {
            sunrise, sunset : game minutes
            peak : degrees above the south
            at(minute) direction
        }
        class SkyBody {
            direction : toward the body
            angular_size : degrees
            colour, strength : after the air
        }
        class ZoneLight {
            Light.dbc data of the zone
            sky colour by time
            noon : direct + sky colour
            midnight : direct + sky colour
            noon, midnight re-read after 1 yd
        }
        class SceneSnapshot {
            what is seen, in game terms
            sun, moon : SkyBody
            sky light colour
        }
    }
    namespace Controller {
        class RendererFeeder {
            triggers, receives the snapshot
            translates, no game decisions
        }
    }
    namespace Records {
        class FrameLight {
            sun : SkySource
            moon : SkySource
            sky : colour
            fog, room_fog, far_clip, night
            directional_shadow, shadow_distance
            glow_tier
        }
        class SkySource {
            direction
            kind : direction or point
            angular_size : degrees
            colour : linear
            strength
        }
    }
    class Renderer {
        <<interface>>
        the rendering interface
        built with Appearance
    }
    class BevyAdapter {
        translates the records
        packs the named rows
        shadow rig, shafts, dome glow
        discs : WoW's drawing until W1
    }
    Sky ..> World : reads the server time
    Sky ..> SkyPath : one path, moon half a turn behind
    Sky *-- SkyBody : sun, moon
    Sky ..> ZoneLight : reads noon and midnight
    SceneSnapshot ..> Sky : reads
    SceneSnapshot ..> ZoneLight : reads the sky colour
    RendererFeeder --> SceneSnapshot : triggers, receives
    RendererFeeder ..> FrameLight : fills from the snapshot
    RendererFeeder --> Renderer : submit_sky, submit_light
    FrameLight *-- SkySource : sun, moon
    BevyAdapter ..|> Renderer : implements
    BevyAdapter ..> FrameLight : reads, translates
```

In plain words:

- **`Sky` belongs to the Model's World.** It turns the server time into a sun and a moon, and it
  makes every decision about them: the path, the air rule, and which of the zone's colours each body
  takes. It knows nothing about shaders, shadow maps or the GPU.
- **`ZoneLight` is the zone's Light.dbc data,** already in the Model today (the WoW loaders fill
  it). The snapshot reads the sky colour of this moment. `Sky` reads the zone's light at **noon**
  (for the sun) and at **midnight** (for the moon): the direct colour and the sky colour of each.
  Those two readings are kept and read again only after the camera moves 1 yd, as the water's
  noon colours already are, so they cost almost nothing per frame. They use the same
  weather blend as the rest of the zone light, so a storm still darkens the sun.
- **The scene snapshot carries the sun and the moon** in the Model's own terms, beside everything
  else that is seen this frame.
- **The feeder only translates.** It triggers the snapshot, copies the sun and the moon into
  `SkySource` records (and the sky colour into `FrameLight`), and submits them through the rendering interface. It
  decides nothing.
- **`SkyPath` is the one path.** It rises in the east at sunrise and sets in the west at sunset.
  Its height follows a smooth curve, peaking at noon about 55° above the southern horizon (45° for
  the moon). The moon uses the same path, half a turn behind.
- **The air rule lives in `Sky`.** Light coming through more air loses more blue than red. The
  amount of air depends only on how high the body is (the standard air-mass formula), and
  each colour has its own loss (plain Beer–Lambert, using the textbook values for clean air). One
  rule dims and reddens the light the same way for the sun and the moon. Step W1 replaces it with
  per-zone haze.
- **How strong the sun is (decided 2026-12-14).** WoW's colours were made to be added together in
  gamma. `Sky` reads the sun's strength **once, at noon**, as the light it added to the zone's sky
  light there, and takes noon's small air loss back out: that is the sun above the air. Noon looks
  as it does today; the air rule alone makes every other time. The moon is read the same way at
  midnight. This is one reading of the data in the Model, not a correction in every pixel.
- **No jump at the horizon.** A body's light ends as its disc sinks: what reaches the ground is the
  share of the disc still above the horizon, so the light fades over the minutes the disc takes to
  set, by geometry, not by a chosen ramp.
- **The records carry sources, not recipes.** `FrameLight` gets `sun` and `moon` as `SkySource`
  records: direction, kind (direction now; a point stays possible for our own games), angular
  size (the real 0.53°, used for soft shadows from L3 on), linear colour and strength. The old
  `sun_color`, `sun_specular` and `sun_direction` go. The field the code calls `ambient` is
  renamed `sky`, as this diagram names it: the sky's own light stays WoW's colour by time of day
  until W1, made linear by the Model.
- **The drawn discs are not the light's size.** The angular size in the record is the light's: it
  makes shadows soft. The sun and moon *pictures* in the sky are WoW's art (a sprite with its
  glare, about 4.8° wide at noon), and M4 leaves their drawing as it is: size, swelling at the
  horizon, tint. Step W1 redraws the discs lit by the atmosphere.
- **The glow tier gets its own named field** in the packed rows, read through `scene::glow_tier()`.
  The borrowed `light_diffuse.w` lane goes (row 15).

### One frame, in order

```mermaid
sequenceDiagram
    box Game side
        participant C as «package» Controller (renderer feeder)
        participant M as «package» Model
    end
    participant R as «interface» Renderer (the rendering interface)
    participant A as Bevy adapter
    Note over C,A: frame N
    C->>M: 1. build this frame's scene snapshot
    M->>M: 2. Sky: server time to sun + moon<br/>(path, air rule, zone's noon + midnight light)
    M-->>C: 3. snapshot, incl. sun, moon, sky colour (game terms)
    C->>C: 4. translate: SkyBody to SkySource, fill FrameLight
    C->>R: 5. submit(FrameDescription with FrameLight)
    R->>A: 6. passes the call on
    A->>A: 7. pack the named rows (sun, moon, sky)<br/>aim the shadow rig at the body above the horizon<br/>place the discs (WoW's drawing), shafts, dome glow
    Note over A: every shader asks scene.wgsl, nothing on this side reads the Model
```

### Decided in the reviews

**Where the sun's colour comes from** (approved with the design). WoW's daylight colour table
already changes through the day: at dawn and dusk it is warmer and darker. Keeping it *and* adding
the air rule would redden dusk twice. So the sun's colour **above the air** comes from the zone's
table at **noon**, with noon's small air loss taken back out; from there the air rule alone makes
dawn and dusk. The zone still sets its character (a green-tinted Duskwood stays green-tinted), but
the time of day is physical. The moon does the same with the zone's **midnight** night colour
(decision 5).

**M4b's plan** (decided 2026-12-14: "Thats all good"; the discs: "Do the least amount of work
that gets the same result"):
1. The sun's strength is read once at noon as the light it added there (above, "How strong the sun
   is"); the moon's at midnight. Noon looks as it does today.
2. Nights take WoW's own night sky light again once `nightGain` goes: much brighter than today's
   nights, about as bright as 1.12's, until step H brings eye adaptation. No dimming constant.
3. The drawn discs keep WoW's drawing until W1; the record's real size is the light's.
4. `modernSun` / `modernSky` stay for now; `modernSun` scales the moon too (one law for both).
   Step H decides whether they go.

### Where M4 sits in the packages

```mermaid
flowchart LR
    subgraph Model["«package» Model"]
        subgraph World["World"]
            T[(Server time)]
            ZL[(ZoneLight<br/>Light.dbc data;<br/>noon + midnight readings)]
            SKY[Sky<br/>sun + moon,<br/>path, air rule]
            T --> SKY
            ZL --> SKY
        end
        SCENE[Scene snapshot<br/>sun, moon, sky colour<br/>in game terms]
        SKY -- read --> SCENE
        ZL -- read --> SCENE
    end
    subgraph Controller["«package» Controller"]
        FEED[Renderer feeder<br/>triggers the snapshot;<br/>translates, no game decisions]
    end
    IFACE{{"«interface» Renderer<br/>the rendering interface"}}
    subgraph View["«package» View, Visual half"]
        subgraph Adapter["Bevy adapter"]
            P[Pack<br/>named rows]
            SC[scene.wgsl questions<br/>sun, moon, sky, glow_tier,<br/>which body the shadow holds,<br/>light this surface]
            LAW[light_hook<br/>ONE law: sun + moon direct,<br/>sky, point lights]
            SH[Every surface shader<br/>terrain, models, static scenery:<br/>asks 'light this surface']
            WAT[Water, effects<br/>own law until W3 / H;<br/>ask for the one sun]
            RIG[Shadow rig<br/>aims at the body<br/>above the horizon]
            DISC[Shafts, dome glow;<br/>discs keep WoW's<br/>drawing until W1]
        end
    end
    FEED -- "1. build this frame's snapshot" --> SCENE
    SCENE -- "2. snapshot (read only)" --> FEED
    FEED -- "3. submit_sky, submit_light" --> IFACE
    Adapter -- implements --> IFACE
    P -- "writes the rows" --> SC
    SH -- ask --> SC
    WAT -- ask --> SC
    SC -- "calls with the scene's inputs" --> LAW
    P -- "sun, moon" --> RIG
    P -- "sun, moon" --> DISC
```

In plain words:

- **The Model never talks to the View.** Calls go one way: the feeder asks the Model for the
  snapshot, then delivers through the rendering interface. The renderer reads only what it is handed.
- **The shadow rig and the discs read the delivered record**, not the Model: the same sun the
  shaders get, in the same frame.
- **The shadow rig follows whichever body is above the horizon.** Sun and moon are half a turn
  apart, so at most one is up. The hand-over between them stays as a short ramp (a map swap
  needs it), but no longer decides by the clock.
- **Two new questions in `scene.wgsl` (M4b).** *Which body the shadow holds*: the one shadow map
  holds the sun by day and the moon by night, and the shadow lookups need that body's direction.
  Today they read the "sun direction" row, which secretly carries the moon at night; once sun and
  moon have a slot each, they ask instead. *Light this surface*: the one place that hands a
  surface and the scene's sun, moon, sky and point lights to the one law in `light_hook`, so
  terrain, models and static scenery do not each wire the law up themselves.
- **Water and effects keep their own law** until W3 (water) and H (effects), but they ask for the
  same one sun and moon: the sun's glint reads the sun's record instead of the old `sun_specular`
  colour, so it follows the new dawn and dusk, and the moon's glint takes its colour from the
  moon's record. Wet surfaces, the water's floor and its shadows follow the body the shadow holds.
- **Not done** (ledger rows L1a to L3): the feeder now hands `FrameLight` to the adapter through
  the rendering interface (renderer-interface.md, sections 3d and 4b), but the packer, the shadow
  rig, the discs and the other readers of the delivered light still live in the mixed crates and
  read the adapter's `SceneLight` from there. The feeder's code is today's describe step in the mixed `benilla-world` crate, and
  there is no general scene snapshot yet: in M4 the snapshot's sky part is one small Model
  question (sun, moon, sky colour) that the describe step calls. Both move to their package
  folders in phase 3; the scene snapshot grows with each subsystem in phase 4.

### The light law after M4

For every surface, indoors and out, in linear units:

> light = sun direct + moon direct + sky light + the point lights

The sun and the moon each go through the **same** direct-light code (GGX, the existing one), each
with its own shadow term. Nothing multiplies the whole sum for night. Night is darker because the
sun is below the horizon and the moon is much dimmer.

### What M4 deletes

| Today | After M4 |
|---|---|
| `daynight::sun_direction` (never sets, fixed 225° bearing) | `Sky.sun` in the Model, delivered as `FrameLight.sun` |
| `daynight::celestial_sun_direction` (the disc's own sun) | the discs read `FrameLight.sun` |
| `shadow_core::shadow_sun_travel` (18°–65° clamp) | the shadow rig reads `FrameLight.sun`; low suns cast long shadows out to the shadow distance (the far map comes in L3b) |
| `daynight::moon_direction` (22:00–04:00, fixed bearing) | `Sky.moon` in the Model, delivered as `FrameLight.moon` |
| `moon02` (row 33) | deleted |
| `moonlight.rs`, `moonlight_hook.wgsl`, `MOON_TINT` (also the shafts' copy), `MOON_LIGHT_BASE`, `moonLight` | the moon as a `SkySource` in `FrameLight` |
| the settings block's moon row and its shadow-confidence lane | the moon's own slot in the frame rows |
| `nightGain` (the 70 % night dim) | gone: night comes from the sun setting |
| `moonShadowStrength` (a dial on the moon's shadow) | gone: the moon's shadow is as strong as its light |
| `sun_l` fitted to the old sum, `extra_g`, `night_vis` | one direct-light law for sun and moon |
| the three shadow terms (sun, "night sky", moonlight) | one visibility per body, sun and moon alike |
| the window night glow and hover highlight added as "extra light the old sum added" | the normal glow path (`light_hook::emitted`) |
| `sun_specular` (a second sun colour for water glints) | the sun's record |
| M4a's twilight fade and one direct slot | the air rule, the disc's share above the horizon, a slot for each body |
| `light_diffuse.w` carrying the glow tier | its own named field (row 15) |

**Not changed by M4:** the drawn sun and moon discs (size, swelling at the horizon, tint) stay
WoW's drawing until W1; the record's angular size is the light's, not the picture's.

### Two steps (decided 2026-12-14: "if this step is too big we can do it in two smaller steps")

Each commit: naga test, fmt, clippy, workspace tests at the 43 baseline. Each step: we check it
in game (dawn, noon, dusk, midnight; `WOW_CLOCK` fixes the time locally), with an FPS journal
against the step before.

**M4a: one `Sky`, the directions only.**
1. `Sky` in the Model, with the snapshot's sky part. The feeder delivers the sun and the moon as
   `SkySource` records (direction and angular size now; colour and strength in M4b), and every
   rendering reader moves to the record: the shading, the shadow rig, the discs, the shafts, the
   dome's dawn glow. The three suns, the moon's direction and the 18°–65° clamp go; `moon02` is
   deleted (row 33). The light *law* is untouched: today's colours, now arriving from the one
   moving sun (by night, from the moon: which body the colours shine from is `Sky`'s decision,
   not the shader's). *Visible:* the sun rises and sets, and the shadows and the shading follow
   the disc.
2. The glow tier's own named field (row 15). *Pixel-identical.*

**M4b: sun and moon as real lights (row 13).**
3. `Sky` gains the air rule and the colours as decided above (noon and midnight readings from
   `ZoneLight`); the feeder fills the records' colour and strength and nothing else; `scene.wgsl`
   gains its two questions; one law in the shaders; and everything in the "deletes" table that is
   not already gone. Adds the leftovers row for the moon's brightness until H. *Visible:* new
   dawn, dusk and night; nights brighter than today's (decision 2 above).

**Between M4a and M4b (history):** nights used the old recipe (WoW's night colours, dimmed by
`nightGain`), shining from the moon's direction instead of from a sun that never set. The moon's
own added light kept its 22:00–04:00 brightness ramp until M4b.

**M4a as built (2026-12-14, history), two temporary rules M4b replaced:**
- *A twilight fade on each body.* The sun sets in the west as the moon rises in the east. If the
  zone's direct colour jumped from one to the other at that moment, the light would flip across
  the sky. So `Sky` fades each body's colour to nothing at the horizon over the same 0–12° ramp
  the shadow hand-over uses: at dusk the sun fades out, then the moon fades in. M4b's air rule
  (light through more air dims) replaced this fade.
- *One direct-light slot.* M4a's shaders lit by one direct light. The packer filled it from
  whichever source carries more light (the sun by day, the moon by night); the fade means only
  one carries light at a time. The water body and the water preview read the same slot. M4b gave
  the shaders a slot each and one law for both.
- *The glow tier* now has its own field (row 17, `scene::glow_tier()`), and the moon02 sprite, its
  material and its draw-order rung are gone.
- *Old camera captures* (`capture/scenarios.rs`: the volumetric-fog sun view and two moon views)
  were aimed at the 1.12 sky and need re-aiming before they are used again.

## The rules

- **We start with the architecture** (renderer-interface.md, seventh revision): new work reaches the
  engine only through the rendering interface, into an adapter; if either is missing, it is built
  first. The diagrams are the architecture: a step is done only when the code matches every box and
  arrow. The "Not done" notes above, each a row of the ledger (docs/architecture/ledger.md), record
  how M1 to M4 fell short of that; those steps count as not done (restructure-plan.md, phase 3).

- No Bevy, no wgpu: this crate's `Cargo.toml` lists no dependencies.
- Records only: no behaviour and no translation. Each adapter translates the records into its own
  engine; the rendering interface (its own crate, `renderer`) names the calls, and each adapter
  implements it, so an adapter depends on this crate and on the interface. Enforced by
  `crates/tools/build-check`.
- Every record is `#[repr(C)]` with fixed-size fields; a C or C++ renderer reads the same bytes.
- A change to these records, or to the scene modules' questions, updates this file in the same
  commit.
- Shaders never index a light row or name a scene binding: they ask `benilla::scene` (and the
  model shader `benilla::model_regions`). `materials.rs`' `every_receiver_reads_the_one_scene_layout`
  test enforces it.

# render-records: the renderer interface's records

This crate holds the **records**: what the game hands a renderer, as plain data. It depends on
nothing, so Bevy's renderer today, a wgpu renderer or a C++ renderer later can all read it. The
**interface** (the door) passes calls carrying these records to an **adapter**, which translates
them into its own engine; the adapter never sees the interface. The door itself is built with its
first caller (the Appearance step). The whole design is in
[docs/architecture/renderer-interface.md](../../../../docs/architecture/renderer-interface.md); this
file shows what is built so far.

## Step M1: the frame's light

Each frame, the game **describes** its light as two records. An adapter then **packs** them into
whatever its GPU wants. Today the only adapter is Bevy's, and it packs them into the same rows the
shaders have always read, so nothing on screen changes.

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

### Honest about today

- The colours are still Light.dbc's gamma values, already dimmed at night. Step M4 makes the sun
  and moon physical lights in linear units, and adds the moon to FrameLight.
- `room_fog` is the fog of the room the camera stands in: a camera-position switch on the
  atmosphere (LEFTOVERS row 21) that goes in step W1.
- The water's colour rows are not frame light. They are packed beside these rows, unchanged,
  until step W moves water's inputs.
- The table still has the hidden admission cap (LEFTOVERS row 26). Light binning removes it in
  the small step right after M.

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
        to_sun() sun_travel() sun_on() night() glow_marker()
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
        RIF{{"«interface» Renderer<br/>the door, not built yet;<br/>records: FrameLight, LightTable"}}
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
    RIF -- passes calls to --> PACK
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
- **The records cross the door.** `FrameLight` and `LightTable` (M1) are what crosses into the
  View. The adapter translates them: it packs them into GPU rows; `scene_layout.wgsl` is the only shader file that knows
  those rows; every shader asks `scene.wgsl`.

Honest about today (the gradual cleanup closes each of these):

- **The door is not built yet.** Until the Appearance step builds it, the describe step hands the
  records straight to the adapter's packer.
- **The snapshot and the feeder are not separate code yet.** `lighting::global_light`'s describe
  step (in the mixed `benilla-world` crate) reads the game state directly and fills `FrameLight`
  and `LightTable`. Moving that reading into the Model's scene snapshot, and the hand-over into the
  renderer feeder, is part of the Model–View cleanup.
- **Not every row comes through the records yet.** The frame settings block (`MonkeyFrame`), the
  rain shelter grid and the per-model regions (bone palettes, rig tables, mat-anim rows) are still
  packed straight from game state. They join the records later: the moon and sky in M4, the model
  data when models move behind the interface.
- **The files live in mixed crates.** `scene_inputs.rs` and the shaders are in `benilla-assets`,
  the packer in `benilla-world`; they move to `view/visual/` when those crates are split.

## Step M3 (design approved 2026-12-14): general material records

### The rule M3 follows

Three pieces sit on the rendering boundary (fifth revision of
`docs/architecture/renderer-interface.md`):

- **The records** (this crate): plain data with names, no behaviour, no engine.
- **The interface** (the door, its own crate): passes each call on and later retrieves the
  results. It translates nothing. It is built with its first caller, the Appearance step.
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
    namespace Records_benilla_render {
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
    RIF{{"«interface» Renderer<br/>the door: passes calls on"}}
    REC[["Record definitions (render-records)<br/>MaterialData, FrameLight, LightTable<br/>shapes only, no data"]]
    subgraph Visual["View, Visual half: rendering side"]
        AD[Bevy adapter<br/>translates the records;<br/>its own bit table, private bits,<br/>generated shader names]
        EN[Bevy's renderer]
    end
    WL -- "materials, in general terms" --> RF
    GL -. later .-> RF
    RF -- "calls, carrying records" --> RIF
    RIF -- "passes calls to" --> AD
    AD -- "its own engine calls" --> EN
    WL -. uses .-> REC
    RF -. uses .-> REC
    RIF -. uses .-> REC
    AD -. uses .-> REC
```

In plain words:

- **Calls go one way:** loader → feeder → interface → adapter → engine. Nothing on the rendering
  side calls back.
- **The record definitions are shared shapes, not data.** The loaders fill real `MaterialData`
  from them, the interface passes them, the adapter translates them.
- **Honest about today:** the door and the feeder are not built yet (they come with the Appearance
  step), and the code that builds materials (`model_render`, `world_assets`, the portrait, spell
  effects, the debug inspector) mixes describing (loader work) with Bevy material building
  (adapter work) in the mixed crates. M3 separates the two inside that code: a describe step that
  fills `MaterialData`, and the adapter's translation. They move to their own folders when the
  mixed crates split.

### What M3 does not change

- **The look.** Every WoW fact maps to one general setting with today's maths.
- **The indoor gates themselves.** `INDOORS` still drives the sky dimming, the rain gate and the
  parallax gate inside M3. **Step M3b**, right after it (agreed 2026-12-14), deletes the parallax
  gate (row 30: the real sun shadow already decides) and the rain gate (row 17: the rain shelter map
  decides alone), a visible change judged in game. Only the sky dimming (row 9) then reads
  `INDOORS`, until step C's real sky occlusion deletes it and the flag with it.
- **The `MeshTag` bits** (highlight, room fog, alpha, rig slot) are per-unit state the game writes
  every frame, not material facts. They move with the Appearance step.
- **Water and lava** (`LiquidExt.kind`, `.path`) keep their lanes until step W rebuilds the
  water's inputs. *(Decided below: in W.)*
- **Terrain** has a single lane (the tiling factor); it becomes a named field.

### How we check it

- **Pixel-identical**, the same way as M2: the M2 binary against the M3 binary at the same spot,
  fixed clock (noon and night), still camera, with repeated shots to measure the noise floor.
- **Tests:** every WoW fact maps to its general setting; the adapter's translation covers every
  `MaterialData` field; the shader test covers the generated names.
- **The usual checks:** clippy, fmt and the workspace tests at the 43-failure baseline.
- **Then you check it in game.**

### Decided: water waits for W

- **Water now or in W?** Water's `kind`/`path` lanes are value-coded the same way (`path.x > 1.5`
  means "indoor pool"). We could describe them in general terms in M3 too (around 40 places in the
  9,000-line water shader), or leave them for step W, which rebuilds the water's inputs anyway.
  **W** (approved with the design): doing it now means touching that shader twice.


## The rules

- No Bevy, no wgpu: this crate's `Cargo.toml` lists no dependencies.
- Records only: no behaviour and no translation. Each adapter translates the records into its own
  engine; the interface (its own crate, later) only passes calls on. Adapters may depend on this
  crate, never on the interface.
- Every record is `#[repr(C)]` with fixed-size fields; a C or C++ renderer reads the same bytes.
- A change to these records, or to the scene modules' questions, updates this file in the same
  commit.
- Shaders never index a light row or name a scene binding: they ask `benilla::scene` (and the
  model shader `benilla::model_regions`). `materials.rs`' `every_receiver_reads_the_one_scene_layout`
  test enforces it.

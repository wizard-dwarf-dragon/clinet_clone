# benilla-render: the renderer interface's records

This crate holds what the game hands a renderer, as plain data. It depends on nothing, so Bevy's
renderer today, a wgpu renderer or a C++ renderer later can all read it. The whole design is in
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
        RIF{{"«interface» Renderer<br/>records: FrameLight, LightTable"}}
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
    RIF -- implemented by --> PACK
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
- **The records are the door.** `FrameLight` and `LightTable` (M1) are what crosses into the View.
  The adapter packs them into GPU rows; `scene_layout.wgsl` is the only shader file that knows
  those rows; every shader asks `scene.wgsl`.

Honest about today (the gradual cleanup closes each of these):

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

## The rules

- No Bevy, no wgpu: this crate's `Cargo.toml` lists no dependencies.
- Every record is `#[repr(C)]` with fixed-size fields; a C or C++ renderer reads the same bytes.
- A change to these records, or to the scene modules' questions, updates this file in the same
  commit.
- Shaders never index a light row or name a scene binding: they ask `benilla::scene` (and the
  model shader `benilla::model_regions`). `materials.rs`' `every_receiver_reads_the_one_scene_layout`
  test enforces it.

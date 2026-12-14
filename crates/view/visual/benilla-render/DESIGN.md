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
- **Describe** belongs to the game; **pack** belongs to the Bevy adapter. Only the packer and the
  shaders know the GPU row layout.

### Honest about today

- The colours are still Light.dbc's gamma values, already dimmed at night. Step M4 makes the sun
  and moon physical lights in linear units, and adds the moon to FrameLight.
- `room_fog` is the fog of the room the camera stands in: a camera-position switch on the
  atmosphere (LEFTOVERS row 21) that goes in step W1.
- The water's colour rows are not frame light. They are packed beside these rows, unchanged,
  until step W moves water's inputs.
- The table still has the hidden admission cap (LEFTOVERS row 26). Light binning removes it in
  the small step right after M.

### The rules

- No Bevy, no wgpu: this crate's `Cargo.toml` lists no dependencies.
- Every record is `#[repr(C)]` with fixed-size fields; a C or C++ renderer reads the same bytes.
- A change to these records updates this file in the same commit.

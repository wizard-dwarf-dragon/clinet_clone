# Off-world light buffers

Code: [`off_world.rs`](off_world.rs). Updated in the same commit as the code.

An **off-world view** is a 3-D picture drawn outside the world frame: the character portraits,
the character body pane, the login/character-select scene ("glue scene") and the UI model
previews. Each one has its **own light buffer** (its own studio light), but some parts of that
buffer must be filled by the world, every frame, exactly as the world's own buffer is:

| Region | What it holds | Written by |
|---|---|---|
| `RigPalette` | the bone matrices that pose animated models | `rig_palette.rs` |
| `InstanceTint` | a colour over a whole model (an aura, the ghost) | `instance_tint.rs` |
| `MatAnim` | moving textures (water, lava, glowing runes) | `mat_anim_table.rs` |
| `SceneLaw` | normal maps, relief and the lighting law's gains | `lighting/global_light.rs` |

Each view **registers once**, naming the regions it takes. Every region upload reads the one
registry, so a view can no longer be missing from one of four hand-kept lists.

## Who takes what

| View | Key | RigPalette | InstanceTint | MatAnim | SceneLaw | Why not the rest |
|---|---|---|---|---|---|---|
| Portraits | `portrait` | yes | no | no | yes | a portrait is one untinted instant |
| Body pane | `pane` | yes | no | no | yes | same booth rules as portraits |
| Login / char-select scene | `glue_scene` | yes | yes | yes | yes | takes everything |
| UI model previews (8 slots) | `ui_models`, `ui_models_1..7` | yes | no | yes | yes | an empty tint region means "no tint" |

## Structure

```mermaid
classDiagram
    direction LR
    class OffWorldLightBuffers {
        <<resource>>
        register(key, buffer, regions)
        buffers(region) list of buffers
        generation() number
    }
    class OffWorldRegions {
        set of OffWorldRegion
    }
    class OffWorldRegion {
        <<enumeration>>
        RigPalette
        InstanceTint
        MatAnim
        SceneLaw
    }
    OffWorldLightBuffers "1" o-- "*" OffWorldRegions : one per view
    OffWorldRegions ..> OffWorldRegion

    class Portraits
    class GlueScene
    class UiModelPool
    Portraits ..> OffWorldLightBuffers : register portrait, pane
    GlueScene ..> OffWorldLightBuffers : register glue_scene
    UiModelPool ..> OffWorldLightBuffers : register ui_models slots

    class RigPaletteUpload
    class InstanceTintUpload
    class MatAnimUpload
    class SceneLawUpload
    RigPaletteUpload ..> OffWorldLightBuffers : reads buffers(RigPalette)
    InstanceTintUpload ..> OffWorldLightBuffers : reads buffers(InstanceTint)
    MatAnimUpload ..> OffWorldLightBuffers : reads buffers(MatAnim)
    SceneLawUpload ..> OffWorldLightBuffers : reads buffers(SceneLaw)
```

## One frame

```mermaid
sequenceDiagram
    participant View as A view (game side)
    participant Reg as OffWorldLightBuffers
    participant Up as Each region upload (render side)
    participant GPU as GPU buffers
    View->>Reg: register(key, buffer, regions) once
    Note over Reg: generation moves only on a real change<br/>(new key, other buffer, other regions)
    Up->>Reg: buffers(my region), generation
    alt data changed, or the generation moved
        Up->>GPU: write the region into the world buffer<br/>and every registered buffer that takes it
    else nothing changed
        Up-->>Up: skip
    end
```

The generation is what lets a view that joins late (or replaces its buffer) be filled at once.
Before the registry, three uploads counted the list's length instead, which missed a replaced
buffer, and the palette upload refilled a late joiner only when its table next changed.

## Where this goes next

This registry is the first piece of the renderer interface (see ARCHITECTURE DIRECTION in the
handover): a renderer is handed a list of **views**, each with its own light and the shared data
it takes. In M, a view becomes a renderer-side object and this registry becomes part of the frame
description the game hands the renderer.

# Corners darken the sky's light only (approved 2026-12-22)

**Replaced by [bounced light](bounced-light.md)**, which finds with rays how much of the sky each point sees.
Only step 1, the world's depth as the camera sees it, lives on.

## What is wrong

Where a wall meets the ground, less of the sky is in sight, so less of its light arrives. That is
ambient occlusion (AO). Ours is worked out after the picture is lit, and darkens the finished
picture. So it also dims the light of the sun, the moon and every fire, which already have their own
shadows. Beside a brazier at night it lies around the feet like a dark haze.

## The change

1. **The world's depth is drawn first, from the eye.** The adapter already keeps the whole world on
   the graphics card and draws it from the sun and the moon. It draws it once more from the camera:
   depth only, at half the picture's width and height.
2. **From that depth we work out how much of the sky each point sees**, before anything is lit. Each
   direction is either open or blocked, so two things in the same direction count once. There is no
   strength to set: what is blocked is what is taken away.
3. **The one lighting law uses it for the sky's light only.** The place for it is already in the
   law. Sun, moon and local lights are left to their own shadows.
4. **The old pass is deleted**, with its patches: the guard for bright pixels, the special case for
   leaves, and the "Indirect Light" level, a stand-in for bounced light which real GI replaces.

### Where it sits

```mermaid
flowchart LR
  subgraph Model["Model: what is true"]
    W["World<br/>unchanged"]
    S["Sky, lights<br/>unchanged"]
  end
  subgraph Controller["Controller"]
    F["Renderer feeder<br/>NEW: passes on the<br/>AO quality level"]
  end
  subgraph Visual["View, Visual"]
    IF["Rendering interface<br/>NEW: the quality level<br/>in the light record"]
    subgraph AD["Bevy adapter"]
      T["World table<br/>unchanged"]
      P["Picker<br/>NEW: also picks what<br/>the camera sees"]
      D["Eye depth pass<br/>NEW: depth only, half size"]
      V["Sky visibility pass<br/>NEW: how much of the sky<br/>each point sees"]
      T --> P --> D --> V
    end
    LAW["The one lighting law<br/>sky light x sky visibility<br/>sun, moon, fires: untouched"]
    OLD["Old AO pass<br/>DELETED"]
    V --> LAW
  end
  W --> F
  S --> F
  F --> IF
  AD -- implements --> IF
```

### One frame

```mermaid
sequenceDiagram
  participant F as Renderer feeder
  participant I as Rendering interface
  participant A as Bevy adapter
  participant L as Lighting law
  F->>I: camera, lights, quality level
  I->>A: the same
  A->>A: pick what the camera sees
  A->>A: draw its depth, half size
  A->>A: how much of the sky does each point see?
  L->>A: sky visibility at this point?
  A-->>L: 0 to 1
  L->>L: sun + moon + fires + sky x visibility
```

## What to know

- **GI needs the same two pieces**, the depth before lighting and the place in the law, so this work
  is kept when GI comes.
- **Rooms** keep their fixed share of the sky's light until GI. AO multiplies it.
- **At night beside a fire** AO nearly disappears, because little of the light there is the sky's. In
  the shade by day it looks much as it does now.
- **What it costs:** about 0.3 ms a frame more than the old pass in Stormwind (7.1 to 7.4 ms at
  1600 x 900, camera still). It draws the visible world once more, but small and without colour.
- **What is not in the world table casts no AO**: cards that turn to face the camera, for one.

## How we check it

Tests: with only the sun, the moon or a fire, the lit colour is the same with and without AO; an open
plain sees the whole sky; a corner of two walls sees less. In game: the feet beside the Kharanos
brazier at night, and a shaded corner by day. Then the frame time, before and after.

## Where each part lives

| In the diagram | In the code |
|---|---|
| Renderer feeder, passes on the quality level | setting `ambientOcclusion`, `benilla-world/src/lighting/global_light.rs` (`AmbientOcclusion`) |
| Renderer feeder, the camera | `benilla-world/src/world_feed.rs` (`describe_view`), now with the picture's size in pixels, which half size is half of |
| Rendering interface, the quality level | `render-records/src/lib.rs` (`FrameLight.sky_visibility`), `world.rs` (`CameraView.picture`); no new call |
| Picker, what the camera sees | `bevy-adapter/src/picker.rs`, `picker.wgsl` (`eye`) |
| Eye depth pass | `near_map.rs` (`draw_eye`): the near map's own programs, from the camera |
| Sky visibility pass | `sky_visibility.rs`, `sky_visibility.wgsl` |
| The one lighting law | `scene.wgsl` (`sky_visibility`), into `light_hook.wgsl`'s `sky_vis` |
| Old AO pass | Deleted |

Things are looked for within 3 yards of a point, and taken to be a yard deep behind the side the
camera sees, since it cannot see their far side. Low looks at 32 places around each point, High at 64.
Tested against a long wall a yard high, where the answer is known: High comes within 0.045 of it, Low
within 0.075, of a sky that counts as 1.

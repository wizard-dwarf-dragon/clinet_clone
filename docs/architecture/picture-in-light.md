# The picture in real light (approved 2026-12-22)

Step H, first half. It serves goal 1 (one rule, in one place, instead of many copies) and goal 5.

## What is wrong

Our lighting is worked out in real light, where two equal lamps give twice the light of one. But each
surface then turns its result into screen brightness before storing it, and screen brightness does
not add up that way. Everything drawn on top (fog, smoke, flames, glass, water, haze) is mixed in the
wrong units, or has to turn the picture back into light and then into screen brightness again.

We traced every writer. The conversion is written out in seven shaders on the world's side, and
the water has another of its own, slightly different. The lamp haze, the exposure and the
bloom each undo it and redo it. The distance haze and the sun shafts add screen brightness instead of light.

## The change

1. **Everything that draws the world stores light.** No conversion at the end of a surface's shader.
2. **Everything that adds to the picture adds light to light**: fog, smoke, flames, water, haze, shafts,
   bloom. Their own conversions are deleted.
3. **One end step turns light into screen brightness, once:** exposure, tone curve, conversion. It is
   built in the Bevy adapter, and the old tone pass and the old exposure pass are deleted.
4. **Colours painted for the screen become light on the way in.** Textures already do. The fog's colour
   joins them: the Model hands it over as light, as it does the sky's (part of ledger row F10c).

### Where it sits

```mermaid
%%{init: {"flowchart": {"wrappingWidth": 400}}}%%
flowchart LR
  subgraph Model["Model: what is true"]
    S["Sky, lights<br/>CHANGED: the fog's colour<br/>is given as light too"]
  end
  subgraph Controller["Controller"]
    F["Renderer feeder<br/>NEW: passes on exposure<br/>and tone curve"]
  end
  subgraph Visual["View, Visual"]
    IF["Rendering interface<br/>NEW: exposure and tone curve<br/>in the light record"]
    W["What draws the world<br/>ground, buildings, models,<br/>water, sky, smoke, flames, spells<br/>CHANGED: stores light"]
    A["What adds to the picture<br/>haze, lamp haze, sun shafts, bloom<br/>CHANGED: light added to light"]
    subgraph AD["Bevy adapter"]
      M["Exposure meter<br/>MOVED here, same rule"]
      E["End step<br/>NEW: exposure, tone curve,<br/>light to screen brightness<br/>the only place"]
      M --> E
    end
    P["Portraits, character panes<br/>CHANGED: store light,<br/>use the same end step"]
    X["Screen effects<br/>colour grading, zone glow,<br/>sharpening, underwater view, mist<br/>unchanged"]
    OLD["Old tone pass, old exposure pass,<br/>the copied conversions<br/>DELETED"]
    W --> A
    A --> M
    A --> E
    P --> E
    E --> X
  end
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
  participant W as World shaders
  participant P as The picture
  participant X as Screen effects
  F->>I: light, fog, exposure, tone curve
  I->>A: the same
  Note over W,P: from here the picture holds light
  W->>P: solid world and sky
  P->>W: a copy, for what lies under the water
  W->>P: water, smoke, flames, spells
  W->>P: haze, lamp haze, sun shafts, bloom
  P->>A: how bright is it?
  A->>P: end step: exposure, tone curve, screen brightness
  Note over P,X: from here the picture holds screen brightness
  X->>P: colour grading, zone glow, sharpening
  X->>P: the game's windows and bars on top
```

## What will look different

- **Solid things in clear air: the same as today.** Their light was already right; only the detour goes.
  This is our main test.
- **Fog by day looks thicker over dark things.** A dark tree half lost in pale fog comes out lighter.
- **Smoke, glass, fading creatures and leaf edges** mix differently, mostly a little lighter.
- **Flames and spells get dimmer where many layers overlap.** This is the biggest risk. Three layers that
  today add up to white would come out as mid-grey. A real flame is far brighter than a white wall, so
  the remedy is to give flames a brightness of their own, as light.
- **Edges against something very bright**, such as a flame or the sun, may look more jagged.
- **Portraits** stop clipping to white.

We do not tune fog, haze or night balance here. That waits until after GI.

## What it costs

About the same frame time (measured at the end of this page): work leaves every surface shader and one
full-screen pass goes, while the water's copy of the picture needs a larger format.

## Not in this step

Colour grading, the zone glow, sharpening, the underwater view and the mist keep working on screen
brightness, after the end step. The underwater view and the mist still convert back and forth
inside themselves. They go with the water redesign and the rest of H.

The water still adds two things in screen brightness inside its own shader: the lift in its body and the
lamplight that pools on it. Its redesign, after the bounced light, replaces both.

## How we check it

1. **A small trial first:** a camp fire by night, a foggy noon and a spell, old beside new, before the rest
   is built. It settles the flames' brightness.
2. Solid things in clear air: old and new pictures equal, apart from rounding.
3. A search finds no conversion to screen brightness in any world shader.
4. Frame time at Kharanos, Stormwind and the Loch, before and after.

## Where each part lives

| In the diagram | In the code |
|---|---|
| Model, the fog's colour as light | `benilla-world/src/lighting/global_light.rs` (`build_light_data`), into `Fog.color` |
| Renderer feeder, exposure and tone curve | settings `autoExposure`, `autoExposureStrength`, `toneCurve`: `benilla-app/src/dynamic_interior.rs` (`picture_look`), `global_light.rs` (`PictureLook`) |
| Rendering interface, exposure and tone curve | `render-records/src/lib.rs` (`FrameLight.exposure`, `FrameLight.tone_curve`); no new call |
| Exposure meter | `bevy-adapter/src/end_step.rs`, `exposure_meter.wgsl` |
| End step | `bevy-adapter/src/end_step.rs`, `end_step.wgsl` (`light_to_screen`) |
| What draws the world | `terrain.wgsl`, `wow_model.wgsl`, `static_gx.wgsl`, `wdl.wgsl`, `liquid.wgsl`, `sky.wgsl`, `cloud.wgsl`, `celestial.wgsl`, `star.wgsl`, `wow_effect.wgsl` |
| What adds to the picture | `volumetric_fog.rs`, `volumetric_light.wgsl`, `froxel.wgsl`, `post/sun_shafts.wgsl`, `post/bloom.wgsl` |
| The copy under the water | `benilla-water/src/scene_color.rs`: the picture's own format, so the copy is exact |
| Portraits, character panes | the same end step, which every camera with the zone glow brings (`ffx_glow.rs`) |
| Old tone pass, old exposure pass, copied conversions | Deleted |

**Flames** keep their painted brightness, turned into light, with no number of their own: the trial
showed a camp fire about as strong as before, and a spell that shows its colours instead of white.

**The sun's shafts** had their strength set for screen brightness. The new numbers add as much light, on
a picture of middling brightness, as the old ones did: 4 for 9, 0.9 for 2 and 0.18 for 0.16. Their colour was
matched the same way: the sun's colour is leaned toward white as light, by 0.75 (0.55 for the shafts across the
sky), and toward the fog's by 0.17, because a colour turned into light is a deeper one.

**See-through edges in the character panes.** The interface draws these pictures over what is behind them.
A pixel a surface covers in part holds that share of its light, so the end step works out the brightness of
the whole surface first and takes the share after. A glow covers nothing and is shown as it is; where a glow
and an edge share a pixel, light up to white counts as the surface's. The world's picture is never see-through.

**Layers that multiply the picture**, such as a blob shadow, are worked out as painted and turned into
light where they leave the shader (`light_hook.wgsl`, `filter_light`).

**Frame time**, 1600x900, camera still, three runs each, before and after: Kharanos 9.13 and 9.11 ms, the
Loch 13.79 and 13.70, Stormwind 7.52 and 7.46. The same, within what runs differ by.

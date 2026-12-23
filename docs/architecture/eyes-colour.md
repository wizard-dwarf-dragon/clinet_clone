# Eyes used to the colour of lamplight (approved 2026-12-23)

It serves goal 5 (lighting that looks real), and goal 1: one rule in one place, not a paler colour painted
into each lamp.

## What is wrong

By candlelight everything near a candle looks red. The candle's own light is right: a real one is about that
orange. But in a real room eyes get used to it, and a pale wall looks pale again. Our picture does not do that.
In the inn at Thelsamar at night, red was 2.7 times as strong as green; without the candles' light it was 1.4.

## The change

1. **The Model's eyes know what colour of light they are used to.** It is the lamp and fire light that reaches
   the viewer. The sun, the moon and the sky count as white, so the more daylight there is, the less a lamp's
   colour counts, and a sunset stays red.
2. **They follow slowly**, most of the way in two and a half seconds. A spell's flash does not count.
3. **The end step takes part of that colour out of the picture**, before the tone curve. How much is one number,
   `EYES_TAKE`, chosen by looking: **0.3**. At 0.5 the corners no lamp reaches turn blue.

The lamps and fires keep their colours. Portraits and the login and character screens are lit by lights of
their own and are shown as they are.

### Where it sits

```mermaid
%%{init: {"flowchart": {"wrappingWidth": 380}}}%%
flowchart LR
  subgraph Model["Model: what is true"]
    SKY["Sky<br/>sun, moon, sky light<br/>unchanged"]
    PL["Lights in the world<br/>fires, candles, lamps<br/>keep their colours"]
    EYE["Eyes<br/>NEW: the colour they are used to,<br/>from the lamp and fire light<br/>that reaches the viewer;<br/>follows over a few seconds"]
    SKY -- "how much daylight or<br/>moonlight there is beside it" --> EYE
    PL -- "how much, what colour" --> EYE
  end
  subgraph Controller["Controller"]
    F["Renderer feeder<br/>NEW: passes that colour on"]
  end
  subgraph Visual["View, Visual"]
    IF["Rendering interface<br/>NEW: the colour the eyes are used to,<br/>in the light record"]
    W["Everything that draws the world<br/>unchanged"]
    subgraph AD["Bevy adapter"]
      E["End step<br/>exposure,<br/>NEW: takes part of that colour out,<br/>tone curve, screen brightness"]
    end
    W -- "picture, as light" --> E
  end
  EYE --> F --> IF
  AD -- implements --> IF
```

### One frame

```mermaid
sequenceDiagram
  participant M as Eyes (Model)
  participant F as Renderer feeder
  participant I as Rendering interface
  participant A as Bevy adapter, end step
  M->>M: which lamps and fires reach the viewer?<br/>how strong are they beside the sky's light?
  M->>M: move slowly toward that colour
  M->>F: the colour the eyes are used to
  F->>I: light record, with that colour
  I->>A: the same
  A->>A: exposure, take part of that colour out,<br/>tone curve, screen brightness
  Note over M,A: outdoors by day: no colour, nothing changes
```

## What to know

- **Moonlit and unlit places look a little bluer** from inside a lamp-lit room, as they do to real eyes.
- **By day, right beside a lamp**, the change is there but very small.
- A lamp behind a wall counts as if the wall were not there. Step C (light bounced off the surroundings) can
  tell the difference; this is looked at again then.

## Where each part lives

| In the diagram | In the code |
|---|---|
| Eyes | `benilla-world/src/lighting/eyes.rs` (`Eyes`, `update_eyes`) |
| Sky, lights in the world | `sky.rs` (`Sky`), `global_light.rs` (`WorldPointLight`); unchanged |
| Renderer feeder | `global_light.rs` (`build_light_data`) |
| Rendering interface | `render-records/src/lib.rs` (`FrameLight.eyes_used_to`); no new call |
| End step | `bevy-adapter/src/end_step.rs` (`eyes_take`, `EYES_TAKE`), `end_step.wgsl` |

## Measured

Red over green in the whole picture, before and after: the inn at night 2.69 and 2.01, by day 2.03 and 1.47;
outside its door beside the fires at night 1.43 and 1.29, at noon 1.11 and 1.09.

Frame time, 1600x900, camera still, two runs each, before and after: in the inn 6.88, 6.97 and 6.90, 6.97 ms;
outside its door 9.33, 9.43 and 9.38, 9.43. The same, within what runs differ by.

# Fires as bright and as warm as they look (approved 2026-12-21)

## What is wrong

Beside a flame at night, a character's shadow from the moon should almost vanish: a fire two yards
away is far brighter than the moon. In our picture the moon wins, for two reasons.

- **The colour.** Most fires in the game carry no light of their own, so we make one from the flame.
  We took the flame's most saturated moment, which is almost pure red. The flame as it is drawn sends
  over twice as much green.
- **The strength.** The moon's light is read from the game's midnight colours. Those were painted for
  eyes used to the dark: in Kharanos the moon comes out at 0.35, the noon sun at 0.85. The real moon
  is hundreds of thousands of times weaker than the sun. So the night's own light is shown as wide
  eyes see it, and the fires are not.

## The change

1. **A fire's light has the colour of its flame.** We add up what the flame sends over its life, as
   it is drawn: its texture, tinted, as large and as opaque as it is at each moment, in linear light.
   Green and purple fires keep their colour, a little paler. A light the artists made themselves keeps
   theirs.
2. **Eyes used to the dark see every light that way.** The Model's sky says how far the eyes are used
   to the dark: not at all in full sunlight, fully once the sun is down, following the sun's own light
   in between. Every local light is multiplied by what that gives: fires, lamps, lava, spells, indoors
   and out.

How much brighter a fully adapted eye sees them is one number, `NIGHT_EYES`. The true one would turn
all snow near a fire white, so it is chosen by looking, in game, and written down here: **3** (2026-12-21; 4 was
a bit bright beside the Kharanos braziers). Light bounced off the surroundings (step C) and HDR will
both change how bright a fire looks, so it is looked at again after each. By day it is 1 and nothing
changes. The moon and the night sky stay as they are.

### Where it sits

```mermaid
flowchart LR
  subgraph Model["Model: what is true"]
    MF["Game files<br/>flame: texture, tint, size"]
    FL["Fire light<br/>NEW: the colour of the<br/>whole flame, not its<br/>reddest moment"]
    SKY["Sky<br/>sun, moon, sky light<br/>NEW: how far the eyes<br/>are used to the dark"]
    PL[Lights in the world<br/>fires, lamps, lava, spells]
  end
  subgraph Controller["Controller: delivers"]
    FEED["Renderer feeder<br/>NEW: each local light times<br/>what the eyes give it"]
  end
  subgraph View["View, Visual half"]
    IF{{"«interface» Renderer<br/>submit_light, unchanged"}}
    AD[Bevy adapter<br/>unchanged]
    LAW["The one lighting law<br/>unchanged"]
  end
  MF --> FL
  FL --> PL
  PL --> FEED
  SKY --> FEED
  FEED --> IF
  AD -- implements --> IF
  LAW -- reads the lights --> AD
```

### One frame

```mermaid
sequenceDiagram
  participant S as Sky (Model)
  participant F as Renderer feeder
  participant I as Rendering interface
  participant L as Lighting law
  S->>S: where are the sun and the moon?<br/>how much sunlight is left?
  S->>F: sun, moon, sky light,<br/>how far the eyes are used to the dark
  F->>F: each local light:<br/>its colour, its flicker,<br/>times what the eyes give it
  F->>I: submit_light(sun, moon, sky, local lights)
  I->>L: the same lights for surfaces,<br/>water, fog and particles
```

## What to know

- **Rooms get brighter at night too**, by lamps and fires alike. By day they stay as they are.
- **The flames themselves** are drawn as before. Only the light they send changes.
- **No new setting.** The fire brightness setting stays, on top of this.
- **No cost worth measuring:** one multiplication a light, on the processor. The flame's colour is
  worked out once, when its model loads.

## How we check it

Tests: the brazier's colour against the flame summed by hand; a green and a purple fire keep their hue;
the factor is 1 at noon, `NIGHT_EYES` at midnight, and never jumps. In game, at night beside the fire
in Kharanos and in a lamp-lit room; then the number is settled.

## The haze in lamplight (approved 2026-12-21)

Beside the hearth of the Thunderbrew Distillery the dark logs look olive green, though every light
there is orange. The haze does it. It adds the lamps' light to the finished screen colours, each of
red, green and blue on its own curve that stops at full. A strong orange light fills red at once, then
green catches up, and the haze turns yellow-green. Bright stone hides it; dark logs show it. The
stronger the fire, the greener the haze, so stronger fires at night brought it out.

**The change:** the haze takes a lamp's colour the way every surface does, and adds it as light. The
one brightness curve at the end of the frame then handles haze and surfaces together. The haze's own
curve is deleted, and with it the strength tuned to that curve: the light is now the lamp's real
intensity times the air's real thickness. An orange fire gives orange haze, however strong it is.

```mermaid
flowchart LR
  L[Local lights<br/>from the interface, unchanged] --> LAW["The one lighting law<br/>a lamp's colour as light"]
  LAW --> SURF[Surfaces<br/>unchanged]
  LAW --> HAZE["Haze<br/>NEW: asks the law for the colour,<br/>adds light to light<br/>its own curve is gone"]
  SURF --> PIC[Picture, as light]
  HAZE --> PIC
  PIC --> TONE[The one brightness curve<br/>unchanged] --> SCREEN[Screen]
```

All of it sits in the View, Visual half. How thick the haze looks will change with it, so that is
judged in game too. Test: the haze of an orange lamp has the lamp's hue at any strength.

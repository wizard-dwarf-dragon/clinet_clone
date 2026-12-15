# Our goals, and why we build this client

Status: **Draft, 2026-12-15, waiting for review.** This file comes before every other design document:
when a plan, a step or an inherited document disagrees with it, this file wins. Every diagram is
Mermaid (GitHub draws it). No Rust in this file on purpose.

## In one paragraph

We are crafting a **well-engineered piece of software**, above everything else. What we build has to
**come with us** to new projects; first of all the rendering engine. Our own engine will be written in
C++ later. To build it toward something real, we first put this client, in the Rust and Bevy we
already have, behind **interfaces**. Each interface is more than a contract between two pieces of
code: it is the **specification** that our own engine is built to. This World of Warcraft 1.12 client
is the proving ground: a large, real, demanding program that the specification has to serve
completely. We are building a new engine by building an old game. Many good engines were made this
way: Unreal came out of building *Unreal*, id Tech out of *Doom* and *Quake*, Source out of
*Half-Life 2*, and Frostbite out of *Battlefield*.

## The goals, in order

Each goal is **never more important than the one above it**. It can be just as important.

1. **Well-engineered software.** This is the primary goal. The software is efficient, clean,
   maintainable and extendable, and right in its structure, not only in how it looks. It is not
   over-engineered either: every piece exists because a real need asks for it.
2. **Our work comes with us.** What we build moves to new projects, the rendering engine first of all.
3. **The interfaces are our specifications.** The rendering interface, built now against the Rust and
   Bevy we have, becomes the complete, tested specification that our own C++ engine is built toward.
4. **This client is the proving ground.** It is the real thing we build against. Passing it proves the
   specification and the engine. The game's own parts stay in the client's layer and never leak into
   an interface.
5. **Realistic modern lighting.** "Path of Exile or better": real occlusion, real bounced light, one
   lighting system for every surface, nothing baked, ready for ray tracing. It is the demanding work
   that proves the engine.
6. **Moddable throughout.** General meshes and materials (room for glTF), mod folders over the game's
   files, and a safe mod API, checked at every design step.
7. **Our own games later**, built on what we carry forward and on what we learned building this one.

```mermaid
flowchart LR
    C["This client<br/>(the proving ground)"] -->|its real needs shape| I["The interfaces<br/>(our specifications)"]
    B["Today's implementations<br/>(Bevy, FrameXML, kira)"] -->|prove the specification is complete| I
    I -->|guides the building of| E["Our own engine<br/>(C++, later)"]
    E --> N["New projects<br/>and our own games"]
    I --> N
```

In plain words: the client's real needs decide what each interface must offer. Today's implementations
show that the client can run entirely through the interfaces, which proves the specification is
complete. Our own engine is then built to the specification. The specification and the engine are what
we carry to new projects.

## The interfaces are our specifications

An ordinary interface records an agreement between two pieces of code that already exist. Ours also
describe software that **does not exist yet**: our own engine will be written from them by people
reading them, not by reading the Bevy adapter. So each interface carries:

- **What each call means and does**: its behaviour, not only its name and its records.
- **Why it is there**: the real need of the client that asks for it. This is what keeps our engine
  focused. An engine built with no interface to serve easily becomes nothing more than a layer over
  Vulkan.
- **How to prove it is met**: the contract tests. Today they check the Bevy adapter. Later the same
  tests are the conformance suite our own engine must pass.
- **Nothing only one engine understands.** A record that makes sense only because Bevy works a certain
  way is a fault in the specification, because our engine would inherit it.

Going around an interface is therefore never a small shortcut. The game may still look right, but the
specification loses a requirement, and our engine never learns that it needed it.

## The order: the framework now, our engine later

Our engine will be written in C++. We do not start there: a C++ engine with no specification to build
toward would be the cart before the horse. We first lay the framework in the Rust we already have:

1. Build the rendering interface and the Bevy adapter behind it.
2. Move the client's rendering through the interface, one subsystem at a time. Each subsystem adds its
   part of the specification and its contract tests.
3. When the whole client runs through the interface, the specification is complete and proven. Our
   C++ engine is built toward it, as a second adapter, and passes the same contract tests.

We do not test the specification against another engine until we have it: there is no ready-made
test engine, and no in-between engine between Bevy and our own.

## The same pattern for everything we touch

Rendering comes first, because most of our work is there. Then the **UI** follows the same pattern:
its interface (the UI's view state, read only, and the commands it sends) is the specification a new,
modern UI is built toward, while FrameXML is today's implementation. **Audio**, the **mod API**, and
the rest of the Model and Controller follow the same way.

The rule: **when our work reaches an area, that area goes behind its interface first, and the work is
then done through it.** New work never goes around an interface. Old code that we have not touched yet
waits for its turn.

## Keeping the specifications general

A specification written for one client can take that client's shape without anyone noticing. Three
rules guard against it:

- **The game's words stay in the client's layer.** M2, WMO, ADT, the zone lights and the 1.12 habits
  are translated into general terms before they reach an interface.
- **A second customer, once the specification exists.** `world-viewer` (the engine with no game
  attached) can use the same interfaces with no WoW gameplay; if it works, the specification is
  general. A small glTF scene can do the same later. Like any test of the specification, this waits
  until we have it.
- **No speculative generality.** Something a future game might need is added when a real customer
  needs it, not before.

## How this project relates to upstream

This client started as a fork of [benilla](https://github.com/samwhosung/benilla) and its OctoWoW
forks. **We are a different project with different goals.** Upstream's rule is that the 1.12.1
reference client is the specification, and that a change is accepted only if it makes the client more
like 1.12.1. That rule does not apply here: **this is a place to get creative.** Upstream's plans, processes and gates do not apply either
unless we adopt them ourselves; the inherited documents are archived in [docs/upstream](../upstream/)
as background only.

1.12 still matters in one way: **compatibility**. To play on OctoWoW, the client must speak the
server's protocol, read the game's data files, and offer the API that addons expect. Matching 1.12
there is a requirement of the proving ground. It is never a rule for how the client looks or how it is
built.

## Revision history

- 2026-12-15: first draft, from our conversation of 2026-12-15 about the goals. Same day: the
  order of goals 5 to 7 confirmed; no ready-made test engine and no in-between Rust/wgpu engine.

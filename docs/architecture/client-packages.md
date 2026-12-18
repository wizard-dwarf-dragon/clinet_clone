# Client packages, the View, and the folder layout (design)

Status: **Accepted, 2026-12-14; second revision (names, section 3b) accepted; third revision (2026-12-15)
waiting for review.** Our goals come first: [goals.md](goals.md). Builds on the accepted
[renderer interface design](renderer-interface.md), which covers the Visual half of the View in
detail. Every diagram is Mermaid (GitHub draws it). No Rust in this file on purpose.

## In one paragraph

The client is three packages, plus shared support code (content loaders, tools and the launcher)
that belongs to none of them. The **Model** holds every ground truth and the rules that change it,
and decides each frame **what is seen and what is heard**. The **Controller** does the work and
delivers what the Model decides. The **View** has two halves, **Visual** and **Audio**, and each is
reached only through its own interface, with an adapter behind it for each engine (the Adapter
pattern): each adapter implements the interface and translates the records it is handed into its
own engine. The two halves
mirror each other: the Model builds a *scene snapshot* for Visual and a *sound snapshot* for Audio,
both in its own terms; a thin Controller *feeder* for each translates the snapshot into handles and
delivers it, ending each frame with **one update record** (FrameDescription for Visual, AudioFrame
for Audio). The code's folders are named after these packages, so the design can be seen in the
file tree.

## 1. The packages

```mermaid
flowchart TB
    subgraph Controller["«package» Controller — does the work, no ground truth"]
        INPUT[Input]
        NET[Network<br/>secrets sealed here]
        CAM[Camera control]
        STREAM[World streaming]
        UIRUN[UI script runner]
        RFEED[Renderer feeder]
        AFEED[Audio feeder]
    end
    subgraph Model["«package» Model — every ground truth and its rules"]
        WORLD[(World + physics)]
        CAMS[(Camera)]
        UIS[(UI state)]
        SCENE[Scene snapshot<br/>what is seen]
        SOUND[Sound snapshot<br/>what is heard]
    end
    subgraph View["«package» View"]
        subgraph Visual["Visual"]
            RIF{{"«interface» Renderer"}}
            RAD[Renderer adapters<br/>Bevy today, our own C++ engine later]
        end
        subgraph Audio["Audio"]
            AIF{{"«interface» Audio"}}
            AAD[Audio adapters<br/>kira mixer today]
        end
    end
    Content[(Content loaders)]
    INPUT --> Model
    NET --> WORLD
    CAM --> CAMS
    UIRUN --> UIS
    STREAM --> Content
    Content -- collision shapes --> WORLD
    Content -- meshes, textures, materials --> RFEED
    Content -- sound files --> AFEED
    RFEED -- asks --> SCENE
    SCENE -- snapshot --> RFEED
    AFEED -- asks --> SOUND
    SOUND -- snapshot --> AFEED
    RFEED --> RIF
    AFEED --> AIF
    RAD -- implements --> RIF
    AAD -- implements --> AIF
```

**Plain English.**
- **Model** decides; **Controller** delivers; **View** presents. Nothing in the View changes the
  Model; each interface returns results the Controller reads (FrameResults for Visual,
  AudioResults for Audio).
- **Visual and Audio are separate halves of the View,** each behind its own interface. A visual
  engine and an audio engine can be swapped independently.
- **Content loaders** are shared: they give the World its collision shapes, the renderer feeder its
  meshes and textures, and the audio feeder its sound files.

## 2. Audio

### What the Model decides
The **sound snapshot** is the Model's answer to "what is heard this frame?", in its own terms
(game ids and sound asset names, no handles):

- **Voices:** every sound that lasts, can move, can be stopped, or must report when it ends: music,
  zone ambience, weather, water, loops on objects (a forge, a fire), channelled spells, a unit's
  cry or speech, NPC lines (a new line cuts off the last), the race intro narration, and **every
  sound an addon starts** (`PlaySound` and `PlaySoundFile` return a handle that `StopSound` can stop
  with a fade, and the addon is told when it finishes). Each voice is named by its **owner** (the
  game id) and a **slot** (which of the owner's voices: "speech", "cast", "addon sound 7"), so one
  unit can own several. The snapshot lists voices that are new, changed (moved, louder, quieter)
  or gone, exactly as the scene snapshot reports objects. A voice on a moving unit follows it,
  because the snapshot sends its new position.
- **Cues:** short, fixed-place, fire-and-forget sounds the rules decided on this frame: a footstep,
  a UI click, a loot pickup. A cue cannot be stopped and does not report finishing; anything that
  needs either is a voice. A cue may carry a small **delay** inside the frame, so a footstep lands
  on the animation's footfall rather than on the frame boundary.
- **The listener:** where the ears are (from the Model's camera).
- **The environment:** the reverb of the place (zone, interior, cave) and whether the listener is
  underwater, each with a **transition time**, so walking indoors or diving blends instead of
  switching.
- **The mix:** the volume of each **bus** (master, music, ambience, effects, UI, voice), mute, and
  mute-in-background, from the player's settings (UI state in the Model).

The rules that decide these (which footstep fits the ground, when an NPC greets, which music plays
in a zone and when it crossfades, whether an addon's sound is a duplicate to refuse) are **game
rules**, so they are Model rules.

### The interface

Like the renderer interface, the Audio interface has calls for things that **last** (sounds,
streams, voices: created once, then only changes sent) and **one update record per frame**,
the **AudioFrame**, for everything that is cheap and set every frame. Submitting the record is the
frame's commit: the listener, the environment, the mix and the cues all change together.

```mermaid
classDiagram
    direction TB
    class Audio {
        <<interface>>
        create_sound(SoundData) SoundHandle
        create_stream(StreamFormat) StreamHandle
        feed_stream(StreamHandle, chunk)
        end_stream(StreamHandle)
        release_sound / release_stream
        start_voice(VoiceData) VoiceHandle
        update_voice(VoiceHandle, VoiceChange)
        stop_voice(VoiceHandle, fade time)
        submit(AudioFrame)
        results() AudioResults
    }
    class AudioFrame {
        frame : number
        listener : position, orientation
        environment : Environment
        mix : bus volumes, master, mute, background mute
        cues : list of CueData
    }
    class SoundData {
        the encoded file, copied
    }
    class VoiceData {
        owner : the game's id
        slot : which of the owner's voices
        source : SoundHandle or StreamHandle
        position, or on the listener
        volume, pitch, looping
        fade in time
        bus
    }
    class VoiceChange {
        changed : a bit mask
        position, volume, pitch
        ramp time
    }
    class CueData {
        sound : SoundHandle
        position, or on the listener
        volume, pitch, bus
        delay inside the frame
    }
    class Environment {
        reverb : the place's preset
        underwater
        transition time
    }
    class AudioResults {
        frame : which frame these came from
        status : ok, or device lost
        finished : voice handles with owner and slot
        timings, levels
    }
    Audio ..> AudioFrame : submit
    AudioFrame *-- Environment
    AudioFrame *-- CueData
    Audio ..> VoiceData : start_voice
    Audio ..> VoiceChange : update_voice
    Audio ..> AudioResults : results returns a copy
```

**Plain English.**
- **The same rules as the renderer interface:** handles with a generation stamp, typed release
  calls, data copied on the call, errors returned and never thrown, one calling thread, a
  C-compatible boundary, results kept by the adapter and returned as a copy. The same three
  pieces too: the **records** (plain data and the list of calls), the **interface** (it
  names the calls and translates nothing) and the **adapter** (it implements the interface and
  translates the records into its engine).
- **Voices** are started once, then only changes are sent, then stopped with a fade. Every start,
  change and stop carries a **fade or ramp time**, so nothing jumps between frames (a sudden step
  in volume is audible as a click) and music can crossfade.
- **The AudioFrame** carries what is set every frame: the listener, the environment with its
  transition time, the mix (the volume sliders), and this frame's cues.
- **Streams** (music and narration too long to hold whole, or a sound an addon fetches from the
  web) are fed in **chunks**: the Controller reads or downloads the data (downloading is network
  work, so it belongs to the Controller, never to the audio engine) and passes each chunk, copied,
  with `feed_stream`.
- **Finished voices are reported by handle,** with their owner and slot, so the Model knows exactly
  which sound ended (the addon is told; the next music track can start).
- **Audio has its own real-time thread.** The sound card needs samples every few milliseconds,
  whatever the frame rate. The interface is called once per frame; the engine keeps mixing on its
  own thread in between. That is the engine's business and invisible to the game side.
- **A lost audio device** is reported in AudioResults; recovery is to register everything again
  from the Model, as for Visual.

**The build check (audio).** The audio records crate, `audio-records`, depends
on neither Bevy nor kira; the **audio interface**, `audio`, is its own small crate on top of it. The
Model depends on neither. The audio feeder (Controller) uses the audio interface and the records; each
adapter **implements the audio interface**: it depends on the interface and the records, as for
the rendering interface.

### One frame, for Audio

```mermaid
sequenceDiagram
    participant C as «package» Controller
    participant M as «package» Model
    participant I as «interface» Audio
    participant A as Audio adapter
    C->>M: 1. build this frame's sound snapshot (audio feeder asks)
    M->>M: the sound rules decide what is heard (reads only)
    M-->>C: snapshot with voices new, changed and gone, cues, listener, environment, mix
    C->>I: 2. create_sound and feed_stream for new data
    C->>I: 3. start_voice, update_voice and stop_voice, each with its fade
    C->>I: 4. submit(AudioFrame)
    Note over I,A: 5. the plugged-in adapter IS the Audio interface: it implements it
    A->>A: 6. the adapter translates them for its mixer, which plays them continuously
    C->>I: 7. results()
    A-->>C: a copy of its latest AudioResults: finished voices by handle, the device status
    C->>M: 8. hand over what finished
```

### Where audio is today
- All of it lives in one folder, `benilla-app/src/sound` (39 files, about 15,600 lines). It uses
  the **kira** mixing library (our patched copy in `third_party/`) with our own output backend;
  Bevy's audio is not used. In effect it is already a small audio engine: the future kira adapter.
- **46 game files outside that folder** use it, through messages and queues
  (`LootPickupSound`, `NpcGreetingRequest` and `GlueSound` are messages; `MessageSounds` is a
  queue and `EmoteSounds` a catalogue). A second route comes from the UI engine: `benilla-ui`
  queues addon sound requests (`SoundRequest`). Under the design all of these become voices and
  cues decided by Model rules and listed in the sound snapshot; game code stops talking to the
  audio code directly.
- Inside the folder, two kinds of code are mixed:
  - **decisions** (which sound plays when, so Model rules): `footsteps`, `spell`, `combat`,
    `greeting`, `zone`, `weather`, `water`, `emote`, `mount`, `interior` (which place's music,
    ambience and reverb apply), `vocal` (the character's error lines), `cinematic` (the intro
    narration), and the choosing half of `kit` (which variation of a sound, duplicate and
    audibility rules, per-shot volume and pitch);
  - **playback** (how sound reaches the speakers, so the kira adapter): `mixer`, `reverb`,
    `limiter`, `meter`, `output/`, `emitter_pool`, and the playing half of `kit` (the channel
    pump). The measuring tools `probe` and `mix_tap` stay with the adapter.
  - `http_stream` (fetching a sound from a web address) is **network work**: it moves to the
    Controller, which feeds the stream in chunks.

## 3. The folder layout

Every crate lives in a folder named after its package, so the design is visible in the file tree.

```
crates/
  model/            the World, Camera and UI state, the snapshot rules
  controller/       input, network, camera control, streaming, UI script runner, feeders
  view/
    visual/         the render records, the Renderer interface, engines and their adapters
    audio/          the audio records, the Audio interface, engines and their adapters
  content/          loaders shared by Model and View: game file formats, later glTF
  tools/            developer tools that are not part of the client
  app/              the launcher and other programs that assemble the client
```

| Crate today | Package folder | Why |
|---|---|---|
| `mpq`, `blp`, `dbc`, `adt`, `wdt`, `wmo`, `m2`, `byte-reader`, `formats` | `content/` | File formats: read by both the Model (collision) and the View (meshes, textures, sounds) |
| `benilla-protocol` | **splits in two** | Its *game vocabulary* (unit ids, object fields, and the game facts carried in its messages) is the Model's own language and moves to a small crate in `model/`, `game-types`. The *wire* (opcodes, encoding and decoding, the session) stays in `controller/`. About 255 files use the crate today, mostly for the vocabulary; where exactly the line runs through its `messages` module is measured when the split is made. |
| `srp` | `controller/` | The login cryptography; used only by the protocol's session, which keeps the secrets sealed |
| `render-records` (created in M) | `view/visual/` | The renderer's records; the rendering interface gets its own small crate beside it, `renderer`, built first (phase 1 of restructure-plan.md) |
| `benilla-water` | `view/visual/`, **once untangled** | Water rendering and its wave simulation. Today it reads world state directly (terrain height, weather, whether the camera is indoors) from two mixed crates, so it moves with the mixed crates, after it takes that state from the scene snapshot instead |
| `depthgen`, `image-compare` | `tools/` | Map generation and image comparison for development |
| `launcher`, `buildstamp`, `world-viewer` | `app/` | The launcher, the build stamp, and the world viewer (the engine with no game attached) |
| `benilla-app`, `benilla-world`, `benilla-ui`, `benilla-assets`, `benilla-water` | **stay in `crates/` until split or untangled** | Each mixes packages today (see below) |

**The mixed crates.** `benilla-app` (691 files, about 436,000 lines), `benilla-world`,
`benilla-ui` (the FrameXML engine: UI state and the script runner together) and `benilla-assets`
(loaders and shaders together) mix packages. Each first sorts its own files into `model/`,
`controller/` and `view/` folders *inside* itself: a cheap step that makes the later split into
separate crates a matter of moving folders. They leave `crates/` as they are split, so whatever
still sits at the top of `crates/` is, by its position, work not yet done.

**What the move must update.** Moving crates is mechanical but touches more than the crate list.
Measured on 2026-12-14:
- the workspace's member list (by folder, for example `crates/content/*`, instead of one
  `crates/*` pattern);
- **35 paths between crates** in the crates' own `Cargo.toml` files; better: name each crate's
  path **once**, in the workspace's shared dependency list, so a later move changes one line;
- **27 shader includes** in `benilla-water` that reach into `benilla-assets` by relative path, and
  one shared test helper it borrows the same way;
- the shader test in `benilla-assets` that reads a `benilla-world` shader by relative path;
- **tests that find the repository root by climbing two folders** (`no_dynamic_bodies_wall`,
  `world_api_wall`, `cover_input_wall`, `no_site_coordinates`): nested crates sit one level deeper;
- the live shader reload in `benilla-assets/src/dev_shaders.rs`, which builds
  `crates/<name>/src/shaders` paths (it would fail quietly, at runtime);
- `scripts/check.sh` (it scopes by the first folder under `crates/`) and `scripts/genmap.sh` (it
  reads `crates/*/Cargo.toml`).

Unaffected: the automatic checks on GitHub (they name crates, not paths), `install.sh`, and the
build scripts. Git keeps each file's history across the move.

### 3b. Names

**Every crate and program is named after its element in our UML, with no prefix.** A name says
what the thing is in the diagrams; the folder says which package it belongs to. Names that would
clash with a package name (View, Visual, Audio, Model, Controller) or with an outside library the
client already uses are not allowed.

```mermaid
flowchart TB
    subgraph visual["view/visual/"]
        RR[render-records<br/>the records]
        RD[renderer<br/>«interface» Renderer, the rendering interface]
        BA[bevy-adapter<br/>BevyAdapter]
    end
    subgraph audio["view/audio/"]
        AR[audio-records<br/>the records]
        AD[audio<br/>«interface» Audio, the audio interface]
        KA[kira-adapter]
    end
    RD --> RR
    BA --> RD
    BA --> RR
    AD --> AR
    KA --> AD
    KA --> AR
```

| UML element | Crate | Folder | Today | When |
|---|---|---|---|---|
| The renderer's records | `render-records` | `view/visual/` | built (was `benilla-render`) | done |
| «interface» Renderer (the rendering interface) | `renderer` | `view/visual/` | built, with its first calls (the frame's light) | the rest call by call: restructure-plan.md |
| BevyAdapter | `bevy-adapter` | `view/visual/` | built, implements the light calls; the rest of Bevy's rendering is still inside the mixed crates | phases 2 to 4 of restructure-plan.md |
| The audio records / «interface» Audio | `audio-records` / `audio` | `view/audio/` | not built | Audio step |
| The kira adapter | `kira-adapter` | `view/audio/` | inside `benilla-app` | Audio step |
| Content loaders: one per file format | `mpq`, `blp`, `dbc`, `adt`, `wdt`, `wmo`, `m2` | `content/` | renamed (was `benilla-mpq` and the rest) | done |
| Content loaders: the shared byte readers | `byte-reader` | `content/` | renamed (was `benilla-bytes`; `bytes` is an outside library the client already uses) | done |
| Content loaders: the formats front, and its extract tool | `formats`, program `extract` | `content/` | renamed (was `benilla-formats`, `benilla-extract`) | done |
| Login cryptography (part of NetworkClient) | `srp` | `controller/` | renamed (was `benilla-srp`) | done |
| The game vocabulary / the wire | `game-types` / `protocol` | `model/` / `controller/` | `benilla-protocol` | the protocol split |
| The launcher: the client program players run | crate `launcher`, program `modernclient` | `app/` | renamed (was `benilla`, program `benilla`) | done |
| The build stamp | `buildstamp` | `app/` | renamed (was `benilla-buildstamp`) | done |
| The world viewer (the engine with no game) | `world-viewer`, program `world-viewer` | `app/` | renamed (was `benilla-worldview`) | done |
| Image comparison for visual tests | `image-compare` | `tools/` | renamed (was `benilla-visual`, which clashed with the Visual package) | done |
| Depth map generator | `depthgen` | `tools/` | renamed (was `benilla-depthgen`) | done |
| Mixed crates: `benilla-app`, `benilla-world`, `benilla-ui`, `benilla-assets`, `benilla-water` | named after their UML elements when they split | | | as they split |

The program is called after the project, `modernclient`, the only name that is not a UML element:
it is what a player runs. Renaming a program does not move a player's settings or saved data;
the rename step checks where those live and keeps them.

The rename step is mechanical, with no visual change: crate names, the program names, the scripts
that start them (`run.sh`, `install.sh`, `scripts/`), the README and the diagrams beside the code.

## 4. Order (proposed)

1. **From M on, new code goes in its package folder.** `benilla-render` (now `render-records`) was born in `view/visual/`.
2. **Move the clean crates** into `content/`, `controller/`, `view/visual/`, `tools/` and `app/`:
   a mechanical change with no behaviour change, done with M or just before it, updating everything
   listed under "What the move must update". `benilla-protocol` is split into its game vocabulary
   (`model/`) and its wire (`controller/`) in the same step or right after.
3. **Appearance** (fade, tint, highlight), the first Model–View cleanup: decided as "right after
   M", now phase 4b of restructure-plan.md.
4. **Audio**, as its own step after Appearance: the Audio interface, the kira adapter, the sound
   snapshot, and the 46 outside callers and the UI engine's sound queue moved to voices and cues.
5. **The mixed crates** are sorted and split gradually, area by area, alongside the lighting plan.

## 5. Modding check

- A mod adds sounds: a loader reads its file into SoundData; the interface does not care where it
  came from. **Yes.**
- A mod plays sounds: through commands (a UI script asks), decided by Model rules, never by calling
  the audio code. Its sounds are voices, so it can stop them and is told when they finish. **Yes.**
- A mod replaces music or ambience: data for the Model's sound rules. **Yes, later.**
- A mod finds its way around the code: the folders say which package each part belongs to.
  **Yes.**

## 6. Decisions (2026-12-14)

1. **Folder homes:** content loaders in `content/`; tools in `tools/`; the launcher and other
   programs in `app/`.
2. **The protocol splits:** its game vocabulary goes to `model/`, its wire and the login
   cryptography to `controller/`.
3. **Audio gets a per-frame update record,** the AudioFrame, as Visual has the FrameDescription.
4. **Names follow the UML,** with no prefix (section 3b).

## Revision history

### Third revision (2026-12-15): no in-between engine
- The `wgpu-engine-adapter` crate is gone from the plan: the engine after Bevy is our own C++
  engine, built to the rendering interface as its specification ([goals.md](goals.md)). Its crate
  is named in that engine's own design.

### Second revision (2026-12-14): names follow the UML
- Section 3b: every crate and program named after its UML element, with no prefix.
- The audio crates are `audio-records` and `audio`; the game vocabulary crate is `game-types`.

### First revision (2026-12-14): findings of an independent review
- The audio sequence diagram no longer uses semicolons (Mermaid reads them as line ends).
- `benilla-protocol` splits (vocabulary to `model/`, wire to `controller/`) instead of moving whole
  to `controller/`, which would have made the Model depend on the Controller.
- The Audio interface gained the per-frame **AudioFrame** (listener, environment, mix, cues: one
  commit per frame); addon sounds, NPC lines and channelled spells are **voices** (stoppable,
  report finishing); voices are named by owner **and slot** and reported finished **by handle**;
  **bus volumes**, master, mute and background mute; **fade and ramp times** on voices and a
  **transition time** on the environment; **streams fed in chunks**, with web downloads in the
  Controller; cues carry a **delay** inside the frame; the audio build check.
- `benilla-water` waits for the mixed crates (it reads world state directly).
- The folder move lists everything it must update (measured).
- Today's numbers corrected (39 files, 46 outside callers), the UI engine's sound queue added, and
  every sound file classified.
- Content loaders, tools and the launcher are named as shared support, not packages.

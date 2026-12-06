# Setting up benilla (Everwood graphics)

How to build this repository on Windows, macOS or Linux, point it at your game files, and add the
normal maps. No programming is needed: you copy a few commands and run them.

## 1. Install the tools (once)

- **Windows:** install [Rust](https://rustup.rs) by running `rustup-init.exe`. When it offers the
  Visual Studio build tools, accept: they are the C compiler benilla needs. Also install
  [Git](https://git-scm.com/download/win).
- **macOS:** in Terminal, run `xcode-select --install` (the C compiler and Git), then install
  [Rust](https://rustup.rs).
- **Linux:** install [Rust](https://rustup.rs), Git, a C compiler, pkg-config and the ALSA and udev
  development packages. On Debian or Ubuntu:
  `sudo apt install git build-essential pkg-config libasound2-dev libudev-dev`.

## 2. Get the code

```sh
git clone <this repository's address> benilla-octo
cd benilla-octo
```

## 3. Put the game files and maps side by side

You need an English **1.12.1** client (build 5875): its `WoW` folder, with `Data` (the `.MPQ`
files) inside. The normal maps come as a separate `NormalMaps` folder. Put the two next to each
other, anywhere you like:

```
any folder/
├── WoW/
│   └── Data/          ← the .MPQ files
└── NormalMaps/        ← the *_n.png and *_h.png files
```

`NormalMaps` inside `WoW/`, next to `Data`, works too. The game finds the maps from wherever it finds
the game files: you never type their location.

## 4. Build and start

```sh
cargo run --release -p benilla
```

The first build takes several minutes; later ones are quick. After that, the same command starts the
game, or start the built program directly: `target/release/benilla` (`benilla.exe` on Windows).

The first start writes `benilla-config/config.toml` with this project's settings (realm
`play.octowow.st` included). If the game cannot find your files, it asks you to pick the folder:
choose the `WoW` folder (or `WoW/Data`). The choice is remembered.

Other ways to point it at the files, if you prefer: put the `WoW` folder inside `benilla-octo/`, or
set `dataPath` in `benilla-config/config.toml` to the full path of the `Data` folder.

## 5. Optional: depth maps

Parallax (stones and grooves with real depth, in progress) uses a `DepthMaps` folder made from
the normal maps. To make it, run once (it takes a while, and only redoes changed maps after that):

```sh
cargo run --release -p benilla-depthgen
```

It finds `NormalMaps` the same way the game does and writes `DepthMaps` next to it.

## 6. Check that everything was found

On Linux and macOS the game writes `logs/latest.log` in the `benilla-octo` folder. On Windows, read
the same lines in the window the game was started from. Look for:

| Line | Meaning |
|---|---|
| `normal maps: 53805 indexed under …/NormalMaps` | Normal maps found. |
| `normal maps: no NormalMaps folder … feature idle` | Not found: the game runs without them. Check step 3. |
| `benilla needs a World of Warcraft 1.12.1 install and found none` | Game files not found: see step 4. |

## For advanced users

Environment variables override the search: `WOW_DATA` (the `Data` folder), `WOW_NORMALS` (the
`NormalMaps` folder), `WOW_HOST` (the server). `README.md` and `docs/CONTRIBUTING.md` have the rest.

# Setting up modernclient

How to build this repository on Linux or macOS, point it at your game files, and add the normal
maps. No programming is needed: an install script does the work.

Windows is not supported yet.

## 1. Put the game files and maps side by side

You need an English **1.12.1** client (build 5875): its `WoW` folder, with `Data` (the `.MPQ`
files) inside. The normal and depth maps come as separate `NormalMaps` and `DepthMaps` folders.
Put them inside the game folder, next to `Data`:

```
your WoW folder/
├── Data/              ← the .MPQ files
├── NormalMaps/        ← the *_n.png and *_h.png files
└── DepthMaps/         ← the *_d.png files
```

Next to the game folder (all three side by side) works too. The game finds the maps from wherever
it finds the game files: you never type their location.

## 2. Get the code and run the install script

In a terminal (on Linux, Git may need installing first: `sudo apt install git` on Ubuntu):

```sh
git clone https://github.com/wizard-dwarf-dragon/clinet_clone.git benilla-octo
cd benilla-octo
./install.sh
```

The script:

1. installs the build tools if they are missing (it may ask for your password),
2. installs Rust through rustup if it is missing, and the exact Rust version this repository
   builds with (also when your system already has an older Rust),
3. asks where your WoW folder is (drag the folder into the terminal and press Enter),
4. builds the game. The first build takes several minutes.

It is safe to run again: it skips whatever is already done. To update later: `git pull`, then
`./install.sh`.

## 3. Start the game

```sh
./target/release/benilla
```

The first start writes `benilla-config/config.toml`: the realm `play.octowow.st`, and the
graphics settings that suit your graphics card (change them any time under Options).

## 4. Check that everything was found

The game writes `logs/latest.log` in the `benilla-octo` folder. Look for:

| Line | Meaning |
|---|---|
| `normal maps: 53805 indexed under …/NormalMaps` | Normal maps found. |
| `normal maps: no NormalMaps folder … feature idle` | Not found: the game runs without them. Check step 1. |
| `depth maps: 53805 indexed under …/DepthMaps (format …)` | Depth maps found (used for terrain height blending, and parallax). |
| `depth maps: no DepthMaps folder … idle` | Not found: the game runs without them. Put `DepthMaps` beside `NormalMaps`. |
| `benilla needs a World of Warcraft 1.12.1 install and found none` | Game files not found: run `./install.sh` again and give the folder. |

## Without the script

- **Tools:** [Rust](https://rustup.rs), a C compiler and pkg-config. On Linux also the ALSA and udev
  development packages (Debian/Ubuntu: `sudo apt install build-essential pkg-config libasound2-dev
  libudev-dev`); on macOS `xcode-select --install`.
- **Game files:** put (or link) your game folder inside `benilla-octo/` as `WoW`, or set
  `dataPath` in `benilla-config/config.toml` to the full path of its `Data` folder, or let the game
  ask for the folder on its first start.
- **Build and start in one step:** `cargo run --release -p benilla`.

## For advanced users

Environment variables override the search: `WOW_DATA` (the `Data` folder), `WOW_NORMALS` (the
`NormalMaps` folder), `WOW_DEPTHMAPS` (the `DepthMaps` folder), `WOW_HOST` (the server).

`DepthMaps` is built from `NormalMaps` by a developer tool, `cargo run --release -p benilla-depthgen`,
which writes it next to `NormalMaps`. Players get it ready-made; the tool is for tuning the maps.

[`README.md`](README.md) has the rest. Developer instructions inherited from upstream (the test
probes, running unattended) are in [`docs/upstream/CONTRIBUTING.md`](docs/upstream/CONTRIBUTING.md).

# Running benilla on another Linux machine

A checklist for building this repo on a fresh Linux machine, pointing it at the OctoWoW game files,
and checking that everything (including normal maps) is found.

## 1. Copy three things to the other machine

**The code.** On this machine, make a single-file copy of the repo:

```bash
cd /home/claudedev/benilla-octo
git bundle create ~/benilla.bundle --all
```

Copy `benilla.bundle` over, then on the other machine:

```bash
git clone benilla.bundle benilla-octo
```

**The OctoWoW game files:** the `WoW` folder with `Data` (the `.MPQ` files) inside it.

**The normal maps:** the `NormalMaps` folder. Only the `*_n.png` files are needed (2.9 GB);
the `*_h.png` files are not used yet.

Lay them out like this, so the game finds the normal maps on its own:

```
somewhere/
├── WoW/
│   └── Data/        ← the .MPQ files
└── NormalMaps/
```

(`NormalMaps` inside `WoW/`, next to `Data`, works too.)

## 2. Build and run

```bash
sudo apt install build-essential pkg-config libasound2-dev libudev-dev
curl https://sh.rustup.rs -sSf | sh       # Rust, if not installed already
cd benilla-octo
cargo build --release -p benilla          # several minutes the first time
./runwow                                  # the built game itself
```

The first run writes `benilla-config/config.toml` with the project's settings (graphics,
normal maps at 1.5, realm `play.octowow.st`).

**Point it at the game files**, either way:

- If a folder picker appears, choose `somewhere/WoW` (or `somewhere/WoW/Data`). It is remembered.
- Otherwise, edit `benilla-config/config.toml`: uncomment `dataPath` and set it to the full
  path of the `Data` folder, then run it again:

  ```toml
  dataPath = "/full/path/to/somewhere/WoW/Data"
  ```

Other ways that also work: put the `WoW` folder inside `benilla-octo/`, or set
`WOW_DATA=/path/to/Data` (and `WOW_NORMALS=/path/to/NormalMaps` for the maps).

## 3. Check the log

Open `logs/latest.log` and look for:

| Line | Meaning |
|---|---|
| `normal maps: 53805 indexed under …/somewhere/NormalMaps` | Normal maps found next to the game files. ✅ |
| `normal maps: no NormalMaps folder … feature idle` | Not found: the game runs without the relief effect. Note your folder layout. |
| `benilla needs a World of Warcraft 1.12.1 install and found none` | Game files not found: set `dataPath` (step 2). |

Also note whether the folder picker appeared.

If anything goes wrong, bring back `logs/latest.log` and `logs/errors.log` from the other machine.

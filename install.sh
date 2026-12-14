#!/usr/bin/env bash
# Set up benilla on Linux or macOS: the build tools, Rust, the link to your WoW folder, and the
# build itself. Run it from the repository folder with `./install.sh`. It is safe to run again:
# every step that is already done is skipped. Updating later is `git pull`, then this again.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"

say() { printf '\n\033[1m==> %s\033[0m\n' "$*"; }
fail() { printf '\n\033[1;31mSetup stopped:\033[0m %s\n' "$*" >&2; exit 1; }

# Root runs the package manager directly; anyone else goes through sudo, which asks for the password.
as_root() {
    if [ "$(id -u)" -eq 0 ]; then "$@"; else sudo "$@"; fi
}

# 1. The tools the build needs: a C compiler (the game's Lua is built from source), pkg-config,
#    and the sound (ALSA) and device (udev) libraries the game links against.
install_build_tools() {
    case "$(uname -s)" in
    Darwin)
        if ! xcode-select -p >/dev/null 2>&1; then
            say "Installing Apple's command line tools (a window will open)"
            xcode-select --install || true
            fail "finish the command line tools install in the window that opened, then run ./install.sh again."
        fi
        ;;
    Linux)
        if command -v cc >/dev/null && command -v pkg-config >/dev/null &&
            pkg-config --exists alsa libudev && command -v curl >/dev/null; then
            return
        fi
        say "Installing the build tools (your password may be asked for)"
        if command -v apt-get >/dev/null; then
            as_root apt-get update
            as_root apt-get install -y build-essential pkg-config libasound2-dev libudev-dev curl git
        elif command -v dnf >/dev/null; then
            as_root dnf install -y gcc gcc-c++ make pkgconf-pkg-config alsa-lib-devel systemd-devel curl git
        elif command -v pacman >/dev/null; then
            as_root pacman -S --needed --noconfirm base-devel pkgconf alsa-lib systemd-libs curl git
        elif command -v zypper >/dev/null; then
            as_root zypper install -y gcc gcc-c++ make pkg-config alsa-devel libudev-devel curl git
        else
            fail "this Linux has none of apt, dnf, pacman or zypper. Install a C compiler, pkg-config
and the ALSA and udev development packages with your package manager, then run ./install.sh again."
        fi
        ;;
    *) fail "this script is for Linux and macOS." ;;
    esac
}

# 2. Rust, through rustup. The repository names the exact version it builds with
#    (rust-toolchain.toml), and only rustup reads that: it fetches the version on the first build.
#    A Rust from the system's packages is often older, so rustup goes in beside it and comes first.
install_rust() {
    local bin="${CARGO_HOME:-$HOME/.cargo}/bin"
    export PATH="$bin:$PATH"
    if command -v rustup >/dev/null; then
        return
    fi
    say "Installing Rust (rustup)"
    if command -v cargo >/dev/null; then
        echo "Found $(cargo --version) from the system. benilla builds with the version named in"
        echo "rust-toolchain.toml, which rustup provides; it is installed beside the system's."
        echo "rustup will warn (even with an 'error:' line) that Rust is already installed: expected."
    fi
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
    command -v rustup >/dev/null || fail "Rust did not install; see the messages above."
}

# The version rust-toolchain.toml names, installed now rather than left to the first build (some
# rustup releases do not fetch it on their own). Quick when it is already there.
install_toolchain() {
    local channel
    channel="$(sed -n 's/^channel *= *"\(.*\)"/\1/p' rust-toolchain.toml)"
    [ -n "$channel" ] || fail "rust-toolchain.toml names no channel."
    rustup toolchain install "$channel" --profile minimal --component clippy --component rustfmt
}

# True when a folder holds the game's .MPQ archives (any case).
has_mpq() {
    [ -d "$1" ] && find "$1" -maxdepth 1 -iname '*.mpq' -print -quit | grep -q .
}

# 3. Your WoW folder, linked into the repository as `WoW`: the game looks there first, and finds
#    the NormalMaps and DepthMaps folders beside it or inside it. Skipped when the game already has
#    one here; without an answer, the game asks for the folder on its first start instead.
link_game_files() {
    if has_mpq WoW/Data || has_mpq Data; then
        return
    fi
    if [ ! -t 0 ]; then
        return
    fi
    say "Where is your World of Warcraft 1.12.1 folder?"
    echo "The folder that holds Data (the .MPQ files). You can drag it into this window."
    echo "Press Enter to skip: the game will ask for it when it starts."
    local dir
    read -r -p "> " dir
    dir="${dir%/}"
    dir="${dir#\'}"
    dir="${dir%\'}"
    dir="${dir/#\~/$HOME}"
    [ -n "$dir" ] || return 0
    if has_mpq "$dir" && [ "$(basename "$dir")" = Data ]; then
        dir="$(dirname "$dir")"
    fi
    has_mpq "$dir/Data" || fail "no Data folder with .MPQ files in '$dir'. Run ./install.sh again with the right folder."
    dir="$(cd "$dir" && pwd)"
    if [ -e WoW ] || [ -L WoW ]; then
        [ -L WoW ] || fail "there is already a WoW folder in the repository that holds no game files; move it away first."
        rm WoW
    fi
    ln -s "$dir" WoW
    echo "Linked: WoW -> $dir"
    local maps
    for maps in NormalMaps DepthMaps; do
        if [ -d "$dir/$maps" ] || [ -d "$dir/../$maps" ]; then
            echo "$maps: found."
        else
            echo "$maps: not found. Put the $maps folder next to Data (or next to $dir)"
            echo "for the extra surface detail; the game runs without it."
        fi
    done
}

install_build_tools
install_rust
install_toolchain
link_game_files

say "Building the game (several minutes the first time)"
cargo build --release -p launcher

say "Done. Start the game with:"
echo "    ./target/release/modernclient"

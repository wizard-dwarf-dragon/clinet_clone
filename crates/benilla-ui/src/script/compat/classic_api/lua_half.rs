//! The part of ClassicAPI's surface written in Lua, over what the Rust modules beside this one
//! install: names that are arithmetic, formatting or a reshaping of an answer the VM already has.
//!
//! One file per topic under `lua/`, run in [`CHUNKS`] order after every Rust `install` of this
//! directory, so a file may read any `C_*` table at load. Nothing from FrameXML exists yet when
//! they run: a file reaches a FrameXML global only inside a function body.
//!
//! The files are written in the grammar the client's own FrameXML is (`arg`-free: varargs are
//! read with `...` and `select`, which the VM has), and each defines its names unconditionally.

use mlua::Lua;

/// `(chunk name, source)`, in load order. A later file may use an earlier file's names at load.
const CHUNKS: &[(&str, &str)] = &[];

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    for (name, source) in CHUNKS {
        lua.load(*source).set_name(*name).exec()?;
    }
    Ok(())
}

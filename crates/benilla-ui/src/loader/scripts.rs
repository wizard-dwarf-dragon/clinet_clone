use mlua::{Function, ObjectLike, Table, Value};

use crate::framexml::{self, Element};

use super::{children_named, Loader};

impl Loader<'_> {
    /// `<Scripts>` (`0x769ef0`): `SetScript` for each handler. Returns the `OnLoad`, which the
    /// caller fires bottom-up.
    pub(super) fn apply_scripts(
        &mut self,
        el: &Element,
        wrapper: &Table,
        dbg: &str,
    ) -> Option<Function> {
        let mut onload = None;
        // Whether an `OnLoad` here is an intrinsic part: the caller then fires all three parts.
        let mut intrinsic_onload = false;
        // A handler's chunk name is `"<GetName()>:<Handler>"` off the wrapper, `<unnamed>` for a
        // nameless frame (`0x7025fd`-`0x70263c`), never the loader's `dbg`.
        for scripts in children_named(el, "Scripts") {
            let owner = wrapper
                .call_method::<Option<String>>("GetName", ())
                .ok()
                .flatten()
                .unwrap_or_else(|| "<unnamed>".to_string());
            for handler in &scripts.children {
                let name = handler.tag.clone();
                // An empty body clears the handler to nil, but a whitespace one is an empty
                // function: `SetScript` (`0x7025c0`) tests only NULL and the first byte
                // (`0x7025f8`), and nothing trims the body (`0x6f29d0`). The stock blanks
                // (`BuffFrame.xml:101`) are whitespace, so their `GetScript` answers a function.
                let cleared = handler.body.is_empty()
                    && handler.attr("function").is_none()
                    && handler.attr("method").is_none();
                let func = if cleared {
                    None
                } else {
                    match self.compile_handler(handler, wrapper, &name, &owner, dbg) {
                        Some(f) => Some(f),
                        None => continue,
                    }
                };
                // `inherit="prepend"` runs this handler and then the one the frame already has
                // (a template's); `"append"` runs it after. Not 1.12: its handlers only replace.
                let func = match (func, handler.attr("inherit")) {
                    (Some(func), Some(order)) => {
                        Some(self.chain_inherited(wrapper, &name, func, order, dbg))
                    }
                    (func, _) => func,
                };
                // A handler of an intrinsic frame type is a part of the script that stays under
                // whatever handler the frame is given, not that handler.
                let intrinsic = handler.attr(framexml::INTRINSIC_ORDER);
                let set = match (intrinsic, &func) {
                    (Some(order), Some(func)) => crate::script::object::bind_intrinsic_script(
                        self.lua,
                        wrapper,
                        &name,
                        order.eq_ignore_ascii_case("postcall"),
                        func.clone(),
                    ),
                    (Some(_), None) => continue,
                    (None, _) => {
                        wrapper.call_method::<()>("SetScript", (name.clone(), func.clone()))
                    }
                };
                if let Err(e) = set {
                    self.warn_once(
                        &format!("script:{name}"),
                        format!("{dbg}: SetScript(\"{name}\") unsupported in v1: {e}"),
                    );
                    continue;
                }
                // After each `SetScript` the XML walker enables the handler's input kind
                // (`0x769ef0` → `0x76af00`): these five arm the mouse (`OnDragStop` and
                // `OnReceiveDrag` do not), `OnMouseWheel` the wheel (kind 3). The Lua `SetScript`
                // never does (`0x7748d0`).
                const MOUSE_KIND: [&str; 5] = [
                    "OnEnter",
                    "OnLeave",
                    "OnMouseDown",
                    "OnMouseUp",
                    "OnDragStart",
                ];
                if MOUSE_KIND.iter().any(|k| name.eq_ignore_ascii_case(k)) {
                    self.call(wrapper, "EnableMouse", true, dbg);
                }
                if name.eq_ignore_ascii_case("OnMouseWheel") {
                    self.call(wrapper, "EnableMouseWheel", true, dbg);
                }
                // The key handlers, the same rule (`OnChar` kind 0, `OnKeyDown`/`OnKeyUp` kind 1);
                // here any of them sets the one flag both key walks read.
                const KEY_KIND: [&str; 3] = ["OnChar", "OnKeyDown", "OnKeyUp"];
                if KEY_KIND.iter().any(|k| name.eq_ignore_ascii_case(k)) {
                    self.call(wrapper, "EnableKeyboard", true, dbg);
                }
                if name.eq_ignore_ascii_case("OnLoad") {
                    if intrinsic.is_some() {
                        intrinsic_onload = true;
                    } else {
                        // A cleared `OnLoad` also unsets a template's, or the caller would fire it.
                        onload = func;
                    }
                }
            }
        }
        if intrinsic_onload {
            // The engine's slot holds the function that runs the parts in order, the handler
            // above among them.
            return crate::script::object::engine_script(self.lua, wrapper, "OnLoad");
        }
        onload
    }

    /// One handler from two: `func` and the handler `wrapper` has for `name` now, `func` first
    /// for `prepend` and last for anything else. With no earlier handler it is `func` alone.
    fn chain_inherited(
        &mut self,
        wrapper: &Table,
        name: &str,
        func: Function,
        order: &str,
        dbg: &str,
    ) -> Function {
        let earlier = match wrapper.call_method::<Value>("GetScript", name) {
            Ok(Value::Function(f)) => f,
            _ => return func,
        };
        let (first, second) = if order.eq_ignore_ascii_case("prepend") {
            (func.clone(), earlier)
        } else {
            (earlier, func.clone())
        };
        let chained = self
            .lua
            .load(
                "local first, second = ... return function(...) first(...) return second(...) end",
            )
            .set_name("=inherit")
            .call::<Function>((first, second));
        match chained {
            Ok(f) => f,
            Err(e) => {
                self.report
                    .errors
                    .push(format!("{dbg}: <{name} inherit=\"{order}\">: {e}"));
                func
            }
        }
    }

    /// Compile a handler body, or resolve its `function=` global or its `method=` field: neither
    /// is 1.12, whose loader reads no attribute of a handler. A `method=` handler calls the field
    /// of that name on the object when the script runs, so a mixin applied or a field replaced
    /// after the load is the one that runs. A 1.12 body takes no arguments and reads its frame from `this`; the
    /// `self` parameter is not 1.12 either (our `assets/ui` bodies use it) and falls back to `this`
    /// for a hook that calls a captured handler bare. The prologue shares the body's first line,
    /// so line numbers match the reference, which loads the raw body as the chunk (`0x704c70`).
    pub(super) fn compile_handler(
        &mut self,
        handler: &Element,
        obj: &Table,
        name: &str,
        owner: &str,
        dbg: &str,
    ) -> Option<Function> {
        // The raw body, never trimmed: a whitespace body is a real empty chunk (`apply_scripts`).
        let body = handler.body.as_str();
        if !body.is_empty() {
            let src = format!(
                "return function(self, ...) if self == nil then self = this end {body}\nend"
            );
            match self
                .lua()
                .load(&src)
                .set_name(format!("{owner}:{name}"))
                .set_mode(mlua::ChunkMode::Text)
                .eval::<Function>()
            {
                Ok(f) => return Some(f),
                Err(e) => {
                    self.report
                        .errors
                        .push(format!("{dbg}: compiling <{name}>: {e}"));
                    return None;
                }
            }
        }
        if let Some(global) = handler.attr("function") {
            match self.lua().globals().get::<Value>(global) {
                Ok(Value::Function(f)) => return Some(f),
                _ => {
                    self.warn_once(
                        &format!("fn:{global}"),
                        format!(
                            "{dbg}: <{name} function=\"{global}\">: no such global function (yet)"
                        ),
                    );
                    return None;
                }
            }
        }
        if let Some(method) = handler.attr("method") {
            if !matches!(obj.get::<Value>(method), Ok(Value::Function(_))) {
                self.warn_once(
                    &format!("method:{dbg}:{method}"),
                    format!("{dbg}: <{name} method=\"{method}\">: the object has no such function (yet)"),
                );
            }
            let made = self
                .lua()
                .load(
                    "local name = ... return function(self, ...) if self == nil then self = this end \
                     local f = self[name] if type(f) == \"function\" then return f(self, ...) end end",
                )
                .set_name(format!("{owner}:{name}"))
                .call::<Function>(method);
            match made {
                Ok(f) => return Some(f),
                Err(e) => {
                    self.report
                        .errors
                        .push(format!("{dbg}: <{name} method=\"{method}\">: {e}"));
                    return None;
                }
            }
        }
        None
    }

    /// Fire a captured `OnLoad` under the event path's convention, `this` set and restored
    /// (`0x704d50`); an error is recorded, never propagated.
    pub(super) fn fire_onload(&mut self, wrapper: &Table, func: &Function, dbg: &str) {
        if let Err(e) = self.invoke_handler(wrapper, func) {
            self.report.errors.push(format!("{dbg}: OnLoad: {e}"));
        }
    }

    /// Call a frame-wrapper method, recording (not propagating) any error.
    pub(super) fn call(
        &mut self,
        wrapper: &Table,
        method: &str,
        args: impl mlua::IntoLuaMulti,
        dbg: &str,
    ) {
        if let Err(e) = wrapper.call_method::<()>(method, args) {
            self.report.errors.push(format!("{dbg}: {method}: {e}"));
        }
    }

    /// Call a region-wrapper method, recording (not propagating) any error.
    pub(super) fn call_region(
        &mut self,
        region: &Table,
        method: &str,
        args: impl mlua::IntoLuaMulti,
        dbg: &str,
    ) {
        if let Err(e) = region.call_method::<()>(method, args) {
            self.report
                .errors
                .push(format!("{dbg}: region {method}: {e}"));
        }
    }
}

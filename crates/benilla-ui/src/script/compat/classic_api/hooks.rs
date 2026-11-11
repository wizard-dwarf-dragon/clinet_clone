//! ClassicAPI's `Hooks` namespace: `hooksecurefunc`, in both documented forms
//! (`hooksecurefunc(name, cb)` over a global, `hooksecurefunc(table, name, cb)` over a field).
//! Not a 1.12 verb — the reference has no post-hook helper at all, and an addon that wants one
//! there writes the `local old = Foo; Foo = function(...) ... end` dance by hand.
//!
//! The contract this keeps, which is the whole point of the function:
//! - the original runs first, with the caller's own arguments;
//! - **the original's return values pass through untouched** — the hook's own returns are
//!   discarded, so a hooked getter still answers what it answered before;
//! - a hook that errors does not break the call: the error is recorded the way a failing event
//!   handler's is ([`Model::record_script_error`]), and the original's returns still come back;
//! - hooking the same function twice **chains** — the second hook wraps the first wrapper, so both
//!   run, in the order they were installed.
//!
//! The original and the hook live in the Lua registry, not in the Rust closure: this crate holds
//! no persistent `Function` handle (see `script/mod.rs`'s `LUAI_MAXCSTACK` note). A hook is
//! permanent, as it is in the reference clients that have this verb, so the two slots it takes are
//! never reclaimed.

use mlua::{Function, Lua, MultiValue, Value};

use crate::script::Model;

/// Wrap `orig` so `hook` runs after it on every call, under the contract in this module's header.
fn chained(lua: &Lua, orig: Function, hook: Function) -> mlua::Result<Function> {
    let orig = lua.create_registry_value(orig)?;
    let hook = lua.create_registry_value(hook)?;
    lua.create_function(move |lua, args: MultiValue| {
        let original: Function = lua.registry_value(&orig)?;
        let after: Function = lua.registry_value(&hook)?;
        // The original's own error propagates: a caller that would have seen it still does.
        let returns: MultiValue = original.call(args.clone())?;
        // The hook's does not — it is somebody else's observer, not part of this call's contract.
        if let Err(e) = after.call::<()>(args) {
            lua.app_data_mut::<Model>()
                .expect("model app_data")
                .record_script_error(e.to_string());
        }
        Ok(returns)
    })
}

/// The globals the two-argument form refuses: the ones a post-hook on `_G` would put a wrapper
/// between the language and its own primitives. The three-argument form is not restricted, `_G`
/// as the table included.
const UNHOOKABLE: [&str; 23] = [
    "getfenv",
    "getmetatable",
    "hooksecurefunc",
    "ipairs",
    "issecurevalue",
    "issecurevariable",
    "next",
    "pairs",
    "pcall",
    "pcallwithenv",
    "rawget",
    "rawset",
    "scrub",
    "securecall",
    "securecallfunction",
    "secureexecuterange",
    "select",
    "setfenv",
    "setmetatable",
    "type",
    "unpack",
    "wipe",
    "xpcall",
];

/// `hooksecurefunc([table,] "name", callback)`. A wrong shape raises the usage line and a name on
/// the refused list raises its own. A name that holds no function is a silent no-op, as there is
/// nothing to run before the hook; ClassicAPI raises `<name> is not a function` there, but an
/// addon loaded against a client missing the verb it meant to hook is the common case here and
/// taking its UI down over it would be worse than leaving the hook unarmed.
fn hooksecurefunc(lua: &Lua, args: MultiValue) -> mlua::Result<()> {
    let mut it = args.into_iter();
    let first = it.next().unwrap_or(Value::Nil);
    // Form two (`table, name, cb`) when the first argument is a table, else form one over `_G`.
    let (host, name, hook, on_globals) = match first {
        Value::Table(t) => {
            let name = it.next().unwrap_or(Value::Nil);
            let hook = it.next().unwrap_or(Value::Nil);
            (t, name, hook, false)
        }
        other => (lua.globals(), other, it.next().unwrap_or(Value::Nil), true),
    };
    // A numeric name is looked up as its string form.
    let name = match name {
        Value::String(s) => Some(s.to_string_lossy()),
        Value::Integer(i) => Some(i.to_string()),
        n @ Value::Number(_) => lua.coerce_string(n)?.map(|s| s.to_string_lossy()),
        _ => None,
    };
    let (Some(name), Value::Function(hook)) = (name, hook) else {
        return Err(mlua::Error::runtime(
            "Usage: hooksecurefunc([table,] \"function\", hookfunc)",
        ));
    };
    if on_globals && UNHOOKABLE.contains(&name.as_str()) {
        return Err(mlua::Error::runtime(
            "hooksecurefunc: function is unhookable",
        ));
    }
    // Read **through** the metatable, write onto the host itself — which is the reference's own
    // `local orig = table[name]` followed by `table[name] = wrapper`, and the only reading of
    // this form that works on a widget. A frame carries none of its methods: they live on the
    // shared class table its metatable's `__index` names (`object.rs`'s `frame_meta_for`), so a
    // raw read of `frame.SetAlpha` finds nothing and the hook silently never arms. That is not
    // the rare case, it is the *common* one — the two-argument form exists for widgets.
    //
    // Measured 2026-11-02, before this: `hooksecurefunc(f, "SetAlpha", cb)` fired **0 times**
    // across two `SetAlpha` calls, while the plain-table and global forms fired correctly. The
    // frame-by-frame symptom was grom's unit frame strobing whenever Cinematic was on:
    // `Cinematic/Frames.lua:459` hooks each pfUI frame's own `SetAlpha` precisely so it can
    // *follow* pfUI's out-of-combat fade instead of fighting it, and with the hook unarmed the
    // two wrote a different alpha to the same frame on alternating frames. 29 files in the
    // corpus use this form, openmap's canvas, pin and data-provider hooks among them.
    //
    // The write stays raw: it shadows the class method for this one object, which is what the
    // reference does and what makes a per-frame hook possible at all. Frame metatables carry no
    // `__newindex`, so raw and plain assignment agree here anyway.
    let Value::Function(orig) = host.get::<Value>(name.as_str())? else {
        return Ok(());
    };
    host.raw_set(name, chained(lua, orig, hook)?)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.globals().set(
        "hooksecurefunc",
        lua.create_function(|lua, args: MultiValue| hooksecurefunc(lua, args))?,
    )
}

#[cfg(test)]
mod tests {
    use super::super::raised;
    use crate::script::UiScript;

    #[test]
    fn the_originals_returns_pass_through_and_the_hooks_are_discarded() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"
            function Orig(a, b) return a + b, "second" end
            seen = nil
            hooksecurefunc("Orig", function(a, b) seen = a .. "/" .. b return "ignored" end)
            "#,
        )
        .unwrap();

        // Both of the original's returns survive, in order, and nothing of the hook's leaks in.
        assert_eq!(
            s.eval::<(i64, String)>("return Orig(2, 3)").unwrap(),
            (5, "second".to_string())
        );
        assert_eq!(
            s.arity("Orig(2, 3)").unwrap(),
            2,
            "the wrapper must not add or drop a return value"
        );
        // The hook saw the caller's own arguments.
        assert_eq!(s.eval::<String>("return seen").unwrap(), "2/3");
    }

    /// The two-argument form over a **widget method**, which is what that form is for: a frame
    /// carries none of its own methods, so the original has to be read through the metatable and
    /// the wrapper written onto the frame, shadowing the class method for this one object.
    ///
    /// Read raw instead, the hook silently never armed — measured as 0 fires for 2 calls. The
    /// symptom was a strobing unit frame: `Cinematic/Frames.lua:459` hooks each pfUI frame's
    /// `SetAlpha` so it can follow pfUI's own fade, and an unarmed hook left the two writing a
    /// different alpha to the same frame on alternating frames.
    #[test]
    fn the_two_argument_form_arms_on_a_widget_method_and_leaves_its_siblings_alone() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"
            f = CreateFrame("Frame", "HookedFrame", UIParent)
            other = CreateFrame("Frame", "UnhookedFrame", UIParent)
            seen, others = 0, 0
            hooksecurefunc(f, "SetAlpha", function(self, a) seen = seen + 1 end)
            hooksecurefunc(f, "SetAlpha", function(self, a) seen = seen + 10 end)
            f:SetAlpha(0.5)
            other:SetAlpha(0.5)
            "#,
        )
        .unwrap();

        assert_eq!(
            s.eval::<i64>("return seen").unwrap(),
            11,
            "both hooks run, chained, on one call"
        );
        assert_eq!(
            s.eval::<f64>("return f:GetAlpha()").unwrap(),
            0.5,
            "and the original still did its work"
        );
        // The shadow is the frame's own: a sibling of the same kind still calls the class method.
        assert_eq!(s.eval::<i64>("return others").unwrap(), 0);
        assert_eq!(s.eval::<f64>("return other:GetAlpha()").unwrap(), 0.5);
        assert_eq!(
            s.eval::<String>("return type(rawget(other, 'SetAlpha'))")
                .unwrap(),
            "nil",
            "hooking one frame must not write onto the shared class table"
        );
    }

    #[test]
    fn hooking_twice_chains_in_install_order_rather_than_replacing() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"
            function Orig() return "r" end
            log = ""
            hooksecurefunc("Orig", function() log = log .. "a" end)
            hooksecurefunc("Orig", function() log = log .. "b" end)
            "#,
        )
        .unwrap();

        assert_eq!(
            s.eval::<String>("return Orig()").unwrap(),
            "r",
            "the original still answers through two wrappers"
        );
        assert_eq!(
            s.eval::<String>("return log").unwrap(),
            "ab",
            "both hooks ran, first-installed first — a replace would log only \"b\""
        );
    }

    #[test]
    fn a_hook_that_errors_leaves_the_call_working() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"
            function Orig() return 7 end
            hooksecurefunc("Orig", function() error("hook blew up") end)
            "#,
        )
        .unwrap();

        assert_eq!(
            s.eval::<i64>("return Orig()").unwrap(),
            7,
            "the original's return survives its hook erroring"
        );
        assert!(
            s.errors().iter().any(|e| e.contains("hook blew up")),
            "the hook's error is recorded, not swallowed silently: {:?}",
            s.errors()
        );
    }

    #[test]
    fn the_originals_own_error_still_propagates() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"
            function Orig() error("original blew up") end
            hooksecurefunc("Orig", function() end)
            "#,
        )
        .unwrap();
        assert!(
            s.eval::<()>("return Orig()")
                .unwrap_err()
                .to_string()
                .contains("original blew up"),
            "a caller that would have seen the original's error still sees it"
        );
    }

    #[test]
    fn the_table_form_hooks_a_field_and_an_unknown_name_is_a_no_op() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"
            T = { Go = function(x) return x * 2 end }
            saw = nil
            hooksecurefunc(T, "Go", function(x) saw = x end)
            -- Nothing to hook: must not raise, must not create the field.
            hooksecurefunc(T, "Missing", function() end)
            hooksecurefunc("NoSuchGlobal", function() end)
            "#,
        )
        .unwrap();

        assert_eq!(s.eval::<i64>("return T.Go(21)").unwrap(), 42);
        assert_eq!(s.eval::<i64>("return saw").unwrap(), 21);
        assert_eq!(
            s.eval::<String>("return type(T.Missing)").unwrap(),
            "nil",
            "an unarmed hook leaves the table alone rather than planting a wrapper"
        );
    }

    #[test]
    fn a_numeric_name_is_its_string_form() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"
            T = { ["7"] = function() return "seven" end }
            hits = 0
            hooksecurefunc(T, 7, function() hits = hits + 1 end)
            "#,
        )
        .unwrap();
        assert_eq!(s.eval::<String>("return T['7']()").unwrap(), "seven");
        assert_eq!(s.eval::<i64>("return hits").unwrap(), 1);
    }

    #[test]
    fn a_wrong_shape_and_a_refused_global_raise_their_own_lines() {
        let s = UiScript::new().unwrap();
        s.run("function Orig() end T = { pairs = function() end }")
            .unwrap();
        let usage = r#"Usage: hooksecurefunc([table,] "function", hookfunc)"#;
        for call in [
            "hooksecurefunc('Orig')",
            "hooksecurefunc('Orig', 'x')",
            "hooksecurefunc(true, function() end)",
            "hooksecurefunc(T, {}, function() end)",
            "hooksecurefunc()",
        ] {
            assert_eq!(raised(&s, call), usage, "{call}");
        }
        for name in ["pairs", "wipe", "securecall", "hooksecurefunc"] {
            assert_eq!(
                raised(&s, &format!("hooksecurefunc('{name}', function() end)")),
                "hooksecurefunc: function is unhookable",
                "{name}"
            );
        }
        // The table form is not restricted, `_G` included.
        assert_eq!(
            raised(&s, "hooksecurefunc(T, 'pairs', function() end)"),
            "<no raise>"
        );
        assert_eq!(
            raised(&s, "hooksecurefunc(_G, 'wipe', function() end)"),
            "<no raise>"
        );
    }
}

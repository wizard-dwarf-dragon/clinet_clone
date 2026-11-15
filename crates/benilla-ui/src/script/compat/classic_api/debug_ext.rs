//! ClassicAPI's error-report surface: `GetCallstackHeight`, `GetErrorCallstackHeight`,
//! `SetErrorCallstackHeight`, `debuglocals`, `scrub` and `difftime`.
//!
//! The three heights are how a retail-style error handler finds the code that failed however many
//! functions sit between it and that code: `debugstack(GetCallstackHeight() -
//! (GetErrorCallstackHeight() - 1))`. A height counts call levels as `debugstack` does, C
//! functions included, the caller of the function that asks being level 1.
//!
//! `GetErrorCallstackHeight` answers while an error handler runs on top of the stack that raised,
//! which is where the handler-dispatch trampoline calls it (`script/event.rs`). Outside one it
//! answers the height `SetErrorCallstackHeight` holds — `CallErrorHandler` and `assertsafe` set it
//! around a handler they call with no error raised — or nil. A live raise wins over a set value,
//! so one a failed handler left behind does not move the stack of a later error.
//!
//! `debuglocals([level [, skipFunctionsAndUserdata]])` is the locals and then the upvalues of a
//! call level, one `name=value` line each, and answers only while a raise is being handled. The
//! text is the DLL's: strings quoted, a table as `name=<table>{` (a frame by its name) with its
//! fields one space in at the top level only, a function by where it is defined, 1023 bytes a
//! line and 4095 in all. The second argument leaves functions and userdata out.
//!
//! The stack reads go through the fork's probes (`third_party/lua-src`'s `lbaselib.c`), which the
//! sandbox keeps in the registry: mlua exposes neither a level's locals nor another thread's
//! frames.

use mlua::{Function, Lua, Table, Value};

/// `source, linedefined` of a function value, as `lua_getinfo(">S")` gives them.
fn defined_at(_: &Lua, f: Function) -> mlua::Result<(String, i64)> {
    let info = f.info();
    Ok((
        info.source.unwrap_or_else(|| "=[C]".to_string()),
        info.line_defined
            .and_then(|n| i64::try_from(n).ok())
            .unwrap_or(-1),
    ))
}

/// Called with the trampoline's `err` table, the two probes and [`defined_at`].
const DEBUG_EXT: &str = r#"
local err, stackheight, framevars, defined_at = ...
local type, tostring, tonumber, next, rawget = type, tostring, tonumber, next, rawget
local format, sub, len, concat = string.format, string.sub, string.len, table.concat
local floor, ceil, time = math.floor, math.ceil, time

GetCallstackHeight = stackheight

function GetErrorCallstackHeight()
    return err.height or err.set
end

function SetErrorCallstackHeight(height)
    if height == nil then
        err.set = nil
    elseif type(height) == "number" or (type(height) == "string" and tonumber(height)) then
        local n = tonumber(height)
        err.set = n < 0 and ceil(n) or floor(n)
    else
        error("Usage: SetErrorCallstackHeight([height])", 2)
    end
end

local TEXT_MAX, LINE_MAX = 4095, 1023

local function pack(out, name, value, depth, skip)
    local indent = depth > 0 and " " or ""
    local kind = type(value)
    if kind == "nil" then
        out.add(indent .. name .. "=nil\n")
    elseif kind == "boolean" then
        out.add(indent .. name .. "=" .. (value and "true" or "false") .. "\n")
    elseif kind == "userdata" then
        if not skip then out.add(indent .. name .. "=<userdata>\n") end
    elseif kind == "number" then
        out.add(indent .. name .. "=" .. tostring(value) .. "\n")
    elseif kind == "string" then
        out.add(indent .. name .. "=\"" .. value .. "\"\n")
    elseif kind == "table" then
        local shown = "<table>"
        local getname = type(rawget(value, 0)) == "userdata" and value.GetName
        if getname then
            local ok, frame = pcall(getname, value)
            shown = ok and type(frame) == "string" and frame or "<unnamed>"
        end
        out.add(indent .. name .. "=" .. shown .. "{\n")
        if depth == 0 then
            for k, v in next, value do
                local key
                local kt = type(k)
                if kt == "string" then
                    key = k
                elseif kt == "number" then
                    if k >= -2147483648 and k <= 2147483647 then
                        key = format("%d", k < 0 and ceil(k) or floor(k))
                    else
                        key = tostring(k)
                    end
                else
                    key = "<" .. kt .. ">"
                end
                pack(out, key, v, 1, skip)
            end
        end
        out.add(indent .. "}\n")
    elseif kind == "function" then
        if not skip then
            local source, line = defined_at(value)
            out.add(indent .. name .. "=<function> defined " .. source .. ":" .. line .. "\n")
        end
    else
        out.add(indent .. name .. "=<" .. kind .. ">\n")
    end
end

function debuglocals(level, skip)
    if not err.height then return end
    level = tonumber(level) or 0
    level = level < 0 and ceil(level) or floor(level)
    if level <= 0 then level = 1 end
    local parts, n, size = {}, 0, 0
    local out = {}
    function out.add(line)
        if size >= TEXT_MAX then return end
        line = sub(line, 1, LINE_MAX)
        line = sub(line, 1, TEXT_MAX - size)
        size = size + len(line)
        n = n + 1
        parts[n] = line
    end
    -- One level further out than the caller asked: this function is a level of its own.
    local vars, count = framevars(level + 1)
    if vars then
        for i = 1, count, 2 do
            pack(out, vars[i], vars[i + 1], 0, skip and true or false)
        end
    end
    return concat(parts)
end

function scrub(...)
    local n = arg.n
    for i = 1, n do
        local kind = type(arg[i])
        if kind ~= "boolean" and kind ~= "number" and kind ~= "string" then arg[i] = nil end
    end
    return unpack(arg, 1, n)
end

function difftime(t2, t1)
    if type(t2) ~= "number" and not (type(t2) == "string" and tonumber(t2)) then
        error("bad argument #1 to `difftime' (number expected, got " .. (t2 == nil and "no value" or type(t2)) .. ")", 2)
    end
    t2, t1 = tonumber(t2), tonumber(t1) or 0
    local function whole(x) return x < 0 and ceil(x) or floor(x) end
    return whole(t2) - whole(t1)
end

function CallErrorHandler(...)
    local handler = geterrorhandler()
    if not handler then return end
    -- The report is the calling function's, one level out from this one.
    SetErrorCallstackHeight(GetCallstackHeight() - 1)
    local result = handler(unpack(arg, 1, arg.n or 0))
    SetErrorCallstackHeight(nil)
    return result
end

function assertsafe(cond, msgStringOrFunction, ...)
    if not cond then
        local n = arg.n or 0
        local message = msgStringOrFunction or "non-fatal assertion failed"
        if type(msgStringOrFunction) == "string" and n > 0 then
            message = format(msgStringOrFunction, unpack(arg, 1, n))
        elseif type(msgStringOrFunction) == "function" then
            message = msgStringOrFunction(unpack(arg, 1, n))
        end
        SetErrorCallstackHeight(GetCallstackHeight() - 1)
        local handler = geterrorhandler()
        if handler then handler(message) end
        SetErrorCallstackHeight(nil)
    end
    -- Parity with `assert`, which answers its own input.
    return cond
end
"#;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let slot: Table = lua.named_registry_value(crate::script::REG_PROTECTED_CALL)?;
    let err: Table = slot.raw_get("err")?;
    let [height, vars, _] = crate::script::STACK_PROBES;
    lua.load(DEBUG_EXT)
        .set_name("benilla:ClassicAPI_Debug")
        .call::<()>((
            err,
            lua.named_registry_value::<Value>(height)?,
            lua.named_registry_value::<Value>(vars)?,
            lua.create_function(defined_at)?,
        ))
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// The height counts the asking function as level 1 and every level below it, C functions
    /// included, so one more Lua call is one more level and a `pcall` between is a level too.
    #[test]
    fn the_callstack_height_counts_every_level_below_the_asker() {
        let s = UiScript::new().unwrap();
        let (a, b, c): (i64, i64, i64) = s
            .eval(
                "local function h() return GetCallstackHeight() end \
                 local function one() local x = h() return x end \
                 local function viapcall() local _, x = pcall(h) return x end \
                 local base = h() \
                 return base, one() - base, viapcall() - base",
            )
            .unwrap();
        assert!(a >= 2, "the asker and the chunk at least: {a}");
        assert_eq!(
            (b, c),
            (1, 2),
            "a Lua level counts one; a Lua level calling through `pcall` counts two"
        );
    }

    /// The retail handler's own arithmetic lands on the line that raised, with the handler called
    /// on top of the failing stack, and the failing frame's locals read out in the DLL's text.
    #[test]
    fn an_error_handler_reads_the_failing_frames_stack_and_locals() {
        let mut s = UiScript::new().unwrap();
        s.run(
            "seterrorhandler(function(msg) \
                 seen_msg = msg \
                 local level = GetCallstackHeight() - (GetErrorCallstackHeight() - 1) \
                 seen_stack = debugstack(level) \
                 seen_locals = debuglocals(level) \
                 seen_skipped = debuglocals(level, true) \
             end) \
             local outer = 'up' \
             local function fails(count) \
                 local label = 'here' \
                 local list = { 5, name = 'n', [2.5] = true, fn = type } \
                 local missing \
                 local cb = type \
                 local touch = outer \
                 local x = missing.field \
             end \
             local f = CreateFrame('Frame') \
             f:RegisterEvent('BENILLA_ERROR_PROBE') \
             f:SetScript('OnEvent', function() fails(7) end)",
        )
        .unwrap();
        s.fire_event("BENILLA_ERROR_PROBE", vec![]);
        let msg: String = s.eval("return seen_msg").unwrap();
        assert!(
            msg.contains("attempt to index") && !msg.contains("stack traceback"),
            "the handler hears the bare message, as 1.12's does: {msg}"
        );
        let stack: String = s.eval("return seen_stack").unwrap();
        assert!(
            stack.lines().next().unwrap_or("").contains("`fails'"),
            "line 1 is the function that raised: {stack}"
        );
        let locals: String = s.eval("return seen_locals").unwrap();
        for want in [
            "count=7\n",
            "label=\"here\"\n",
            "list=<table>{\n",
            " 1=5\n",
            " name=\"n\"\n",
            " 2=true\n",
            " fn=<function> defined =[C]:-1\n",
            "}\n",
            "missing=nil\n",
            "cb=<function> defined =[C]:-1\n",
            "outer=\"up\"\n",
        ] {
            assert!(locals.contains(want), "missing {want:?} in:\n{locals}");
        }
        assert!(
            !locals.contains("(*temporary)"),
            "5.1's register slots are left out"
        );
        let skipped: String = s.eval("return seen_skipped").unwrap();
        assert!(
            !skipped.contains("<function>") && skipped.contains("count=7\n"),
            "the second argument drops functions, in tables too: {skipped}"
        );
        // Heard where it was raised, so the deferred dispatch must not deliver it again.
        s.run("seen_msg = nil").unwrap();
        s.dispatch_script_errors_to_handler();
        assert!(s.eval::<bool>("return seen_msg == nil").unwrap());
        assert_eq!(
            s.take_errors().len(),
            1,
            "and the host channel has it exactly once"
        );
    }

    #[test]
    fn outside_a_handler_the_error_height_is_the_set_one_and_debuglocals_is_silent() {
        let s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>("return GetErrorCallstackHeight() == nil")
            .unwrap());
        assert_eq!(
            s.eval::<i64>(
                "SetErrorCallstackHeight(4) local h = GetErrorCallstackHeight() \
                 SetErrorCallstackHeight(nil) return h"
            )
            .unwrap(),
            4
        );
        assert!(s
            .eval::<bool>("return GetErrorCallstackHeight() == nil")
            .unwrap());
        assert_eq!(
            s.eval::<i64>("local x = 1 return select('#', debuglocals(1))")
                .unwrap(),
            0
        );
        assert!(s.run("SetErrorCallstackHeight({})").is_err());
    }

    /// `CallErrorHandler` reports from its caller: the handler's arithmetic names that function.
    #[test]
    fn call_error_handler_brackets_the_handler_with_its_callers_height() {
        let s = UiScript::new().unwrap();
        let stack: String = s
            .eval(
                "seterrorhandler(function(msg) \
                     got = debugstack(GetCallstackHeight() - (GetErrorCallstackHeight() - 1)) \
                 end) \
                 local function reporter() CallErrorHandler('soft') return 1 end \
                 reporter() \
                 return got",
            )
            .unwrap();
        assert!(
            stack.lines().next().unwrap_or("").contains("`reporter'"),
            "{stack}"
        );
        assert!(s
            .eval::<bool>("return GetErrorCallstackHeight() == nil")
            .unwrap());
    }

    #[test]
    fn scrub_keeps_plain_values_and_their_positions() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<(i64, bool, bool, String, bool, i64)>(
                "local a, b, c, d, e = scrub(1, {}, print, 's', false) \
                 return a, b == nil, c == nil, d, e, select('#', scrub(nil, {}, nil))"
            )
            .unwrap(),
            (1, true, true, "s".to_string(), false, 3)
        );
    }

    #[test]
    fn difftime_is_the_whole_second_difference_and_defaults_to_the_epoch() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<(f64, f64)>("return difftime(100, 40), difftime(7.9)")
                .unwrap(),
            (60.0, 7.0)
        );
        assert!(s.run("difftime()").is_err());
    }

    /// `msg .. debugstack(co)` is the idiom: a thread first reads that coroutine's levels, from
    /// its innermost.
    #[test]
    fn debugstack_reads_another_coroutines_levels() {
        let s = UiScript::new().unwrap();
        let (kind, text): (String, String) = s
            .eval(
                "local function inner() coroutine.yield() end \
                 local function body() inner() end \
                 local co = coroutine.create(body) \
                 coroutine.resume(co) \
                 local t = debugstack(co) \
                 return type(t), t",
            )
            .unwrap();
        assert_eq!(kind, "string");
        assert!(
            text.contains("`yield'") && text.contains("`inner'") && text.lines().count() == 3,
            "the suspended coroutine's own frames: {text}"
        );
        // And inside a running coroutine the plain form reads that coroutine, not the main stack.
        let own: String = s
            .eval(
                "local function deep() return debugstack(1) end \
                 local co = coroutine.create(function() local t = deep() return t end) \
                 local _, t = coroutine.resume(co) return t",
            )
            .unwrap();
        assert!(own.lines().next().unwrap_or("").contains("`deep'"), "{own}");
    }

    /// The two fork hunks ClassicAPI's base library carries: `xpcall` forwards its extra
    /// arguments, and a `gsub` function that answers a non-string drops the match.
    #[test]
    fn xpcall_forwards_arguments_and_gsub_drops_on_a_non_string() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<(bool, i64)>(
                "return xpcall(function(a, b) return a + b end, function(e) return e end, 2, 3)"
            )
            .unwrap(),
            (true, 5)
        );
        assert_eq!(
            s.eval::<String>(
                r#"return (string.gsub("a1b2", "%d", function(d) if d == "1" then return true end end))"#
            )
            .unwrap(),
            "ab"
        );
    }
}

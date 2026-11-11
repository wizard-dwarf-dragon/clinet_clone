//! The WoW stdlib: positional `format`, the bare-global aliases, the sandbox, `debugstack`,
//! `GetTime`, `time`/`date`, `RunScript` and the Lua 5.0 dialect.

use super::common::script;

// ── The positional format wrapper ──

#[test]
fn positional_format_reorders_and_mix_is_an_error() {
    let s = script();
    assert_eq!(
        s.eval::<String>(r#"return format("%2$s %1$s", "a", "b")"#)
            .unwrap(),
        "b a"
    );
    // width/precision travel with the positional spec
    assert_eq!(
        s.eval::<String>(r#"return format("%1$05d", 42)"#).unwrap(),
        "00042"
    );
    // sequential still works, through the patched `string.format` too
    assert_eq!(
        s.eval::<String>(r#"return string.format("%d-%s", 1, "x")"#)
            .unwrap(),
        "1-x"
    );
    // %% is preserved
    assert_eq!(
        s.eval::<String>(r#"return format("%1$d%%", 50)"#).unwrap(),
        "50%"
    );
    // mixing positional and sequential is an error, as in the reference
    let mixed_ok: bool = s
        .eval(r#"return pcall(format, "%1$s %s", "a", "b")"#)
        .unwrap();
    assert!(!mixed_ok, "mixed positional+sequential must error");
}

// ── getglobal and the alias layer ──

#[test]
fn stdlib_aliases_and_helpers() {
    let s = script();
    s.run(
        r#"
        -- getglobal on a named frame
        local f = CreateFrame("Frame", "GG")
        assert(getglobal("GG") == f)

        -- the bare-global aliases
        assert(strupper("ab") == "AB" and strlower("AB") == "ab")
        assert(strsub("hello", 2, 3) == "el")
        assert(strlen("hello") == 5)
        local t = {}
        tinsert(t, 10); tinsert(t, 20)
        assert(getn(t) == 2)
        tremove(t, 1)
        assert(t[1] == 20)

        -- the four names a MODIFIED 1.12 UI calls are here (see stdlib.rs and the exception
        -- list): TurtleWoW's `UIParent.lua` needs `wipe` and its `FriendsFrame.lua` needs `trim`,
        -- or the UI does not load
        assert(type(wipe) == "function" and type(strsplit) == "function")
        assert(type(strjoin) == "function" and type(trim) == "function")

        -- and the ClassicAPI string library's own names sit beside them
        assert(type(tostringall) == "function" and type(strconcat) == "function")
    "#,
    )
    .unwrap();
}

/// `wipe` empties the table IN PLACE (the reference's `UIFrameFade_CreateInfo` reuses the same
/// `fadeInfo` table across calls) and hands the same table back, as TurtleWoW's `Globals.lua:126`
/// does; the `tremove` walk resets 5.0's remembered size.
#[test]
fn wipe_empties_in_place_and_returns_the_table() {
    let s = script();
    assert_eq!(
        s.eval::<i64>(
            r#"
            local t = { "a", 2, [ "k" ] = true }
            local held = t
            local back = wipe(t)
            return getn(t) == 0 and t.k == nil and held == t and back == t and 1 or 0
            "#
        )
        .unwrap(),
        1,
        "wipe must empty the caller's own table, leave no keys, and return it"
    );
    // The remembered size resets, so a list refilled after `wipe` counts from 1: a stale size is
    // the nil-index crash TurtleWoW's LFT group list hit on its second fill.
    assert_eq!(
        s.eval::<i64>(
            r#"
            local t = {}
            tinsert(t, "a"); tinsert(t, "b"); tinsert(t, "c")
            wipe(t)
            tinsert(t, "x")
            return getn(t)
            "#
        )
        .unwrap(),
        1,
        "a refill after wipe must count from 1, not the wiped length"
    );
}

/// `strsplit` splits on PLAIN text, not Lua patterns: a `.` is a full stop, not "any character".
#[test]
fn strsplit_splits_plain_and_keeps_empty_fields() {
    let s = script();
    // the version-string shape addons use: strsplit(".", "1.2.3")
    assert_eq!(
        s.eval::<String>(r#"local a, b, c = strsplit(".", "1.2.3") return a .. b .. c"#)
            .unwrap(),
        "123"
    );
    // "." as a PATTERN would match any char and answer six empty fields; plain text does not.
    // Read through locals: 1.12's VM has no `select`, so arity is "is the second value nil".
    assert!(
        s.eval::<bool>(r#"local a, b = strsplit(".", "abc") return a == "abc" and b == nil"#)
            .unwrap(),
        "a plain-text delimiter that is absent must yield the whole subject, not a pattern match"
    );
    // a trailing delimiter keeps the trailing empty field
    assert_eq!(
        s.eval::<i64>(r#"local a, b, c = strsplit(":", "a:b:") return (a == "a" and b == "b" and c == "") and 1 or 0"#)
            .unwrap(),
        1
    );
    // an empty subject is one empty field
    assert_eq!(
        s.eval::<i64>(r#"local a = strsplit(":", "") return (a == "") and 1 or 0"#)
            .unwrap(),
        1
    );
    // an empty delimiter must not hang the loop (5.0's find answers it as a zero-width match)
    assert_eq!(
        s.eval::<i64>(
            r#"local a, b = strsplit("", "ab") return (a == "ab" and b == nil) and 1 or 0"#
        )
        .unwrap(),
        1
    );
}

/// `string.split` is the same function reached as a METHOD, which puts the delimiter on the left
/// of the colon: Ace3's `AceConfigDialog-3.0` and its `TreeGroup` widget both spell it
/// `("\001"):split(uniquevalue)`. It answers one value per field, like `strsplit` -- a table
/// instead raises `invalid value (table) at index 1 in table for 'concat'` inside `Select`, which
/// is how BigWigs' own `function string:split` used to take down the options window of every Ace3
/// addon in the folder.
#[test]
fn string_split_is_strsplit_reached_as_a_method() {
    let s = script();
    assert!(
        s.eval::<bool>(r#"return string.split == strsplit"#)
            .unwrap(),
        "the method and the global must be one function, so neither can drift from the other"
    );
    // The Ace3 call shape, verbatim: the delimiter is the subject of the call.
    assert_eq!(
        s.eval::<String>("local a, b, c = (\"\\001\"):split(\"a\\001b\\001c\") return a .. b .. c")
            .unwrap(),
        "abc"
    );
    // One value per field, not a table: read the arity through locals, as 1.12 has no `select`.
    assert_eq!(
        s.eval::<i64>(
            r#"local a, b = ("\001"):split("a\001b") return (type(a) == "string" and b == "b") and 1 or 0"#
        )
        .unwrap(),
        1,
        "a table answer is what broke every Ace3 options window"
    );
}

/// `trim` is TurtleWoW's own name for `strtrim` semantics, and every one of its callers writes it
/// identically as `gsub(str, "^%s*(.-)%s*$", "%1")` (aux-addon `util.lua`, ShaguDPS `parser.lua`).
/// Both ends go, interior spacing stays — the guild-roster filter relies on the whole of it.
#[test]
fn trim_strips_both_ends_and_keeps_interior_spacing() {
    let s = script();
    assert_eq!(
        s.eval::<String>(r#"return trim("  guild name  ")"#)
            .unwrap(),
        "guild name"
    );
    // the reported call: a lowercased search-box read, which is usually already tight
    assert_eq!(
        s.eval::<String>(r#"return trim(strlower("  Smith  "))"#)
            .unwrap(),
        "smith"
    );
    // lazy capture: trailing `%s*` runs to the LAST space, so interior spacing survives whole
    assert_eq!(
        s.eval::<String>(r#"return trim("   a  b   c   ")"#)
            .unwrap(),
        "a  b   c"
    );
    // tabs and newlines are `%s` too, and an all-space string trims to ""
    assert_eq!(
        s.eval::<String>(r#"return trim("\t\n x \n")"#).unwrap(),
        "x"
    );
    assert_eq!(s.eval::<String>(r#"return trim("     ")"#).unwrap(), "");
    assert_eq!(s.eval::<String>(r#"return trim("")"#).unwrap(), "");
}
/// `strjoin` is the inverse: one delimiter between every argument, no trailing delimiter.
#[test]
fn strjoin_places_the_delimiter_between_arguments_only() {
    let s = script();
    assert_eq!(
        s.eval::<String>(r#"return strjoin(":", "a", "b", "c")"#)
            .unwrap(),
        "a:b:c"
    );
    assert_eq!(
        s.eval::<String>(r#"return strjoin(":", "solo")"#).unwrap(),
        "solo"
    );
    assert_eq!(s.eval::<String>(r#"return strjoin(":", "")"#).unwrap(), "");
    // round-trips against strsplit, the pair's real use
    assert_eq!(
        s.eval::<String>(r#"return strjoin("|", strsplit("|", "a|b|c"))"#)
            .unwrap(),
        "a|b|c"
    );
}

// ── Sandbox holes ──

#[test]
fn sandbox_removes_dangerous_globals() {
    let s = script();
    let all_nil: bool = s
        .eval(
            r#"return io == nil and os == nil and package == nil and require == nil
               and dofile == nil and loadfile == nil and debug == nil"#,
        )
        .unwrap();
    assert!(all_nil);
    // `debugstack` survives the sandbox and returns a real traceback, which addons parse.
    let trace = s.eval::<String>("return debugstack()").unwrap();
    assert!(
        !trace.is_empty(),
        "debugstack must return a real traceback: {trace:?}"
    );
    // Frames only, no `stack traceback:` header: `AceLibrary.lua:70` reads line 1 as a frame and
    // `AceDB-2.0.lua:742` skips exactly one line to reach its caller.
    assert!(
        !trace.starts_with("stack traceback"),
        "the reference has no header line: {trace:?}"
    );
    // A level past the top of the stack is an empty string, never a raise.
    assert_eq!(s.eval::<String>("return debugstack(99)").unwrap(), "");
}

/// AceDB-2.0's `RegisterDB` skips one line of `debugstack()`, its own frame, and takes the caller's
/// `\AddOns\<folder>\` from the next; here the library and its caller load from different addons.
#[test]
fn acedbs_capture_names_the_calling_addon_not_the_librarys_owner() {
    let s = script();
    s.run_chunk_named(
        b"function BenillaProbeRegisterDB()
            return string.gsub(debugstack(), \".-\\n.-\\\\AddOns\\\\(.-)\\\\.*\", \"%1\")
          end",
        &crate::script::addon_chunk_name("AtlasLoot", "Libs\\AceDB-2.0\\AceDB-2.0.lua"),
    )
    .unwrap();
    s.run_chunk_named(
        b"BenillaProbeCaller = BenillaProbeRegisterDB()",
        &crate::script::addon_chunk_name("Bartender2", "Bartender2.lua"),
    )
    .unwrap();
    assert_eq!(
        s.eval::<String>("return BenillaProbeCaller").unwrap(),
        "Bartender2",
        "the capture must name the CALLER's addon, not the library owner's"
    );
}

/// `AceLibrary.lua:70` pulls a file name out of the first line, a whole frame.
#[test]
fn the_first_debugstack_line_is_a_frame() {
    let s = script();
    s.run_chunk_named(
        b"function BenillaProbeFirstLine()
            local first = string.gsub(debugstack(), \"\\n.*\", \"\")
            return string.gsub(first, \".*\\\\(.*).lua:%d+: .*\", \"%1\")
          end",
        &crate::script::addon_chunk_name("Atlas", "Libs\\AceLibrary\\AceLibrary.lua"),
    )
    .unwrap();
    assert_eq!(
        s.eval::<String>("return BenillaProbeFirstLine()").unwrap(),
        "AceLibrary",
        "line 1 is the calling function's own frame"
    );
}

/// The reference's Lua 5.0 writes a named frame as `` in function `name' ``, opening with a
/// backtick, which `AceLibrary.lua:139`'s `argCheck` pattern `` "([`<].-['>])" `` needs.
#[test]
fn a_named_frame_uses_the_5_0_backtick_quoting() {
    let s = script();
    let found: String = s
        .eval(
            "function BenillaProbeNamed()                 local _, _, f = string.find(debugstack(), \"([`<].-['>])\")                 return f or '<no match>'              end              local r = BenillaProbeNamed() return r",
        )
        .unwrap();
    assert_eq!(found, "`BenillaProbeNamed'");
}

/// The reference ends each frame with `"\n"` and writes no header (`0x703971`). It formats while
/// the level is `<= start + count1` (`0x703857`, `jbe`), then probes `getstack(level + count2)`; a
/// failed probe prints that level as an ordinary frame. So with `count1 = 1, count2 = 0` a
/// two-deep stack gives two frames and no marker, and a three-deep one a frame then `"...\n"`.
#[test]
fn debugstack_frames_end_in_newline_and_count1_does_not_clamp() {
    let s = script();
    let trace = s.eval::<String>("return debugstack()").unwrap();
    assert!(
        trace.ends_with('\n'),
        "the newline is pushed AFTER each frame: {trace:?}"
    );
    let two: String = s
        .eval(
            "function BenillaProbeDepth2() local r = debugstack(1, 1, 0) return r end \
             local r = BenillaProbeDepth2() return r",
        )
        .unwrap();
    let lines: Vec<&str> = two.trim_end().split('\n').collect();
    assert_eq!(lines.len(), 2, "two frames, no marker: {two:?}");
    assert!(!two.contains("..."), "no elision at depth 2: {two:?}");
    let deep: String = s
        .eval(
            "function BenillaProbeC() local r = debugstack(1, 1, 0) return r end \
             function BenillaProbeB() local r = BenillaProbeC() return r end \
             function BenillaProbeA() local r = BenillaProbeB() return r end \
             local r = BenillaProbeA() return r",
        )
        .unwrap();
    let lines: Vec<&str> = deep.trim_end().split('\n').collect();
    assert_eq!(lines.len(), 2, "one frame then the marker: {deep:?}");
    assert_eq!(lines[1], "...", "the marker is its own complete line");
}

/// An addon chunk is named as the reference names it, `@Interface\AddOns\<folder>\<file>`:
/// `FuBarPlugin-2.0.lua:752` finds its folder with a greedy `"\\AddOns\\(.*)\\"`, which captures
/// up to the last backslash, so the file must be in the name.
#[test]
fn an_addon_chunk_is_named_the_way_the_client_names_it() {
    let name = crate::script::addon_chunk_name("FuBar_BagFu", "FuBar_BagFu.lua");
    assert_eq!(name, "@Interface\\AddOns\\FuBar_BagFu\\FuBar_BagFu.lua");

    // FuBar's own pattern, against a traceback from a chunk loaded under that name.
    let s = script();
    s.run_chunk_named(
        b"function BenillaProbeFolder() return debugstack(1, 1, 0) end",
        &name,
    )
    .unwrap();
    let folder: String = s
        .eval(
            "local _, _, f = string.find(BenillaProbeFolder(), \"\\\\AddOns\\\\(.*)\\\\\") \
             return f or '<no match>'",
        )
        .unwrap();
    assert_eq!(
        folder, "FuBar_BagFu",
        "FuBarPlugin's own capture must yield the folder name"
    );

    // A nested path in the manifest keeps its separators as backslashes.
    assert_eq!(
        crate::script::addon_chunk_name("Big", "libs/Thing/Thing.lua"),
        "@Interface\\AddOns\\Big\\libs\\Thing\\Thing.lua"
    );
}

#[test]
fn loadstring_is_text_only_bytecode_rejected() {
    let s = script();
    let ok: bool = s
        .eval(
            r#"
        -- valid source compiles
        local f = loadstring("return 1 + 1")
        assert(type(f) == "function" and f() == 2)
        -- bytecode is rejected: returns nil + error message
        local bc = string.dump(function() return 7 end)
        local g, err = loadstring(bc)
        return (g == nil) and (type(err) == "string")
    "#,
        )
        .unwrap();
    assert!(ok, "loadstring must reject bytecode");
}

// ── GetTime: the session clock ──

#[test]
fn gettime_starts_at_zero_and_tracks_tick() {
    let mut s = script();
    assert_eq!(s.eval::<f64>("return GetTime()").unwrap(), 0.0);
    s.tick(0.25);
    s.tick(0.25);
    let t = s.eval::<f64>("return GetTime()").unwrap();
    assert!((t - 0.5).abs() < 1e-6, "two 0.25s ticks = 0.5 (got {t})");
}

/// The rest of the engine's bare string and math globals, and the later-client names it lacks.
#[test]
fn the_rest_of_the_bare_globals() {
    let s = script();
    s.run(
        r#"
        -- string family
        assert(strbyte("A") == 65 and strchar(65) == "A")

        -- the Era names ClassicAPI backports are the library members under bare spellings.
        assert(strmatch == string.match and gmatch == string.gmatch and strrev == string.reverse)
        -- `securecall`/`securecallfunction`/`issecure`/`forceinsecure` used to be asserted ABSENT
        -- here, on the reasoning that the restricted-execution system has no 1.12 counterpart and
        -- nothing here implements it. That reasoning was half right, and the half it missed cost
        -- the addon corpus a column: modern library code **upvalues `securecallfunction` at load
        -- time** and calls it on every dispatch — Ace3's `CallbackHandler-1.0` MINOR 8, line 10
        -- and line 19 — so the first callback any addon shipping that copy fires raises
        -- `attempt to call upvalue 'securecallfunction'`. There is still no taint to make secure;
        -- what is implemented is the other half of the contract, a protected call reporting
        -- through `geterrorhandler()`, so one raising handler does not stop a registry walking the
        -- rest. Same shape as `hooksecurefunc` below: a deliberate addon-compat addition, listed
        -- with its reason in `reference_surface.rs`'s `allowed_beyond_1_12`, and pinned by
        -- `the_taint_globals_are_protected_calls_that_keep_walking_after_one_raises`.
        assert(type(securecallfunction) == "function" and type(securecall) == "function")
        assert(issecure() == true and forceinsecure() == nil)
        assert(type(hooksecurefunc) == "function")

        -- math family
        assert(exp(0) == 1 and log(1) == 0 and log10(100) == 2)
        assert(frexp(8) == 0.5 and ldexp(0.5, 4) == 8)

        -- the trig globals are DEGREE-based, inverses included — same family as the verified
        -- sin/cos, and what every addon rotation helper assumes.
        assert(math.abs(tan(45) - 1) < 1e-9)
        assert(math.abs(asin(1) - 90) < 1e-9)
        assert(math.abs(acos(1)) < 1e-9)
        assert(math.abs(atan(1) - 45) < 1e-9)
        assert(math.abs(atan2(1, 0) - 90) < 1e-9)
    "#,
    )
    .unwrap();
}

/// 1.12 runs Lua 5.0 (`0x811b30`, "Lua: Lua 5.0 Copyright..."); this VM is mlua's `lua51`, and the
/// 5.0 idioms vanilla addons use run on it, above all the implicit vararg `arg` table.
#[test]
fn the_lua_5_0_dialect_vanilla_addons_are_written_in_runs_here() {
    let s = script();
    s.run(
        r##"
        -- The implicit vararg table, 5.0's spelling of what 5.1 does with `...`.
        local function varargs(...) return arg.n, arg[1], arg[2] end
        local n, first, second = varargs("a", "b")
        assert(n == 2 and first == "a" and second == "b")

        -- `LUA_COMPAT_VARARG` synthesizes `arg` for a vararg function that does NOT also mention
        -- `...` as a value in its body. Since ClassicAPI's backport put that spelling back in the
        -- grammar, the two dialects now coexist one function at a time: this one never says
        -- `...`, so it has its `arg`, exactly as all of 1.12's FrameXML does.
        local function fixed_and_varargs(a, ...) return a, arg.n, arg[1] end
        local a, n, first = fixed_and_varargs("a", "b", "c")
        assert(a == "a" and n == 2 and first == "b")

        -- 5.0's table/string/math spellings, all of which 5.1 renamed.
        assert(table.getn({ 1, 2, 3 }) == 3)
        assert(string.gfind ~= nil)          -- 5.1 renamed this to string.gmatch
        assert(math.mod(7, 3) == 1)
        -- ...and 5.0's spellings still answer beside the 5.1 OPERATORS ClassicAPI's syntax
        -- backport adds, which is the shape of the whole dialect: 1.12's way never stops
        -- working, and the realm's way also parses (`third_party/lua-src/BENILLA.md`).
        assert(loadstring("return 7 % 3") ~= nil)
        assert(loadstring("return #({1})") ~= nil)
        assert(loadstring("return function(...) return ... end") ~= nil)
    "##,
    )
    .unwrap();
}

/// `time()` is wall-clock epoch seconds and `date()` formats them, both engine globals in the 1.12
/// `_G` (slots 34 and 33 of its base registry); addons save `time()` and compare across logins.
#[test]
fn time_is_epoch_seconds_and_date_formats_them() {
    let s = script();

    // A plausible wall clock, between 2020 and 2100, not GetTime's 0-based one.
    let now: i64 = s.eval("return time()").unwrap();
    assert!(
        (1_577_836_800..4_102_444_800).contains(&now),
        "time() must be wall-clock epoch seconds, got {now}"
    );

    // 1_000_000_000 = 2001-09-09 01:46:40 UTC, a Sunday, day 252 of the year.
    for (fmt, want) in [
        ("%Y-%m-%d", "2001-09-09"),
        ("%H:%M:%S", "01:46:40"),
        (
            "%A, %B %d, %Y - %H:%M",
            "Sunday, September 09, 2001 - 01:46",
        ),
        ("%a %b %y", "Sun Sep 01"),
        ("%I:%M %p", "01:46 AM"),
        ("%j", "252"),
        ("%w", "0"),
        ("%c", "Sun Sep  9 01:46:40 2001"),
        ("100%%", "100%"),
        // An unknown specifier is emitted verbatim rather than swallowed.
        ("%Q", "%Q"),
    ] {
        let got: String = s
            .eval(&format!(r#"return date("{fmt}", 1000000000)"#))
            .unwrap();
        assert_eq!(got, want, "date({fmt:?})");
    }

    // Bare `date()` is `%c` and must not raise; `Recap.lua:2690` calls it with no arguments.
    let bare: String = s.eval("return date()").unwrap();
    assert!(
        bare.len() > 10,
        "bare date() must format something: {bare:?}"
    );

    // A leap day, the civil conversion's edge case.
    let leap: String = s.eval(r#"return date("%Y-%m-%d %A", 951782400)"#).unwrap();
    assert_eq!(leap, "2000-02-29 Tuesday");
}

// ── RunScript ──

/// `RunScript` hands its string to `FrameScript_Execute` (`0x704cd0`) as both code and chunk name
/// (`0x48b9c7`, `0x48b9c9`), so `luaO_chunkid` (`0x6f5c40`) reports it as `[string "…"]`.
#[test]
fn a_runscript_chunk_is_named_by_its_own_source() {
    let mut s = script();
    // RunScript consumes the error, so read it off the recorded channel.
    s.run("RunScript(\"error('boom')\")").unwrap();
    let errs = s.take_errors();
    assert!(
        errs.iter()
            .any(|e| e.starts_with("[string \"error('boom')\"]:1: boom")),
        "the chunk names itself by its source: {errs:?}"
    );
}

/// A non-string argument returns silently (`0x48b98f` jumps to `0x48b9f3`), as does an empty
/// string (`0x48b9a1`); a number passes `lua_isstring` (`0x6f3510`) and runs as text. The function
/// never calls `luaL_error` (`0x6f4940`).
#[test]
fn runscript_swallows_a_bad_argument_instead_of_raising() {
    let mut s = script();
    s.run(
        "BenillaRan = 0
         RunScript(nil)
         RunScript({})
         RunScript(false)
         RunScript('')
         BenillaRan = 1",
    )
    .expect("a bad RunScript argument is a no-op, not a raise");
    assert_eq!(s.eval::<i64>("return BenillaRan").unwrap(), 1);
    assert!(
        s.take_errors().is_empty(),
        "a silent no-op records nothing either"
    );
    // A number is a string to `lua_isstring`, so it compiles, and `42` is not a statement.
    s.run("RunScript(42)").unwrap();
    assert!(
        s.take_errors()
            .iter()
            .any(|e| e.contains("[string \"42\"]")),
        "a number coerces and runs as its own text"
    );
}

/// A raise inside the snippet stays there: `0x704ae0` runs it under `lua_pcall` (`0x704b68`) with
/// the registry's error handler (`0x704afe`), and calls that handler for a compile failure too
/// (`0x704b42`).
#[test]
fn a_runscript_error_reaches_the_handler_and_not_the_caller() {
    let mut s = script();
    s.run(
        "BenillaAfter = 0
         RunScript('error(\"inner\")')
         RunScript('this is not lua')
         BenillaAfter = 1",
    )
    .expect("neither a runtime nor a compile error may propagate to the caller");
    assert_eq!(
        s.eval::<i64>("return BenillaAfter").unwrap(),
        1,
        "the caller's next statement still runs"
    );
    let errs = s.take_errors();
    assert_eq!(
        errs.len(),
        2,
        "both errors are recorded, not dropped: {errs:?}"
    );
    assert!(errs[0].contains("inner"), "{errs:?}");
    // mlua's `Display` prefix ("syntax error: ") is not something the reference writes.
    assert!(
        errs[1].starts_with("[string \"this is not lua\"]:1:"),
        "a compile failure is reported under the same name, undecorated: {errs:?}"
    );
}

/// `securecallfunction` is upvalued at load time by Ace3's `CallbackHandler-1.0` MINOR 8 (its
/// line 10) and called for every handler of every event (`Dispatch`, line 19). Absent, that
/// upvalue is nil and the first callback any addon shipping that copy fires raises — measured
/// against OpenMapClassic's own vendored copy, which took the corpus's "survived a UI probe"
/// column from 86/87 to 85/87 the moment anything fired through it.
///
/// There is no taint here to make secure, so what is implemented is the other half of the
/// contract and the half library code leans on: a protected call whose failure reaches
/// `geterrorhandler()` and lets the registry walk the rest of its handlers.
#[test]
fn the_taint_globals_are_protected_calls_that_keep_walking_after_one_raises() {
    let mut s = script();
    s.run(
        "BenillaSeen = {}
         local function ok(a, b) table.insert(BenillaSeen, a .. b) return a, b, nil, 4 end
         local function bad() error('handler blew up') end
         BenillaR = { securecallfunction(ok, 'x', 'y') }
         securecallfunction(bad)
         securecallfunction(ok, 'p', 'q')
         -- the older spelling also takes a global's NAME
         BenillaNamed = 0
         function BenillaByName(n) BenillaNamed = n end
         securecall('BenillaByName', 7)
         securecall(ok, 'm', 'n')
         -- neither spelling raises on a non-function: the failed call is reported instead
         BenillaNone = select('#', securecallfunction(nil))
         securecall('BenillaNoSuchGlobal')
         BenillaSecure = issecure()
         forceinsecure()",
    )
    .expect("a raising handler must not propagate to the caller");

    assert_eq!(
        s.eval::<Vec<String>>("return BenillaSeen").unwrap(),
        vec!["xy", "pq", "mn"],
        "the call after the raising one still ran, which is the whole point"
    );
    // Return values pass through, trailing nils and all — `CallbackHandler` discards them, but a
    // caller that reads one must get its own answer back.
    assert_eq!(
        s.eval::<(String, String)>("return BenillaR[1], BenillaR[2]")
            .unwrap(),
        ("x".to_string(), "y".to_string()),
    );
    assert_eq!(s.eval::<i64>("return BenillaNamed").unwrap(), 7);
    assert!(
        s.eval::<bool>("return BenillaSecure").unwrap(),
        "nothing on a client with no taint system can be insecure"
    );
    assert_eq!(s.eval::<i64>("return BenillaNone").unwrap(), 0);
    let errs = s.take_errors();
    assert_eq!(
        errs.len(),
        3,
        "the one raise and the two uncallable targets, reported: {errs:?}"
    );
    assert!(errs[0].contains("handler blew up"), "{errs:?}");
    assert!(errs[1].contains("attempt to call a nil value"), "{errs:?}");
}

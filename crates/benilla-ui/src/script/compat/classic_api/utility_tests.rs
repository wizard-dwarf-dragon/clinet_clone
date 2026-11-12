//! Tests for the general-purpose topic files under `lua/` (`tables.lua`, `strings.lua`,
//! `textures.lua`, `time.lua`, `functions.lua`, and the math and colour files installed by
//! `math_ext.rs`/`color_mixin.rs`), asserting what each function answers.

use crate::script::UiScript;

/// The vararg pair: a plain `{...}` loses a nil in the middle, and `SafePack`/`SafeUnpack`
/// exist precisely to keep it.
#[test]
fn safe_pack_keeps_a_nil_in_the_middle_of_a_varargs_list() {
    let s = UiScript::new().unwrap();
    let n: i64 = s.eval("local t = SafePack(1, nil, 3) return t.n").unwrap();
    assert_eq!(n, 3, "the count survives the hole");
    assert_eq!(
        s.eval::<i64>("local t = SafePack(1, nil, 3) return SafeLength(t)")
            .unwrap(),
        3
    );
    // Round-tripped: three values back out, the middle one still nil.
    let (a, b, c): (i64, Option<i64>, i64) = s
        .eval("local t = SafePack(1, nil, 3) return SafeUnpack(t)")
        .unwrap();
    assert_eq!((a, b, c), (1, None, 3));
}

/// `GenerateClosure` splices its bound arguments ahead of the call's own, by count, so a nil
/// on either side keeps its place.
#[test]
fn generate_closure_splices_bound_args_before_the_call_args() {
    let s = UiScript::new().unwrap();
    let joined: String = s
        .eval(
            r#"
            local f = GenerateClosure(function(a, b, c, d)
                return tostring(a) .. "," .. tostring(b) .. "," .. tostring(c) .. "," .. tostring(d)
            end, "bound", nil)
            return f("call", 7)
        "#,
        )
        .unwrap();
    assert_eq!(joined, "bound,nil,call,7");
    // The flat one drops whatever it is called with.
    assert_eq!(
            s.eval::<String>(
                r#"
            local f = GenerateFlatClosure(function(a, b) return tostring(a) .. "/" .. tostring(b) end, "x")
            return f("ignored")
        "#
            )
            .unwrap(),
            "x/nil"
        );
}

/// `StringContains` is a **plain** find, not a pattern one, so a substring full of magic
/// characters matches itself.
#[test]
fn string_contains_is_plain_not_a_pattern() {
    let s = UiScript::new().unwrap();
    assert!(s
        .eval::<bool>(r#"return StringContains("a+b", "a+b")"#)
        .unwrap());
    assert!(!s
        .eval::<bool>(r#"return StringContains("aab", "a+b")"#)
        .unwrap());
}

/// The markup builders and the grid helper, whose argument *order* is the thing to pin:
/// the markup puts height before width.
#[test]
fn texture_markup_and_grid_coords() {
    let s = UiScript::new().unwrap();
    assert_eq!(
        s.eval::<String>(r#"return CreateSimpleTextureMarkup("Interface\\Icons\\X", 16, 20)"#)
            .unwrap(),
        "|TInterface\\Icons\\X:20:16:0:0|t"
    );
    assert_eq!(
        s.eval::<String>(r#"return CreateAtlasMarkup("some-atlas", 8, 9)"#)
            .unwrap(),
        "|A:some-atlas:9:8:0:0|a"
    );
    // Cell (2,1) of a 4x4 grid over a 256-square sheet.
    let (l, r, t, b): (f64, f64, f64, f64) = s
        .eval("return GetTexCoordsByGrid(2, 1, 256, 256, 64, 64)")
        .unwrap();
    assert_eq!((l, r, t, b), (0.25, 0.5, 0.0, 0.25));
}

/// Maths and time: the few where a sign or a boundary could silently go the other way.
#[test]
fn the_math_and_time_helpers_answer_their_documented_values() {
    let s = UiScript::new().unwrap();
    assert_eq!(s.eval::<i64>("return Sign(-3)").unwrap(), -1);
    assert_eq!(s.eval::<i64>("return Sign(0)").unwrap(), 0);
    assert_eq!(s.eval::<f64>("return ClampDegrees(-90)").unwrap(), 270.0);
    assert_eq!(s.eval::<f64>("return Wrap(5, 4)").unwrap(), 1.0);
    assert_eq!(
        s.eval::<f64>("return RoundToNearestMultiple(85, 50)")
            .unwrap(),
        100.0
    );
    assert!(s
        .eval::<bool>("return WithinRange(5, 5, 7) and not WithinRangeExclusive(5, 5, 7)")
        .unwrap());
    assert_eq!(
        s.eval::<f64>("return CalculateDistance(0, 0, 3, 4)")
            .unwrap(),
        5.0
    );
    // Under an hour prints mm:ss; over it prints hh:mm:ss.
    assert_eq!(
        s.eval::<String>("return SecondsToClock(125)").unwrap(),
        "02:05"
    );
    assert_eq!(
        s.eval::<String>("return SecondsToClock(3725)").unwrap(),
        "01:02:05"
    );
}

/// A deep copy is deep by default and shallow on request; the shallow one shares its nested
/// tables, which is the whole difference.
#[test]
fn copy_table_is_deep_unless_asked_otherwise() {
    let s = UiScript::new().unwrap();
    assert!(s
        .eval::<bool>(
            "local src = { inner = {} } \
                 return CopyTable(src).inner ~= src.inner \
                    and CopyTable(src, true).inner == src.inner"
        )
        .unwrap());
    assert_eq!(
        s.eval::<Option<bool>>("return CopyTableSafe(nil)").unwrap(),
        None
    );
}

/// `GetClassColor` answers the raid table's own numbers and falls back to white with a
/// four-byte colour string, which is what its callers concatenate.
#[test]
fn get_class_color_falls_back_to_white() {
    let s = UiScript::new().unwrap();
    let (r, g, b, str_): (f64, f64, f64, String) =
        s.eval(r#"return GetClassColor("NOT_A_CLASS")"#).unwrap();
    assert_eq!((r, g, b, str_.as_str()), (1.0, 1.0, 1.0, "ffffffff"));
    // A PLAIN raid-colour table — no methods, no `colorStr`, which is what FrameXML leaves —
    // is seeded on first read. Its readers use both straight away: the fourth return is
    // concatenated into a colour code, and `GetClassColorObj(...):WrapTextInColorCode(…)`
    // needs the method.
    let known: (f64, f64, f64, String) = s
        .eval(
            r#"
            RAID_CLASS_COLORS = { WARRIOR = { r = .78, g = .61, b = .43 } }
            return GetClassColor("WARRIOR")
        "#,
        )
        .unwrap();
    assert_eq!(known.3, "ffc79c6e", "colorStr stamped from the numbers");
    assert!((known.0 - 0.78).abs() < 1e-6);
    assert_eq!(
        s.eval::<String>(r#"return GetClassColoredTextForUnit("player", "Bob")"#)
            .unwrap(),
        "Bob",
        "no unit snapshot: the text passes through unchanged, never raising"
    );
    assert_eq!(
        s.eval::<String>(r#"return GetClassColorObj("WARRIOR"):WrapTextInColorCode("x")"#)
            .unwrap(),
        "|cffc79c6ex|r"
    );
}

// ── TableUtil.Execute ──

/// `TableUtil.Execute` in pfQuest's shape (`map.lua:21`, at file scope): an array of addon
/// names, a closure taking one argument.
#[test]
fn it_calls_the_function_once_per_value() {
    let s = UiScript::new().unwrap();
    assert_eq!(
        s.eval::<String>(
            r#"
                local seen = ""
                TableUtil.Execute({ "ElvUI_MinimapButtons", "MBB" }, function(name)
                    seen = seen .. name .. ";"
                end)
                return seen
                "#
        )
        .unwrap(),
        "ElvUI_MinimapButtons;MBB;"
    );
}

/// `pairs`, not `ipairs`: a keyed table is walked too, which pfQuest's array-only call cannot
/// tell apart.
#[test]
fn it_walks_pairs_so_a_keyed_table_is_covered() {
    let s = UiScript::new().unwrap();
    assert_eq!(
        s.eval::<i64>(
            "local total = 0 \
                 TableUtil.Execute({ a = 1, b = 2, 4 }, function(v) total = total + v end) \
                 return total"
        )
        .unwrap(),
        7,
        "an `ipairs` walk would see only the 4"
    );
}

/// The callback takes the **value**, never the key. A `(key, value)` call would hand pfQuest
/// an array index where it expects an addon name, and `ContinueOnAddOnLoaded(1, …)` fails
/// silently rather than loudly.
#[test]
fn the_callback_receives_the_value_and_no_key() {
    let s = UiScript::new().unwrap();
    assert_eq!(
        s.eval::<String>(
            r#"
                local got = ""
                TableUtil.Execute({ "only" }, function(a, b)
                    got = tostring(a) .. "/" .. tostring(b)
                end)
                return got
                "#
        )
        .unwrap(),
        "only/nil"
    );
}

#[test]
fn an_empty_table_calls_nothing() {
    let s = UiScript::new().unwrap();
    assert_eq!(
        s.eval::<i64>("local n = 0 TableUtil.Execute({}, function() n = n + 1 end) return n")
            .unwrap(),
        0
    );
}

// ── behaviours the audit measured against the DLL ──

/// `SafeLength` reads a string's length and a missing value as 0; the recorded `n` of a packed
/// table wins over its border.
#[test]
fn safe_length_takes_strings_nil_and_packed_tables() {
    let s = UiScript::new().unwrap();
    assert_eq!(s.eval::<i64>(r#"return SafeLength("str")"#).unwrap(), 3);
    assert_eq!(s.eval::<i64>("return SafeLength(nil)").unwrap(), 0);
    assert_eq!(
        s.eval::<i64>("return SafeLength({1, 2, n = 5})").unwrap(),
        5
    );
    assert_eq!(s.eval::<i64>("return SafeLength({1, 2})").unwrap(), 2);
}

/// `StringContains` on a non-string text raises; `tInvert` without a table raises.
#[test]
fn string_contains_and_tinvert_raise_on_a_bad_argument() {
    let s = UiScript::new().unwrap();
    assert!(s.run("StringContains(2.5, 2)").is_err());
    assert!(s.eval::<bool>(r#"return StringContains("a5", 5)"#).unwrap());
    assert!(s.run("tInvert()").is_err());
    assert_eq!(
        s.eval::<i64>(r#"return tInvert({ "a", "b" }).b"#).unwrap(),
        2
    );
}

/// The counter steps before it answers; the accumulator starts where it is told, answers its
/// running total and resets.
#[test]
fn counter_and_accumulator() {
    let s = UiScript::new().unwrap();
    assert_eq!(
        s.eval::<(i64, i64)>("local c = CreateCounter() return c(), c()")
            .unwrap(),
        (1, 2)
    );
    assert_eq!(
        s.eval::<i64>("local c = CreateCounter(10, 5) return c()")
            .unwrap(),
        15
    );
    assert_eq!(
        s.eval::<(i64, i64, i64, i64)>(
            "local a = CreateAccumulator(3) \
             local x = a:Add(4) local y = a:Subtract(2) \
             a:Reset() local z = a:Count() a:Reset(9) return x, y, z, a:Count()"
        )
        .unwrap(),
        (7, 5, 0, 9)
    );
    assert_eq!(
        s.eval::<f64>("return RoundToSignificantDigits(1.23456, 2)")
            .unwrap(),
        1.23
    );
}

/// `tCompare`, `tContains`, `tInsertUnique` and the enumerators, whose shapes differ from the
/// obvious reading.
#[test]
fn table_helpers_answer_the_later_client_shapes() {
    let s = UiScript::new().unwrap();
    // At depth 1 a nested table only needs a table across from it.
    assert!(s
        .eval::<bool>("return tCompare({ a = { 1 } }, { a = { 2 } })")
        .unwrap());
    assert!(!s
        .eval::<bool>("return tCompare({ a = { 1 } }, { a = { 2 } }, 2)")
        .unwrap());
    assert!(!s
        .eval::<bool>("return tCompare({ a = 1 }, { a = 1, b = 2 })")
        .unwrap());
    // Every pair, not just the array.
    assert!(s
        .eval::<bool>("return tContains({ k = 'v' }, 'v')")
        .unwrap());
    assert_eq!(
        s.eval::<(i64, Option<i64>)>(
            "local t = { 'a' } return tInsertUnique(t, 'b'), tInsertUnique(t, 'a')"
        )
        .unwrap(),
        (2, None)
    );
    assert_eq!(
        s.eval::<String>(
            "local out = '' for i, v in CreateTableEnumerator({ 'a', 'b', 'c', 'd' }, 2, 3) do \
             out = out .. i .. v end \
             for i, v in ipairs_reverse({ 'x', 'y' }) do out = out .. i .. v end \
             return out"
        )
        .unwrap(),
        "2b3c2y1x"
    );
    assert_eq!(
        s.eval::<(String, bool, String, bool)>(
            "local t = {} local a, n1 = GetOrCreateTableEntry(t, 'k', 'x') \
             local b, n2 = GetOrCreateTableEntry(t, 'k', 'y') return a, n1, b, n2"
        )
        .unwrap(),
        ("x".into(), true, "x".into(), false)
    );
    assert_eq!(
        s.eval::<i64>("return TableUtil.ExecuteUntil({ 1, 2, 3 }, function(v) if v > 1 then return v * 10 end end)")
            .unwrap(),
        20
    );
    assert_eq!(
        s.eval::<i64>("return FindSortedIndex({ 10, 20, 30 }, function(v) return 25 - v end)")
            .unwrap(),
        3
    );
    assert_eq!(
        s.eval::<i64>("return TableUtil.SafeCountTable({ a = 1, 2, 3 }, true)")
            .unwrap(),
        2
    );
}

/// The priority table keeps its values in rank order through inserts, removals and pops.
#[test]
fn priority_table_keeps_rank_order() {
    let s = UiScript::new().unwrap();
    assert_eq!(
        s.eval::<String>(
            "local q = TableUtil.CreatePriorityTable(function(a, b) return a > b end, false) \
             q:Insert(3) q:Insert(9) q:Insert(5) \
             local out = q:Size() .. ':' .. q:Pop() .. ',' \
             q:Iterate(function(i, v) out = out .. i .. '=' .. v .. ' ' end) \
             return out"
        )
        .unwrap(),
        "3:9,1=5 2=3 "
    );
    assert_eq!(
        s.eval::<String>(
            "local q = TableUtil.CreatePriorityTable(function(a, b) return a < b end, true) \
             q.x = 4 q.y = 1 q.z = 7 q.x = 9 q.y = nil \
             local out = '' q:Iterate(function(k, v) out = out .. k .. v end) \
             return out .. '/' .. q.z .. '/' .. q:GetTop()"
        )
        .unwrap(),
        "z7x9/7/7"
    );
}

/// The typed-text readers the old slash commands use.
#[test]
fn string_to_boolean_reads_words_and_first_characters() {
    let s = UiScript::new().unwrap();
    for (text, want) in [
        ("on", Some(true)),
        ("off", Some(false)),
        ("enabled", Some(true)),
        ("disabled", Some(false)),
        ("7", Some(true)),
        ("0", Some(false)),
        ("Yes", Some(true)),
        ("false", Some(false)),
        ("maybe", None),
    ] {
        assert_eq!(
            s.eval::<Option<bool>>(&format!("return StringToBoolean({text:?})"))
                .unwrap(),
            want,
            "{text}"
        );
    }
    assert!(!s.eval::<bool>("return ValueToBoolean(nil, true)").unwrap());
    assert_eq!(
        s.eval::<String>("return ValueToBoolean({}, nil, 'd')")
            .unwrap(),
        "d"
    );
    assert_eq!(
        s.eval::<Option<bool>>("return UserInputNonEmpty(nil)")
            .unwrap(),
        None
    );
    assert_eq!(
        s.eval::<String>(r#"return StringUtil.RemoveTrailingSpaces("ab  \t")"#)
            .unwrap(),
        "ab"
    );
}

/// The function plumbing: an ancestor's method answers through, a raising frame script is
/// reported and does not stop the caller, and the iterator chain walks several tables.
#[test]
fn function_plumbing() {
    let mut s = UiScript::new().unwrap();
    assert_eq!(
        s.eval::<(bool, i64)>(
            "local p = CreateFrame('Frame') function p:Answer(x) return x * 2 end \
             local c = CreateFrame('Frame', nil, p) \
             return CallMethodOnNearestAncestor(c, 'Answer', 21)"
        )
        .unwrap(),
        (true, 42)
    );
    assert!(s
        .eval::<bool>(
            "local f = CreateFrame('Frame') f:SetScript('OnShow', function() error('boom') end) \
             ExecuteFrameScript(f, 'OnShow') return true"
        )
        .unwrap());
    assert!(
        !s.take_errors().is_empty(),
        "the raise reaches the error handler"
    );
    assert_eq!(
        s.eval::<String>(
            "local out = '' for i, v in IterateTables(ipairs, { 'a', 'b' }, {}, { 'c' }) do \
             out = out .. i .. v end return out"
        )
        .unwrap(),
        "1a2b1c"
    );
    assert_eq!(
        s.eval::<Option<i64>>(
            "return FunctionUtil.SafeInvokeMethod({ M = function(self, v) return v end }, 'M', 5)"
        )
        .unwrap(),
        Some(5)
    );
}

/// Colour additions: the colour table code, HSL with alpha, and the bytes pair.
#[test]
fn color_mixin_members() {
    let s = UiScript::new().unwrap();
    assert_eq!(
        s.eval::<String>("return CreateColor(1, 0, 0):WrapTextInColorTableCode('x')")
            .unwrap(),
        "|cffff0000x|r"
    );
    assert_eq!(
        s.eval::<(i64, i64, i64, i64)>("return CreateColor(1, 0.5, 0, 0.5):GetRGBAAsBytes()")
            .unwrap(),
        (255, 128, 0, 128)
    );
    assert_eq!(
        s.eval::<String>("return CreateColor(0.2, 0.4, 0.6):GenerateHexColorNoAlpha()")
            .unwrap(),
        "336699"
    );
    let (h, sat, l, a): (f64, f64, f64, f64) = s
        .eval("return CreateColor(1, 0, 0, 0.25):GetHSL()")
        .unwrap();
    assert_eq!((h, sat, l, a), (0.0, 1.0, 0.5, 0.25));
    assert!(s
        .eval::<bool>("return CreateColor(1, 0, 0, 1):IsRGBEqualTo(CreateColor(1, 0, 0, 0))")
        .unwrap());
}

// ── data containers, geometry, formatting, frames, continuables ──

/// A data provider keeps its comparator's order and announces each change; the tree reads its
/// nodes depth first and hides a collapsed node's children when asked.
#[test]
fn data_providers() {
    let s = UiScript::new().unwrap();
    assert_eq!(
        s.eval::<String>(
            "local dp = CreateDataProvider({ 3, 1, 2 }) local ev = {} \
             dp:RegisterCallback(DataProviderMixin.Event.OnSizeChanged, function() ev[#ev + 1] = 's' end, 'o') \
             dp:RegisterCallback(DataProviderMixin.Event.OnRemove, function(_, d, i) ev[#ev + 1] = 'r' .. d .. i end, 'o') \
             dp:Insert(5) dp:SetSortComparator(function(a, b) return a < b end) dp:Remove(2) \
             local t = {} for _, v in dp:Enumerate() do t[#t + 1] = v end \
             return table.concat(t, ',') .. '/' .. table.concat(ev, ',') .. '/' .. dp:GetSize()"
        )
        .unwrap(),
        "1,3,5/s,r22,s/3"
    );
    assert_eq!(
        s.eval::<(i64, i64, String)>(
            "local tree = CreateTreeDataProvider() local a = tree:Insert('a') a:Insert('a1') \
             tree:Insert('b') a:SetCollapsed(true) \
             local _, node = tree:FindByPredicate(function(n) return n:GetData() == 'a1' end) \
             return tree:GetSize(), tree:GetSize(true), node:GetParent():GetData()"
        )
        .unwrap(),
        (3, 2, "a".to_string())
    );
    assert_eq!(
        s.eval::<(i64, i64)>(
            "local p = CreateIndexRangeDataProvider(4) local n = 0 \
             for i, v in p:Enumerate(2) do n = n + v end return p:GetSize(), n"
        )
        .unwrap(),
        (4, 9)
    );
}

/// The ring buffer drops its oldest entry when full; flags combine by name and number; an enum
/// counts from 1.
#[test]
fn buffers_flags_and_enums() {
    let s = UiScript::new().unwrap();
    assert_eq!(
        s.eval::<(i64, i64, i64)>(
            "local b = CreateCircularBuffer(2) b:PushFront(1) b:PushFront(2) b:PushFront(3) \
             return b:GetNumElements(), b:GetEntryAtIndex(1), b:GetEntryAtIndex(2)"
        )
        .unwrap(),
        (2, 3, 2)
    );
    assert_eq!(
        s.eval::<(i64, bool, bool, i64)>(
            "local f = CreateFlags() f:AddNamedMask('Two', 2) f:Set(4) f:Set('Two') \
             local d = CreateFromMixins(DirtyFlagsMixin) d:OnLoad() d:MarkDirty(8) \
             return f:GetFlags(), f:IsSet(6), d:IsDirty(), FlagsUtil.MakeFlags('A', 'B', 'C').C"
        )
        .unwrap(),
        (6, true, true, 4)
    );
    assert_eq!(
        s.eval::<(i64, String)>(
            "local e = EnumUtil.MakeEnum('X', 'Y') \
             return e.Y, EnumUtil.GenerateNameTranslation(e)(1)"
        )
        .unwrap(),
        (2, "X".to_string())
    );
}

/// Vectors, rectangles and easing curves at the values where a sign or an end could slip.
#[test]
fn geometry_values() {
    let s = UiScript::new().unwrap();
    assert_eq!(
        s.eval::<(f64, f64, f64, f64)>(
            "local v = CreateVector3D(1, 2, 2) local x, y, z = Vector3D_Cross(1, 0, 0, 0, 1, 0) \
             return v:GetLength(), x, y, z"
        )
        .unwrap(),
        (3.0, 0.0, 0.0, 1.0)
    );
    assert!(s
        .eval::<bool>(
            "local r = CreateRectangle(0, 10, 10, 0) local o = CreateRectangle(5, 15, 5, -5) \
             local cx, cy = r:GetCenter() \
             return r:EnclosesPoint(5, 5) and r:IntersectsRect(o) and not r:EnclosesRect(o) \
                and cx == 5 and cy == 5"
        )
        .unwrap());
    assert_eq!(
        s.eval::<(f64, f64, f64, f64)>(
            "return EasingUtil.InQuadratic(0.5), EasingUtil.OutCubic(1), \
                    EasingUtil.InOutExponential(0.5), EasingUtil.OutBack(1)"
        )
        .unwrap(),
        (0.25, 1.0, 0.5, 1.0)
    );
    assert!(s
        .eval::<bool>(
            "return AreVector4DEqual(CreateVector4D(1, 2, 3, 4), CreateVector4D(1, 2, 3, 4))"
        )
        .unwrap());
}

/// Numbers, percentages, money and gender tokens; links built and taken apart.
#[test]
fn formatting_and_links() {
    let s = UiScript::new().unwrap();
    assert_eq!(
        s.eval::<(String, String, String, String)>(
            "return FormatLargeNumber(1234567), FormatPercentage(0.255, true), \
                    FormatFraction(3, 5), FormatValueWithSign(-4)"
        )
        .unwrap(),
        (
            "1,234,567".to_string(),
            "26%".to_string(),
            "3/5".to_string(),
            "-4".to_string()
        )
    );
    let money: String = s.eval("return GetMoneyString(123456)").unwrap();
    assert!(
        money.starts_with("12|T") && money.contains(" 34|T") && money.contains(" 56|T"),
        "{money}"
    );
    assert!(s
        .eval::<String>("return GetMoneyString(0, false, false, true)")
        .unwrap()
        .starts_with("0|T"));
    assert_eq!(
        s.eval::<String>(r#"return ReplaceGenderTokens("$Ghe:she; went", 3)"#)
            .unwrap(),
        "she went"
    );
    assert_eq!(
        s.eval::<(String, i64, String)>(
            r#"local link = LinkUtil.FormatLink("item", "[X]", 25, 0)
               local id, data = GetItemInfoFromHyperlink("|cffffffff" .. link .. "|r")
               return link, id, data"#
        )
        .unwrap(),
        ("|Hitem:25:0|h[X]|h".to_string(), 25, "25:0".to_string())
    );
    assert_eq!(
        s.eval::<(String, String, String)>(
            r#"return LinkUtil.ExtractLink("x|Hplayer:Bob:1|h[Bob]|hy")"#
        )
        .unwrap(),
        (
            "player".to_string(),
            "Bob:1".to_string(),
            "[Bob]".to_string()
        )
    );
    assert_eq!(
        s.eval::<(String, String)>(r#"return SplitTextIntoHeaderAndNonHeader("Head|nBody")"#)
            .unwrap(),
        ("Head".to_string(), "Body".to_string())
    );
}

/// Anchors as objects, the grid layout, and the frame helpers over a real frame tree.
#[test]
fn anchors_and_frame_helpers() {
    let s = UiScript::new().unwrap();
    assert_eq!(
        s.eval::<(String, String, f64, f64)>(
            "local a = CreateAnchor('TOP') local p, _, rp, x, y = a:Get() return p, rp, x, y"
        )
        .unwrap(),
        ("TOP".to_string(), "TOP".to_string(), 0.0, 0.0)
    );
    assert_eq!(
        s.eval::<(f64, f64, f64, f64)>(
            "local host = CreateFrame('Frame') local frames = {} \
             for i = 1, 3 do local f = CreateFrame('Frame', nil, host) f:SetWidth(10) f:SetHeight(5) \
               frames[i] = f end \
             local layout = AnchorUtil.CreateGridLayout(GridLayoutMixin.Direction.TopLeftToBottomRight, 2, 1, 2) \
             AnchorUtil.GridLayout(frames, CreateAnchor('TOPLEFT', host, 'TOPLEFT', 0, 0), layout) \
             local _, _, _, x2, y2 = frames[2]:GetPoint(1) local _, _, _, x3, y3 = frames[3]:GetPoint(1) \
             return x2, y2, x3, y3"
        )
        .unwrap(),
        (11.0, 0.0, 0.0, -7.0)
    );
    assert!(s
        .eval::<bool>(
            "local a = CreateFrame('Frame') local b = CreateFrame('Frame', nil, a) \
             local c = CreateFrame('Frame', nil, b) \
             return DoesAncestryInclude(a, c) and not DoesAncestryInclude(c, a) \
                and RegionUtil.IsDescendantOf(c, a) and FrameUtil.GetRootParent(c) == a"
        )
        .unwrap());
    assert!(s
        .eval::<bool>(
            "local f = CreateFrame('Frame') \
             FrameUtil.SpecializeFrameWithMixins(f, { OnLoad = function(self) self.loaded = true end, \
                 OnShow = function() end }) \
             return f.loaded == true and f:GetScript('OnShow') ~= nil"
        )
        .unwrap());
}

/// Spells, the continuable container, player locations and the secure containers.
#[test]
fn continuables_locations_and_secure_types() {
    let s = UiScript::new().unwrap();
    assert!(s
        .eval::<bool>(
            "local c = ContinuableContainer:Create() local ran = false \
             return c:ContinueOnLoad(function() ran = true end) and ran"
        )
        .unwrap());
    assert!(s
        .run("Spell:CreateFromSpellID(nil):ContinueOnSpellLoad(function() end)")
        .is_err());
    assert_eq!(
        s.eval::<(bool, bool, bool, String)>(
            "local pl = PlayerLocation:CreateFromUnit('player') local g = PlayerLocation:CreateFromGUID('x') \
             return pl:IsUnit(), pl:IsGUID(), g:IsValid(), pl:GetUnit()"
        )
        .unwrap(),
        (true, false, true, "player".to_string())
    );
    assert_eq!(
        s.eval::<(i64, bool, i64, i64)>(
            "local m = SecureTypes.CreateSecureMap() m:SetValue('a', 1) \
             local st = SecureTypes.CreateSecureStack() st:Push(4) st:Push(5) \
             local n = SecureTypes.CreateSecureNumber(2) n:Increment() \
             return m:GetSize(), m:HasKey('a'), st:Pop(), n:GetValue()"
        )
        .unwrap(),
        (1, true, 5, 3)
    );
    s.run("AuraUtil.ForEachAura('player', 'HELPFUL', nil, function() end)")
        .unwrap();
}

/// The natives the layer rests on: token test, the source-location list, the mirror's `wipe`.
#[test]
fn natives_under_the_layer() {
    let s = UiScript::new().unwrap();
    for (value, want) in [
        ("'target'", true),
        ("'party3'", true),
        ("'focustarget'", true),
        ("'nameplate4'", true),
        ("'Bob'", false),
        ("''", false),
        ("nil", false),
        ("5", false),
    ] {
        assert_eq!(
            s.eval::<bool>(&format!("return IsUnitToken({value})"))
                .unwrap(),
            want,
            "{value}"
        );
    }
    s.run("AddSourceLocationExclude('MyPool.lua')").unwrap();
    assert!(s.run("AddSourceLocationExclude()").is_err());
    assert!(s.eval::<bool>("return ClassicAPI.wipe == wipe").unwrap());
    assert_eq!(s.eval::<i64>("return BASE_MOVEMENT_SPEED").unwrap(), 7);
}

/// Splines pass through their points; the sort manager orders by the picked column, then the
/// rest, then the default, each column's result turned over when its ascending flag is set; tags
/// and spellbook locations compare as values.
#[test]
fn splines_sorting_tags_and_locations() {
    let s = UiScript::new().unwrap();
    assert_eq!(
        s.eval::<(f64, f64, f64, f64)>(
            "local sp = CreateCatmullRomSpline(2) sp:AddPoint(0, 0) sp:AddPoint(10, 0) sp:AddPoint(10, 10) \
             local ax, ay = sp:CalculatePointOnGlobalCurve(0.5) local bx, by = sp:CalculatePointOnGlobalCurve(1) \
             return ax, ay, bx, by"
        )
        .unwrap(),
        (10.0, 0.0, 10.0, 10.0)
    );
    assert_eq!(
        s.eval::<String>(
            "local rows = { { n = 2, s = 'b' }, { n = 1, s = 'b' }, { n = 1, s = 'a' } } \
             local m = SortUtil.CreateSortManager() \
             m:InsertComparator('num', function(a, b) return SortUtil.CompareNumeric(a.n, b.n) end) \
             m:InsertComparator('str', function(a, b) return SortUtil.CompareUtf8i(a.s, b.s) end) \
             m:SetSortAscending('num', true) m:SetSortAscending('str', true) \
             m:SetDefaultComparator(function(a, b) return a.n < b.n end) \
             m:SetSortOrderFunc(function() return 'str' end) \
             table.sort(rows, m:CreateComparator()) \
             local out = '' for _, r in ipairs(rows) do out = out .. r.s .. r.n end return out"
        )
        .unwrap(),
        "b2b1a1",
        "an ascending flag turns a column's three-way result over, as the later clients' does"
    );
    assert_eq!(
        s.eval::<(bool, bool, bool, bool)>(
            "local o = CreateFromMixins(TaggableObjectMixin) o:AddTag(3) o:AddTag(40) \
             local l = SpellBookItemLocation:CreateFromIndexAndBank(4, 'spell') \
             return o:MatchesAllTags(3, 40), o:MatchesAnyTag(1, 2), \
                    l:IsEqualTo(SpellBookItemLocation:CreateFromIndexAndBank(4, 'spell')), \
                    l:IsEqualToIndexAndBank(4, 'pet')"
        )
        .unwrap(),
        (true, false, true, false)
    );
}

/// The frame factory hands out frames by type from pools of their own; constants name the
/// equipment slots; the cooldown helper clears a disabled cooldown.
#[test]
fn factory_constants_and_cooldown_helpers() {
    let s = UiScript::new().unwrap();
    assert_eq!(
        s.eval::<(String, bool, i64)>(
            "local f = CreateFrameFactory() local host = CreateFrame('Frame') \
             local b, new = f:Create(host, 'Button') f:Create(host, 'Button') \
             return b:GetObjectType(), new, f:GetNumActive()"
        )
        .unwrap(),
        ("Button".to_string(), true, 2)
    );
    assert_eq!(
        s.eval::<(i64, i64, i64, String)>(
            "return INVSLOT_MAINHAND, EQUIPPED_LAST, MAX_CLASSES, CLASS_SORT_ORDER[1]"
        )
        .unwrap(),
        (16, 19, 9, "WARRIOR".to_string())
    );
    s.run(
        "local cd = CreateFrame('Cooldown', nil, CreateFrame('Frame')) \
         CooldownFrame_Set(cd, 0, 0, 0) CooldownFrame_Set(cd, GetTime(), 30, 1)",
    )
    .unwrap();
    assert!(s
        .eval::<bool>("return InterpolatorUtil.InterpolateLinear(2, 4, 0.5) == 3")
        .unwrap());
}

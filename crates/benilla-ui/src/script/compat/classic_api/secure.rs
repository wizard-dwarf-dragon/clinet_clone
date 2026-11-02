//! The secure-handler methods the `SecureHandler*Template` frames answer, which
//! `assets/ui/CompatTemplates.xml` declares as empty frames.
//!
//! ## Why these are pass-throughs rather than a sandbox
//!
//! On a modern client a secure handler exists so a snippet may call *protected* functions from an
//! environment the addon cannot taint. 1.12 has neither taint nor protected functions: any code may
//! click anything, which is the whole reason `script/compat/classic_api/frame.rs` declined the
//! secure-template family as "modern restricted execution, which 1.12 has no equivalent of". The
//! conclusion drawn here is the other half of that sentence — the *restriction* has no equivalent,
//! so emulating it buys nothing, while the **plumbing** (a named frame store, a snippet attached to
//! a child's handler) is ordinary behaviour the snippets genuinely need. So the snippet body runs
//! as plain Lua with the names the secure environment would have bound.
//!
//! What that does and does not get right:
//!
//! - A snippet reading `self`, `owner`, `button`, `down`, calling methods on either frame, reading
//!   and writing attributes, and returning `false` to suppress the wrapped handler: correct.
//! - The per-header **shared table** a snippet writes a bare global into (`held = false` in
//!   `Cinematic/MenuWheel.lua:484`): correct, and per header, via `setfenv` onto one table per
//!   frame whose `__index` is `_G` so the rest of the API still resolves.
//! - The **binding** half (`ClearBindings`, `SetBindingClick`, …): **no-ops**, because this client
//!   has no override-binding layer for them to write into. A wheel opened with the mouse works; the
//!   hold-a-key-and-release path does not, and that is the one piece of those two files still
//!   missing. Named here rather than silently absent so the next pass knows where to start.
//! - The attribute-driven snippets (`_onshow`, `_onhide`, `_onattributechanged`): **not run**.
//!   `SetAttribute` is a plain store here, so nothing drives them. The only shipped use in this
//!   corpus is the `_onhide` above, whose body is the two lines already covered by the bullet
//!   before this one.
//!
//! A snippet that raises does so inside a handler, where the error is collected like any other
//! rather than taking the frame down.

use mlua::Lua;

use crate::script::REG_FRAME_METHODS;

use super::frame::delegate;

/// The header methods, composed over the stock verbs plus one table per frame.
///
/// `loadstring` wraps the body in a named-parameter function rather than reading `...`: this VM is
/// 1.12's Lua 5.0, where `...` is a parameter-list token and never an expression, so a chunk
/// cannot read it. The parameters are then copied into the environment table as well, because a
/// snippet refers to them as globals (`owner:GetFrameRef("area")`), not as arguments.
const SECURE_HANDLER: &str = r#"
return function(m)
local function state(self)
    local s = self.__benilla_secure
    if not s then
        s = { refs = {}, env = setmetatable({}, { __index = getfenv(0) }) }
        self.__benilla_secure = s
    end
    return s
end

-- A body compiled once, at WrapScript time, as the secure environment compiles it.
local function snippet(body)
    if type(body) ~= "string" then return nil end
    local chunk = loadstring("return function() " .. body .. " end")
    if not chunk then return nil end
    local ok, fn = pcall(chunk)
    if ok then return fn end
    return nil
end

local function run(self, fn, this_frame, button, down)
    local s = state(self)
    local env = s.env
    env.self, env.owner = this_frame, self
    env.button, env.down = button, down
    setfenv(fn, env)
    local ok, kept = pcall(fn)
    if not ok then
        -- The snippet's own error, through the VM's handler as a handler's own error goes.
        local h = geterrorhandler and geterrorhandler()
        if h then h(kept) end
        return nil
    end
    return kept
end

function m.SetFrameRef(self, name, frame)
    state(self).refs[name] = frame
end

function m.GetFrameRef(self, name)
    return state(self).refs[name]
end

function m.Execute(self, body)
    local fn = snippet(body)
    if fn then run(self, fn, self) end
end

function m.WrapScript(self, child, handler, pre, post)
    local preFn, postFn = snippet(pre), snippet(post)
    local original = child:GetScript(handler)
    child:SetScript(handler, function()
        local button, down = arg1, arg2
        local allow = true
        if preFn and run(self, preFn, child, button, down) == false then allow = false end
        if allow and original then original() end
        if postFn then run(self, postFn, child, button, down) end
    end)
end

function m.UnwrapScript(self, child, handler)
    child:SetScript(handler, nil)
end

-- The binding half: no override-binding layer here to write into, so these answer rather than
-- raise and the module header says what that costs.
function m.ClearBindings(self) end
function m.SetBinding(self, key, action) end
function m.SetBindingClick(self, key, name, button) end
function m.SetBindingSpell(self, key, spell) end
function m.SetBindingItem(self, key, item) end
function m.SetBindingMacro(self, key, macro) end
function m.ClearBinding(self, key) end
end
"#;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    delegate(lua, REG_FRAME_METHODS, SECURE_HANDLER)
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// The shape both of Cinematic's wheels are built on: a header frame, a child button, a
    /// snippet on the child's click that reaches the header's frame refs and can suppress the
    /// handler it wrapped.
    #[test]
    fn a_wrapped_snippet_sees_owner_and_refs_and_can_suppress_the_original() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"
            log = ""
            -- A plain frame: the header methods sit on the frame method table, so the
            -- `SecureHandler*Template` rows are only how an addon asks for them. The template's
            -- own test lives beside `assets/ui` in benilla-app, which is what loads it.
            header = CreateFrame("Frame", "SecHeader")
            area = CreateFrame("Frame", "SecArea", SecHeader)
            slot = CreateFrame("Button", "SecSlot", SecHeader)
            SecHeader:SetFrameRef("area", SecArea)
            SecSlot:SetScript("OnClick", function() log = log .. "original," end)
            -- The snippet's own effect has to be a method call: a bare assignment inside it is
            -- NOT a global — it lands in the header's shared table, asserted below.
            SecHeader:WrapScript(SecSlot, "OnClick", [[
                sawRef = owner:GetFrameRef("area") == SecArea
                sawSelf = self
                held = "kept"
                owner:Hide()
            ]])
            "#,
        )
        .unwrap();
        s.run("SecSlot:Click()").unwrap();
        // The snippet ran — its one externally visible act is `owner:Hide()` — and the handler it
        // wrapped still ran after it.
        assert!(
            !s.eval::<bool>("return SecHeader:IsShown() and true or false")
                .unwrap(),
            "the snippet's owner:Hide() took effect"
        );
        assert_eq!(
            s.eval::<String>("return log").unwrap(),
            "original,",
            "the wrapped handler still ran"
        );

        // `self` is the wrapped child and `owner` the header, as the secure environment binds
        // them, and the ref came back through `owner`.
        assert!(s
            .eval::<bool>("return SecHeader.__benilla_secure.env.sawRef")
            .unwrap());
        assert!(s
            .eval::<bool>("return SecHeader.__benilla_secure.env.sawSelf == SecSlot")
            .unwrap());

        // A bare assignment inside a snippet lands in the header's own table, not in `_G`: the
        // per-header shared environment the secure one gives a snippet, which
        // `Cinematic/MenuWheel.lua` relies on (`held = false`).
        assert!(
            s.eval::<bool>("return held == nil").unwrap(),
            "not a global"
        );
        assert_eq!(
            s.eval::<String>("return SecHeader.__benilla_secure.env.held")
                .unwrap(),
            "kept"
        );

        // `false` from the snippet suppresses the handler it wrapped.
        s.run(
            r#"log = ""
               SecSlot:SetScript("OnClick", function() log = log .. "original," end)
               SecHeader:WrapScript(SecSlot, "OnClick", [[ return false ]])"#,
        )
        .unwrap();
        s.run("SecSlot:Click()").unwrap();
        assert_eq!(
            s.eval::<String>("return log").unwrap(),
            "",
            "returning false kept the wrapped handler from running"
        );
    }
}

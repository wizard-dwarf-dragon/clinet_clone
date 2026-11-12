//! `CreateAnimationGroup` and the animation objects under it: the surface, with **nothing
//! animated**.
//!
//! 1.12 has no animation system at all — it arrived in 3.x — and this client's UI pass has no
//! per-frame interpolation to hang one on. What it does have is a lot of addons written for a
//! later client that build a group at load, so the *absence of the constructor* is what costs:
//! `Cinematic/Options.lua:7106` builds a rotating spinner beside its "Add mode" button, and the
//! nil method aborted the options panel there.
//!
//! So the objects exist, their setters and getters round-trip, and the group's play state is
//! tracked honestly. The one thing to understand before trusting it:
//!
//! **A non-looping group finishes the moment it is played.** Nothing moves, so the animation's end
//! state is reached at once, and that is the interpretation that keeps an addon's *flow* correct:
//! a group whose `OnFinished` hands over to the next step would otherwise wait forever. A looping
//! group stays playing until `Stop`/`Finish`, since that is what a loop means and the common use
//! (a spinner while something is on) reads `IsPlaying` rather than waiting for an end.
//!
//! What that costs, plainly: a spinner does not spin, a fade appears instantly at its destination
//! rather than fading, and a staged sequence lands on its last frame immediately. No addon is
//! stuck, nothing raises, and nothing pretends to be moving. The step that would make these real
//! is a UI-pass animator plus `Texture:SetRotation` — both absent, and both bigger than this file.

use mlua::Lua;

use crate::script::{REG_FONTSTRING_METHODS, REG_FRAME_METHODS, REG_TEXTURE_METHODS};

use super::frame::delegate;

/// The constructor and the two object shapes, in Lua: these are plain tables with closures, not
/// widgets, so there is nothing for the arena to hold and nothing for the host to tick.
const ANIMATION: &str = r#"
return function(m)
-- One animation under a group. Every setter stores and every getter answers what was stored, so
-- an addon that writes a duration and reads it back sees its own number.
local function newAnimation(group, kind, name)
    local a = {
        __kind = kind,
        __group = group,
        __order = 1,
        __duration = 0,
        __startDelay = 0,
        __endDelay = 0,
        __smoothing = "NONE",
        __scripts = {},
    }
    function a.GetObjectType(self) return "Animation" end
    function a.IsObjectType(self, t) return t == "Animation" end
    function a.GetRegionParent(self) return group.__owner end
    function a.GetAnimationGroup(self) return group end

    function a.SetDuration(self, d) self.__duration = d end
    function a.GetDuration(self) return self.__duration end
    function a.SetStartDelay(self, d) self.__startDelay = d end
    function a.GetStartDelay(self) return self.__startDelay end
    function a.SetEndDelay(self, d) self.__endDelay = d end
    function a.GetEndDelay(self) return self.__endDelay end
    function a.SetOrder(self, o) self.__order = o end
    function a.GetOrder(self) return self.__order end
    function a.SetSmoothing(self, s) self.__smoothing = s end
    function a.GetSmoothing(self) return self.__smoothing end
    function a.SetParent(self, p) self.__group = p end

    -- Rotation
    function a.SetDegrees(self, d) self.__degrees = d end
    function a.GetDegrees(self) return self.__degrees end
    function a.SetRadians(self, r) self.__radians = r end
    function a.GetRadians(self) return self.__radians end
    function a.SetOrigin(self, point, x, y)
        self.__origin = { point = point, x = x, y = y }
    end
    function a.GetOrigin(self)
        local o = self.__origin
        if o then return o.point, o.x, o.y end
    end

    -- Alpha
    function a.SetFromAlpha(self, v) self.__fromAlpha = v end
    function a.GetFromAlpha(self) return self.__fromAlpha end
    function a.SetToAlpha(self, v) self.__toAlpha = v end
    function a.GetToAlpha(self) return self.__toAlpha end
    function a.SetChange(self, v) self.__change = v end
    function a.GetChange(self) return self.__change end

    -- Scale and Translation
    function a.SetScale(self, x, y) self.__scaleX, self.__scaleY = x, y end
    function a.GetScale(self) return self.__scaleX, self.__scaleY end
    function a.SetFromScale(self, x, y) self.__fromScaleX, self.__fromScaleY = x, y end
    function a.GetFromScale(self) return self.__fromScaleX, self.__fromScaleY end
    function a.SetToScale(self, x, y) self.__toScaleX, self.__toScaleY = x, y end
    function a.GetToScale(self) return self.__toScaleX, self.__toScaleY end
    function a.SetOffset(self, x, y) self.__offsetX, self.__offsetY = x, y end
    function a.GetOffset(self) return self.__offsetX, self.__offsetY end

    function a.SetScript(self, kind, fn) self.__scripts[kind] = fn end
    function a.GetScript(self, kind) return self.__scripts[kind] end
    function a.HookScript(self, kind, fn)
        local prev = self.__scripts[kind]
        self.__scripts[kind] = function()
            if prev then prev(self) end
            fn(self)
        end
    end

    -- Per-animation play state, which an addon reads to decide whether to restart.
    function a.Play(self) self.__playing = true end
    function a.Stop(self) self.__playing = false end
    function a.Pause(self) self.__playing = false end
    function a.IsPlaying(self) return self.__playing and 1 or nil end
    function a.IsDelaying(self) return nil end
    function a.IsDone(self) return not self.__playing and 1 or nil end
    function a.GetProgress(self) return self.__playing and 0 or 1 end
    function a.GetElapsed(self) return 0 end

    if name then setglobal(name, a) end
    table.insert(group.__animations, a)
    return a
end

local function fire(obj, kind)
    local fn = obj.__scripts[kind]
    if fn then
        local ok, err = pcall(fn, obj)
        if not ok then
            local h = geterrorhandler and geterrorhandler()
            if h then h(err) end
        end
    end
end

local function newGroup(owner, name)
    local g = { __owner = owner, __animations = {}, __scripts = {}, __looping = "NONE" }
    function g.GetObjectType(self) return "AnimationGroup" end
    function g.IsObjectType(self, t) return t == "AnimationGroup" end
    function g.GetParent(self) return self.__owner end

    function g.CreateAnimation(self, kind, animName, template)
        return newAnimation(self, kind, animName)
    end
    function g.GetAnimations(self) return unpack(self.__animations) end
    function g.HasScript(self, kind)
        return kind == "OnPlay" or kind == "OnStop" or kind == "OnFinished" or kind == "OnLoop"
    end
    function g.SetScript(self, kind, fn) self.__scripts[kind] = fn end
    function g.GetScript(self, kind) return self.__scripts[kind] end
    function g.HookScript(self, kind, fn)
        local prev = self.__scripts[kind]
        self.__scripts[kind] = function()
            if prev then prev(self) end
            fn(self)
        end
    end

    function g.SetLooping(self, mode) self.__looping = mode or "NONE" end
    function g.GetLooping(self) return self.__looping end
    function g.GetDuration(self)
        local longest = 0
        for _, a in ipairs(self.__animations) do
            local total = (a.__duration or 0) + (a.__startDelay or 0) + (a.__endDelay or 0)
            if total > longest then longest = total end
        end
        return longest
    end

    function g.Play(self)
        self.__playing = true
        for _, a in ipairs(self.__animations) do a:Play() end
        fire(self, "OnPlay")
        -- Nothing animates, so a one-shot is over at once; see this module's header for why that
        -- is the safe reading rather than leaving the group playing forever.
        if self.__looping == "NONE" then
            self:Finish()
        end
    end
    function g.Stop(self)
        self.__playing = false
        for _, a in ipairs(self.__animations) do a:Stop() end
        fire(self, "OnStop")
    end
    function g.Pause(self)
        self.__paused = true
        self.__playing = false
    end
    function g.Resume(self)
        self.__paused = false
        self:Play()
    end
    function g.Finish(self)
        self.__playing = false
        for _, a in ipairs(self.__animations) do a:Stop() end
        fire(self, "OnFinished")
    end
    function g.Restart(self)
        self:Stop()
        self:Play()
    end
    function g.IsPlaying(self) return self.__playing and 1 or nil end
    function g.IsPaused(self) return self.__paused and 1 or nil end
    function g.IsDone(self) return not self.__playing and 1 or nil end
    function g.IsPendingFinish(self) return nil end
    function g.GetProgress(self) return self.__playing and 0 or 1 end

    if name then setglobal(name, g) end
    return g
end

function m.CreateAnimationGroup(self, name, template)
    return newGroup(self, name)
end
end
"#;

/// `SetMaxAnimFramerate(framesPerSec)` / `GetMaxAnimFramerate()`: how many times a second an
/// animation may change what it shows. With nothing animated the number has no reader, so the
/// pair keeps and answers it — 30 until a script says otherwise — and an options panel reads
/// back what it wrote.
const FRAMERATE: &str = r#"
local limit = 30
function SetMaxAnimFramerate(framesPerSec)
    local n = type(framesPerSec) ~= "boolean" and tonumber(framesPerSec)
    if not n or n < 0 then
        error("Usage: SetMaxAnimFramerate(framesPerSec)", 2)
    end
    limit = n
end
function GetMaxAnimFramerate()
    return limit
end
"#;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    // On the frame table and both region leaves: a Texture owns a group as readily as a Frame
    // does, and `Cinematic/Options.lua:7106` builds its spinner's group on a Texture.
    for key in [
        REG_FRAME_METHODS,
        REG_TEXTURE_METHODS,
        REG_FONTSTRING_METHODS,
    ] {
        delegate(lua, key, ANIMATION)?;
    }
    lua.load(FRAMERATE)
        .set_name("benilla:classic_api/animation.rs")
        .exec()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// The shape `Cinematic/Options.lua:7106` builds: a group on a **Texture**, one Rotation
    /// animation, looping. A looping group keeps playing, which is what its caller reads.
    #[test]
    fn a_looping_group_on_a_texture_keeps_playing_until_stopped() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"
            f = CreateFrame("Frame", "AnimHost")
            tex = AnimHost:CreateTexture(nil, "OVERLAY")
            spin = tex:CreateAnimationGroup()
            turn = spin:CreateAnimation("Rotation")
            turn:SetDegrees(-360)
            turn:SetDuration(1)
            spin:SetLooping("REPEAT")
            spin:Play()
            "#,
        )
        .unwrap();
        assert_eq!(s.eval::<u32>("return spin:IsPlaying()").unwrap(), 1);
        assert_eq!(s.eval::<f64>("return turn:GetDegrees()").unwrap(), -360.0);
        assert_eq!(s.eval::<f64>("return spin:GetDuration()").unwrap(), 1.0);
        assert_eq!(
            s.eval::<String>("return spin:GetLooping()").unwrap(),
            "REPEAT"
        );
        s.run("spin:Stop()").unwrap();
        assert!(s.eval::<bool>("return spin:IsPlaying() == nil").unwrap());
    }

    /// A **one-shot** group finishes the moment it plays, and `OnFinished` fires — the property
    /// the header argues for, because an addon that chains its next step off `OnFinished` would
    /// otherwise wait forever.
    #[test]
    fn a_one_shot_group_finishes_at_once_so_a_chain_keeps_moving() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"
            log = ""
            f = CreateFrame("Frame", "FadeHost")
            fade = FadeHost:CreateAnimationGroup()
            a = fade:CreateAnimation("Alpha")
            a:SetFromAlpha(1) a:SetToAlpha(0) a:SetDuration(0.3)
            fade:SetScript("OnPlay", function() log = log .. "play," end)
            fade:SetScript("OnFinished", function() log = log .. "finished," end)
            fade:Play()
            "#,
        )
        .unwrap();
        assert_eq!(s.eval::<String>("return log").unwrap(), "play,finished,");
        assert!(s.eval::<bool>("return fade:IsPlaying() == nil").unwrap());
        assert!(s.eval::<bool>("return fade:IsDone() == 1").unwrap());
        // The setters round-trip, so an addon reading back its own numbers is not lied to.
        assert_eq!(s.eval::<f64>("return a:GetToAlpha()").unwrap(), 0.0);
        assert_eq!(s.eval::<f64>("return a:GetDuration()").unwrap(), 0.3);
    }

    /// `GetAnimations` returns them all, and a named animation publishes its global, as upstream's
    /// constructors do — AceGUI-style code reaches for both.
    #[test]
    fn the_group_hands_back_its_animations_and_a_named_one_is_global() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"
            f = CreateFrame("Frame", "MultiHost")
            g = MultiHost:CreateAnimationGroup("MultiGroup")
            one = g:CreateAnimation("Alpha", "MultiAlpha")
            two = g:CreateAnimation("Scale")
            n = 0
            for _ in pairs({ g:GetAnimations() }) do n = n + 1 end
            "#,
        )
        .unwrap();
        assert_eq!(s.eval::<i64>("return n").unwrap(), 2);
        assert!(s
            .eval::<bool>("return MultiAlpha == one and MultiGroup == g")
            .unwrap());
        assert_eq!(
            s.eval::<String>("return g:GetObjectType()").unwrap(),
            "AnimationGroup"
        );
        assert_eq!(
            s.eval::<String>("return one:GetObjectType()").unwrap(),
            "Animation"
        );
    }

    #[test]
    fn the_animation_framerate_limit_round_trips() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<(f64, i64, f64, f64)>(
                "local before = GetMaxAnimFramerate() \
                 local n = select('#', SetMaxAnimFramerate(60)) \
                 local set = GetMaxAnimFramerate() \
                 SetMaxAnimFramerate('0') \
                 return before, n, set, GetMaxAnimFramerate()"
            )
            .unwrap(),
            (30.0, 0, 60.0, 0.0)
        );
        for call in ["SetMaxAnimFramerate()", "SetMaxAnimFramerate('x')"] {
            let err = s.run(call).unwrap_err().to_string();
            assert!(err.contains("Usage: SetMaxAnimFramerate"), "{err}");
        }
    }
}

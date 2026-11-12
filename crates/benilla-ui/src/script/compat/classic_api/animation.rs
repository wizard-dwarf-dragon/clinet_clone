//! `CreateAnimationGroup` and the animation objects under it, with a clock that advances them.
//!
//! 1.12 has no animation system; addons written for a later client build a group at load and
//! chain their next step off its scripts. The whole layer is Lua (`lua/animation.lua`): groups
//! and animations are plain tables with closures, not widgets, so the arena holds nothing for
//! them and the UI pass does not know they exist.
//!
//! **What is real.** Time: a group runs its orders in sequence, each animation through its start
//! delay, duration and end delay, with smoothing, `REPEAT` and `BOUNCE` loops, `Pause`, `Finish`
//! and the `OnPlay` / `OnUpdate` / `OnLoop` / `OnPause` / `OnStop` / `OnFinished` scripts. An
//! `Alpha` animation writes its region's alpha through the region's own `SetAlpha` and puts the
//! starting alpha back when the group ends, unless `SetToFinalAlpha` keeps the last one.
//!
//! **What is stored only.** `Translation`, `Scale`, `Rotation` and `Path` keep their numbers,
//! their timing and their scripts and draw nothing: the paint pass has no per-region offset,
//! scale or turn. A spinner built on `Rotation` reports honest progress and does not turn.
//! `SetInitialOffset` is stored for the same reason.
//!
//! **What it costs.** The clock is one frame made on the first `Play`, and it holds an
//! `OnUpdate` only while at least one group is playing. A session in which nothing animates has
//! no handler and pays nothing; a paused or finished group is off the list. A group whose region
//! is not visible stays on the list and does not advance.

use mlua::Lua;

use crate::script::{REG_FONTSTRING_METHODS, REG_FRAME_METHODS, REG_TEXTURE_METHODS};

/// The layer. Running the chunk defines `SetMaxAnimFramerate` / `GetMaxAnimFramerate` and
/// returns the installer for one method table.
const ANIMATION: &str = include_str!("lua/animation.lua");

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    // One run of the chunk, so every method table shares the one clock. On the frame table and
    // both region leaves: a Texture owns a group as readily as a Frame does.
    let installer: mlua::Function = lua
        .load(ANIMATION)
        .set_name("benilla:classic_api/animation.lua")
        .call(())?;
    for key in [
        REG_FRAME_METHODS,
        REG_TEXTURE_METHODS,
        REG_FONTSTRING_METHODS,
    ] {
        let methods: mlua::Table = lua.named_registry_value(key)?;
        installer.call::<()>(methods)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-4
    }

    /// A group on a **Texture**, one Rotation animation, looping: it keeps playing across loops
    /// and says which loop it is on. The rotation itself is not drawn; its progress is honest.
    #[test]
    fn a_looping_group_on_a_texture_keeps_playing_until_stopped() {
        let mut s = UiScript::new().unwrap();
        s.run(
            r#"
            f = CreateFrame("Frame", "AnimHost")
            tex = AnimHost:CreateTexture(nil, "OVERLAY")
            spin = tex:CreateAnimationGroup()
            turn = spin:CreateAnimation("Rotation")
            turn:SetDegrees(-360)
            turn:SetDuration(1)
            spin:SetLooping("REPEAT")
            loops, stops = 0, ""
            spin:SetScript("OnLoop", function(self, state) loops = loops + 1 lastLoop = state end)
            spin:SetScript("OnStop", function(self, requested) stops = stops .. tostring(requested) end)
            spin:Play()
            "#,
        )
        .unwrap();
        assert!(s.eval::<bool>("return spin:IsPlaying() == true").unwrap());
        assert_eq!(s.eval::<f64>("return turn:GetDegrees()").unwrap(), -360.0);
        assert_eq!(s.eval::<f64>("return spin:GetDuration()").unwrap(), 1.0);
        assert_eq!(
            s.eval::<String>("return spin:GetLooping()").unwrap(),
            "REPEAT"
        );
        s.tick(0.5);
        assert!(near(
            s.eval::<f64>("return turn:GetProgress()").unwrap(),
            0.5
        ));
        assert!(near(
            s.eval::<f64>("return spin:GetProgress()").unwrap(),
            0.5
        ));
        s.tick(0.5);
        s.tick(0.25);
        assert_eq!(
            s.eval::<(i64, String, String)>("return loops, lastLoop, spin:GetLoopState()")
                .unwrap(),
            (1, "FORWARD".into(), "FORWARD".into())
        );
        assert!(near(
            s.eval::<f64>("return turn:GetProgress()").unwrap(),
            0.25
        ));
        s.run("spin:Stop()").unwrap();
        assert_eq!(
            s.eval::<(bool, String, String)>("return spin:IsPlaying(), spin:GetLoopState(), stops")
                .unwrap(),
            (false, "NONE".into(), "true".into())
        );
        assert!(s.take_errors().is_empty());
    }

    /// A fade runs over time: the alpha moves with the clock, `OnFinished` fires when the time
    /// is up and not before, and the region gets its starting alpha back.
    #[test]
    fn a_fade_moves_the_alpha_and_finishes_when_its_time_is_up() {
        let mut s = UiScript::new().unwrap();
        s.run(
            r#"
            log = ""
            f = CreateFrame("Frame", "FadeHost")
            f:SetAlpha(0.8)
            fade = FadeHost:CreateAnimationGroup()
            a = fade:CreateAnimation("Alpha")
            a:SetFromAlpha(1) a:SetToAlpha(0) a:SetDuration(0.4)
            fade:SetScript("OnPlay", function() log = log .. "play," end)
            fade:SetScript("OnFinished", function(self, requested)
                log = log .. "finished:" .. tostring(requested) .. ","
            end)
            fade:Play()
            "#,
        )
        .unwrap();
        assert_eq!(s.eval::<String>("return log").unwrap(), "play,");
        assert!(near(s.eval::<f64>("return f:GetAlpha()").unwrap(), 1.0));
        s.tick(0.1);
        assert!(near(s.eval::<f64>("return f:GetAlpha()").unwrap(), 0.75));
        assert!(s
            .eval::<bool>("return a:IsPlaying() and not a:IsDone() and not fade:IsDone()")
            .unwrap());
        assert!(near(s.eval::<f64>("return a:GetElapsed()").unwrap(), 0.1));
        s.tick(0.1);
        s.tick(0.1);
        assert_eq!(s.eval::<String>("return log").unwrap(), "play,");
        s.tick(0.2);
        assert_eq!(
            s.eval::<String>("return log").unwrap(),
            "play,finished:false,"
        );
        assert!(s
            .eval::<bool>("return fade:IsPlaying() == false and fade:IsDone() == false")
            .unwrap());
        assert!(near(s.eval::<f64>("return f:GetAlpha()").unwrap(), 0.8));
        // The setters round-trip.
        assert_eq!(s.eval::<f64>("return a:GetToAlpha()").unwrap(), 0.0);
        assert_eq!(s.eval::<f64>("return a:GetDuration()").unwrap(), 0.4);
        assert!(s.take_errors().is_empty());
    }

    /// `SetToFinalAlpha` leaves the region where the fade ended; a `Stop` puts the start back
    /// whatever the flag says. A change-mode fade adds to the alpha the region had.
    #[test]
    fn the_final_alpha_is_kept_only_on_a_finish_and_only_when_asked() {
        let mut s = UiScript::new().unwrap();
        s.run(
            r#"
            f = CreateFrame("Frame")
            g = f:CreateAnimationGroup()
            a = g:CreateAnimation("Alpha")
            a:SetChange(-0.5) a:SetDuration(0.2)
            g:SetToFinalAlpha(true)
            g:Play()
            "#,
        )
        .unwrap();
        s.tick(0.1);
        assert!(near(s.eval::<f64>("return f:GetAlpha()").unwrap(), 0.75));
        s.run("g:Stop()").unwrap();
        assert!(near(s.eval::<f64>("return f:GetAlpha()").unwrap(), 1.0));
        s.run("g:Play()").unwrap();
        s.tick(0.1);
        s.tick(0.2);
        assert!(s
            .eval::<bool>("return g:IsPlaying() == false and g:IsSetToFinalAlpha() == true")
            .unwrap());
        assert!(near(s.eval::<f64>("return f:GetAlpha()").unwrap(), 0.5));
    }

    /// Orders play one after another, and a group is as long as its orders together. A bounce
    /// runs the same time backwards.
    #[test]
    fn orders_run_in_sequence_and_a_bounce_turns_round() {
        let mut s = UiScript::new().unwrap();
        s.run(
            r#"
            f = CreateFrame("Frame")
            g = f:CreateAnimationGroup()
            one = g:CreateAnimation("Translation") one:SetDuration(0.2) one:SetStartDelay(0.1)
            two = g:CreateAnimation("Scale") two:SetOrder(2) two:SetDuration(0.3)
            three = g:CreateAnimation("Alpha")
            g:SetLooping("BOUNCE")
            states = ""
            g:SetScript("OnLoop", function(self, state) states = states .. state .. "," end)
            g:Play()
            "#,
        )
        .unwrap();
        assert_eq!(
            s.eval::<(i64, i64, f64)>("return three:GetOrder(), g:GetMaxOrder(), g:GetDuration()")
                .unwrap()
                .0,
            2
        );
        assert!(near(s.eval::<f64>("return g:GetDuration()").unwrap(), 0.6));
        s.tick(0.05);
        assert!(s
            .eval::<bool>("return one:IsDelaying() and not one:IsPlaying() and not two:IsPlaying()")
            .unwrap());
        s.tick(0.15);
        assert!(near(
            s.eval::<f64>("return one:GetProgress()").unwrap(),
            0.5
        ));
        assert_eq!(s.eval::<f64>("return two:GetProgress()").unwrap(), 0.0);
        s.tick(0.25);
        assert!(s
            .eval::<bool>("return one:IsDone() and two:IsPlaying()")
            .unwrap());
        assert!(near(
            s.eval::<f64>("return two:GetProgress()").unwrap(),
            0.5
        ));
        s.tick(0.2);
        assert_eq!(s.eval::<String>("return states").unwrap(), "REVERSE,");
        // A tenth into the way back: order two is nearly at its end, order one not begun.
        s.tick(0.15);
        assert!(near(
            s.eval::<f64>("return two:GetProgress()").unwrap(),
            0.5
        ));
        assert!(near(
            s.eval::<f64>("return one:GetProgress()").unwrap(),
            1.0
        ));
        // `Finish` lets the loop in hand run out and ends there.
        s.run(
            "g:SetScript('OnFinished', function(self, requested) done = requested end) g:Finish()",
        )
        .unwrap();
        assert!(s.eval::<bool>("return g:IsPendingFinish()").unwrap());
        s.tick(0.5);
        assert!(s
            .eval::<bool>("return done == true and g:IsPlaying() == false and states == 'REVERSE,'")
            .unwrap());
    }

    /// A group on a hidden region waits; a paused one keeps its place; and with nothing playing
    /// the clock frame holds no `OnUpdate` at all.
    #[test]
    fn a_hidden_or_paused_group_stands_still_and_an_idle_clock_has_no_handler() {
        let mut s = UiScript::new().unwrap();
        s.run(
            r#"
            f = CreateFrame("Frame")
            g = f:CreateAnimationGroup()
            a = g:CreateAnimation("Alpha") a:SetDuration(1)
            "#,
        )
        .unwrap();
        s.run("g:Play() f:Hide()").unwrap();
        s.tick(0.3);
        assert_eq!(s.eval::<f64>("return g:GetProgress()").unwrap(), 0.0);
        s.run("f:Show()").unwrap();
        s.tick(0.3);
        assert!(near(s.eval::<f64>("return g:GetProgress()").unwrap(), 0.3));
        s.run("paused = 0 g:SetScript('OnPause', function() paused = paused + 1 end) g:Pause()")
            .unwrap();
        s.tick(0.3);
        assert!(s
            .eval::<bool>(
                "return g:IsPaused() and not g:IsPlaying() and a:IsPaused() and paused == 1"
            )
            .unwrap());
        assert!(near(s.eval::<f64>("return g:GetProgress()").unwrap(), 0.3));
        s.run("g:Play()").unwrap();
        s.tick(0.2);
        assert!(near(s.eval::<f64>("return g:GetProgress()").unwrap(), 0.5));
        // A script error in a handler is recorded and the group goes on.
        s.run("g:SetScript('OnUpdate', function() error('boom') end)")
            .unwrap();
        s.tick(0.1);
        assert_eq!(s.take_errors().len(), 1);
        s.run("g:SetScript('OnUpdate', nil) ticks = 0 g:SetScript('OnUpdate', function(self, e) ticks = ticks + 1 end)").unwrap();
        s.tick(1.0);
        assert!(s.eval::<bool>("return g:IsPlaying() == false").unwrap());
        let seen = s.eval::<i64>("return ticks").unwrap();
        s.tick(1.0);
        s.tick(1.0);
        assert_eq!(s.eval::<i64>("return ticks").unwrap(), seen);
    }

    /// The limit holds a group to that many steps a second unless the group opts out.
    #[test]
    fn the_framerate_limit_spaces_the_steps() {
        let mut s = UiScript::new().unwrap();
        s.run(
            r#"
            SetMaxAnimFramerate(10)
            f = CreateFrame("Frame")
            slow = f:CreateAnimationGroup() slow:CreateAnimation("Alpha"):SetDuration(10)
            fast = f:CreateAnimationGroup() fast:CreateAnimation("Scale"):SetDuration(10)
            fast:SetIgnoreFramerateThrottle(true)
            nSlow, nFast = 0, 0
            slow:SetScript("OnUpdate", function() nSlow = nSlow + 1 end)
            fast:SetScript("OnUpdate", function() nFast = nFast + 1 end)
            slow:Play() fast:Play()
            "#,
        )
        .unwrap();
        for _ in 0..10 {
            s.tick(0.03);
        }
        assert_eq!(
            s.eval::<(i64, i64, bool)>("return nSlow, nFast, fast:GetIgnoreFramerateThrottle()")
                .unwrap(),
            (2, 10, true)
        );
        // No time is lost between steps.
        assert!(near(
            s.eval::<f64>("return slow:GetProgress()").unwrap(),
            0.024
        ));
    }

    /// `GetAnimations` returns them all, a named object publishes its global with `$parent`
    /// filled in, and each object names its own type.
    #[test]
    fn the_group_hands_back_its_animations_and_a_named_one_is_global() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"
            f = CreateFrame("Frame", "MultiHost")
            g = MultiHost:CreateAnimationGroup("$parentGroup")
            one = g:CreateAnimation("Alpha", "$parentAlpha")
            two = g:CreateAnimation("Scale")
            n = 0
            for _ in pairs({ g:GetAnimations() }) do n = n + 1 end
            "#,
        )
        .unwrap();
        assert_eq!(s.eval::<i64>("return n").unwrap(), 2);
        assert!(s
            .eval::<bool>(
                "return MultiHostGroupAlpha == one and MultiHostGroup == g \
                 and one:GetName() == 'MultiHostGroupAlpha' and one:GetParent() == g \
                 and g:GetParent() == f and two:GetName() == nil"
            )
            .unwrap());
        assert_eq!(
            s.eval::<(String, String, bool, bool)>(
                "return g:GetObjectType(), one:GetObjectType(), \
                 one:IsObjectType('Animation'), one:IsObjectType('Scale')"
            )
            .unwrap(),
            ("AnimationGroup".into(), "Alpha".into(), true, false)
        );
        assert_eq!(
            s.eval::<(f64, f64, f64, f64)>(
                "two:SetScaleFrom(0.5, 0.25) two:SetToScale(2, 3) \
                 local a, b = two:GetFromScale() local c, d = two:GetScaleTo() return a, b, c, d"
            )
            .unwrap(),
            (0.5, 0.25, 2.0, 3.0)
        );
    }

    /// A region lists its groups, `StopAnimating` on a frame reaches the groups of everything
    /// inside it, and an animation aimed at another region fades that one.
    #[test]
    fn a_region_lists_its_groups_and_a_frame_stops_everything_inside_it() {
        let mut s = UiScript::new().unwrap();
        s.run(
            r#"
            f = CreateFrame("Frame", "StopHost")
            child = CreateFrame("Frame", nil, f)
            tex = child:CreateTexture()
            f.Glow = f:CreateTexture("StopHostGlow")
            g1 = f:CreateAnimationGroup() a1 = g1:CreateAnimation("Alpha")
            a1:SetFromAlpha(0) a1:SetToAlpha(1) a1:SetDuration(1)
            g2 = tex:CreateAnimationGroup() g2:CreateAnimation("Rotation"):SetDuration(1)
            g2:SetLooping("REPEAT")
            keyed = a1:SetChildKey("Glow")
            missing = g2:CreateAnimation("Alpha"):SetTargetName("NoSuchRegion")
            g1:Play() g2:Play()
            "#,
        )
        .unwrap();
        assert!(s
            .eval::<bool>(
                "return keyed == true and missing == false and a1:GetTarget() == f.Glow \
                 and select('#', f:GetAnimationGroups()) == 1 and f:GetAnimationGroups() == g1 \
                 and select('#', child:GetAnimationGroups()) == 0"
            )
            .unwrap());
        s.tick(0.5);
        assert!(near(
            s.eval::<f64>("return f.Glow:GetAlpha()").unwrap(),
            0.5
        ));
        assert!(near(s.eval::<f64>("return f:GetAlpha()").unwrap(), 1.0));
        s.run("f:StopAnimating()").unwrap();
        assert!(s
            .eval::<bool>("return not g1:IsPlaying() and not g2:IsPlaying()")
            .unwrap());
        assert!(near(
            s.eval::<f64>("return f.Glow:GetAlpha()").unwrap(),
            1.0
        ));
        assert!(s
            .eval::<bool>(
                "a1:SetTargetName('StopHostGlow') local byName = a1:GetTarget() == StopHostGlow \
                 a1:SetTargetParent() return byName and a1:GetTarget() == f"
            )
            .unwrap());
    }

    /// A path keeps its control points in order.
    #[test]
    fn a_path_keeps_its_control_points_in_order() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<(i64, i64, i64, f64, String, String)>(
                r#"
                local g = CreateFrame("Frame"):CreateAnimationGroup()
                local p = g:CreateAnimation("Path")
                local first = p:CreateControlPoint()
                local second = p:CreateControlPoint()
                local pushed = p:CreateControlPoint(nil, nil, 1)
                second:SetOffset(3, 4)
                p:SetCurve("smooth")
                local a, b, c = p:GetControlPoints()
                local x = second:GetOffset()
                return (a == pushed and 1 or 0), first:GetOrder(), p:GetMaxOrder(), x,
                    p:GetCurve(), first:GetObjectType()
                "#
            )
            .unwrap(),
            (1, 2, 3, 3.0, "SMOOTH".into(), "ControlPoint".into())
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

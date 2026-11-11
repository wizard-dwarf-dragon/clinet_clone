//! ClassicAPI's `Profiling` group: the addon memory and script CPU getters addon managers and
//! performance tools read.
//!
//! **Nothing here is measured, and nothing claims to be.** The VM tags no allocation with the
//! addon that made it and keeps no per-function, per-frame or per-addon clock, so every figure is
//! the one the reference gives when it has not measured either: CPU time and call counts are `0`,
//! which is its answer whenever the `scriptProfile` CVar was `0` at UI load (the registered
//! default, and stored only here), and an addon's memory is `0`, its answer for an addon it has
//! no figure for. The one real number is `GetEventCPUUsage`'s second value, the count of events
//! dispatched, which the reference also keeps counting with profiling off.
//!
//! The functions exist so a caller that reads them unguarded keeps running, and they keep the
//! reference's argument checks so a wrong call fails in the same place.

use mlua::{Lua, Value};

use crate::script::model::Model;

const USAGE_MEMORY: &str = "Usage: GetAddOnMemoryUsage(index or \"name\")";
const USAGE_CPU: &str = "Usage: GetAddOnCPUUsage(index or \"name\")";
const USAGE_FUNCTION: &str = "Usage: GetFunctionCPUUsage(function [, includeSubroutines])";

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    // The two refreshes recount on the reference; there is nothing to recount.
    for name in ["UpdateAddOnMemoryUsage", "UpdateAddOnCPUUsage"] {
        g.set(name, lua.create_function(|_, ()| Ok(()))?)?;
    }
    // The key is checked as the stock addon verbs check it, so an index past the list raises.
    for (name, usage) in [
        ("GetAddOnMemoryUsage", USAGE_MEMORY),
        ("GetAddOnCPUUsage", USAGE_CPU),
    ] {
        g.set(
            name,
            lua.create_function(move |lua, key: Value| {
                crate::script::addon::key_names_loaded_addon(lua, &key, usage)?;
                Ok(0.0)
            })?,
        )?;
    }
    g.set(
        "GetFunctionCPUUsage",
        lua.create_function(|_, (func, _subroutines): (Value, Value)| match func {
            Value::Function(_) => Ok((0.0, 0)),
            _ => Err(mlua::Error::runtime(USAGE_FUNCTION)),
        })?,
    )?;
    g.set(
        "GetFrameCPUUsage",
        lua.create_function(|_, (_frame, _children): (Value, Value)| Ok((0.0, 0)))?,
    )?;
    g.set(
        "GetEventCPUUsage",
        lua.create_function(|lua, _event: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok((0.0, model.events_fired as f64))
        })?,
    )?;
    g.set("GetScriptCPUUsage", lua.create_function(|_, ()| Ok(0.0))?)?;
    g.set(
        "ResetCPUUsage",
        lua.create_function(|lua, ()| {
            lua.app_data_mut::<Model>()
                .expect("model app_data")
                .events_fired = 0;
            Ok(())
        })?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::raised;
    use crate::script::UiScript;

    #[test]
    fn cpu_figures_are_the_profiling_off_zeroes_and_the_event_count_is_real() {
        let mut s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<Vec<f64>>(
                "local f = function() end
                 local ms, calls = GetFunctionCPUUsage(f)
                 local fms, fcalls = GetFrameCPUUsage(CreateFrame('Frame'), false)
                 return { ms, calls, fms, fcalls, GetScriptCPUUsage(),
                          select('#', GetFunctionCPUUsage(f, false)),
                          select('#', UpdateAddOnCPUUsage()), select('#', ResetCPUUsage()) }"
            )
            .unwrap(),
            [0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0]
        );
        assert_eq!(
            raised(&s, "GetFunctionCPUUsage('print')"),
            "Usage: GetFunctionCPUUsage(function [, includeSubroutines])"
        );

        s.run("ResetCPUUsage()").unwrap();
        s.fire_event("PLAYER_ENTERING_WORLD", Vec::new());
        s.fire_event("BAG_UPDATE", Vec::new());
        assert_eq!(
            s.eval::<Vec<f64>>("return { GetEventCPUUsage() }").unwrap(),
            [0.0, 2.0]
        );
        assert_eq!(
            s.eval::<Vec<f64>>("ResetCPUUsage() return { GetEventCPUUsage('BAG_UPDATE') }")
                .unwrap(),
            [0.0, 0.0]
        );
    }

    #[test]
    fn addon_figures_are_zero_and_keep_the_stock_key_check() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<Vec<f64>>(
                "UpdateAddOnMemoryUsage()
                 return { GetAddOnMemoryUsage('NoSuchAddon'), GetAddOnCPUUsage('NoSuchAddon') }"
            )
            .unwrap(),
            [0.0, 0.0]
        );
        // No addon list has arrived, so every index is outside it.
        assert_eq!(
            raised(&s, "GetAddOnMemoryUsage(1)"),
            "AddOn index must be in the range of 1 to 0"
        );
        assert_eq!(
            raised(&s, "GetAddOnCPUUsage({})"),
            "Usage: GetAddOnCPUUsage(index or \"name\")"
        );
    }
}

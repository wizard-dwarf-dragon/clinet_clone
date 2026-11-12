//! ClassicAPI's widget methods that are not one family's: the geometry and protection getters
//! every region answers, the flags that are stored and read back, and the per-kind additions to
//! Button, EditBox, FontString, Font, Model, StatusBar, Texture and GameTooltip.
//!
//! Six Lua chunks hold what is a sum of methods the widget already answers:
//! `lua/widgets_region.lua`, `lua/widgets_flags.lua` and `lua/widgets_kinds.lua` for the methods,
//! `lua/widgets_intrinsic.lua` for the three-part scripts and the `EventFrame` family of frame
//! types, `lua/widgets_cooldown.lua` for the `Cooldown` type, and `lua/widgets_templates.lua` for
//! the templates 1.12's FrameXML lacks (`InsetFrameTemplate`, the scroll bars). They are loaded
//! here, not from `lua_half.rs`, because each is handed `W`: the method tables by class name,
//! which live in the registry and are no global, plus `W.fire`, which runs a widget's script the
//! way the engine runs it, `W.report` for a raise caught inside a script part, `W.types`, the
//! composed frame types `CreateFrame` consults for a type name the engine does not know, and
//! `W.templates`, the Lua-built templates it consults for a template name FrameXML does not
//! know. What needs the model is below, in Rust.
//!
//! **Real, and free for a frame that does not use it.** `SetMouseClickEnabled` and
//! `SetMouseMotionEnabled` split the mouse in the hit test itself (`script/pointer.rs`): a frame
//! taking one half sits in [`Model::mouse_halves`], and the hit test consults that map only while
//! it is non-empty. `SetHighlightColor` writes the colour the selection is drawn in.
//! `SetAnchorType` is `SetOwner`'s placement.
//!
//! **Stored only** — the setter keeps the value and the getter answers it, and nothing is drawn
//! or dispatched differently: `SetPropagateMouseClicks`/`Motion`, `SetUsingParentLevel`,
//! `SetDontSavePosition`, `SetAlphaGradient`, `SetClampRectInsets`,
//! `SetMotionScriptsWhileDisabled`, `SetDoBlend`, `SetKeepModelOnHide`, `SetAutoDress`,
//! `SetSheathed`, `SetCountInvisibleLetters`, `SetMaxLines`, `SetReverseFill`,
//! `SetRotatesTexture`, `SetFillStyle`, `SetVertexOffset`, and `SetGlow`, which only checks its
//! argument.

use mlua::{Lua, MultiValue, ObjectLike, Table, Value};

use crate::script::model::{Model, MouseHalf};
use crate::script::object::{decode_id, frame_handle_of};
use crate::script::region::{region_handle_of, region_wrapper};
use crate::script::{REG_FONTSTRING_METHODS, REG_FRAME_METHODS, REG_TEXTURE_METHODS};
use crate::widget::KindState;

/// The method tables the chunks write, by the class name they index `W` with.
const CLASSES: &[(&str, &str)] = &[
    ("Frame", REG_FRAME_METHODS),
    ("Texture", REG_TEXTURE_METHODS),
    ("FontString", REG_FONTSTRING_METHODS),
    ("Font", crate::script::font::REG_FONT_METHODS),
    ("Button", crate::script::button::REG_BUTTON_METHODS),
    (
        "CheckButton",
        crate::script::button::REG_CHECKBUTTON_METHODS,
    ),
    ("LootButton", crate::script::loot::REG_LOOTBUTTON_METHODS),
    ("EditBox", crate::script::editbox::REG_EDITBOX_METHODS),
    ("StatusBar", crate::script::statusbar::REG_STATUSBAR_METHODS),
    ("Model", crate::script::modelframe::REG_MODEL_METHODS),
    (
        "PlayerModel",
        crate::script::modelframe::REG_PLAYERMODEL_METHODS,
    ),
    (
        "DressUpModel",
        crate::script::dressup::REG_DRESSUPMODEL_METHODS,
    ),
    (
        "TabardModel",
        crate::script::tabard::REG_TABARDMODEL_METHODS,
    ),
    ("GameTooltip", crate::script::tooltip::REG_TOOLTIP_METHODS),
];

const CHUNKS: &[(&str, &str)] = &[
    (
        "benilla:classic_api/widgets_region.lua",
        include_str!("lua/widgets_region.lua"),
    ),
    (
        "benilla:classic_api/widgets_flags.lua",
        include_str!("lua/widgets_flags.lua"),
    ),
    (
        "benilla:classic_api/widgets_kinds.lua",
        include_str!("lua/widgets_kinds.lua"),
    ),
    (
        "benilla:classic_api/widgets_intrinsic.lua",
        include_str!("lua/widgets_intrinsic.lua"),
    ),
    (
        "benilla:classic_api/widgets_cooldown.lua",
        include_str!("lua/widgets_cooldown.lua"),
    ),
    (
        "benilla:classic_api/widgets_templates.lua",
        include_str!("lua/widgets_templates.lua"),
    ),
];

fn usage(this: &Table, signature: &str) -> mlua::Error {
    let name = this
        .call_method::<Option<String>>("GetName", ())
        .ok()
        .flatten()
        .unwrap_or_else(|| "<unnamed>".to_string());
    mlua::Error::runtime(format!("Usage: {name}:{signature}"))
}

fn number(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Integer(i)) => Some(*i as f64),
        Some(Value::Number(n)) => Some(*n),
        _ => None,
    }
}

fn truthy(v: Option<&Value>) -> bool {
    !matches!(v, None | Some(Value::Nil | Value::Boolean(false)))
}

/// Which halves of the mouse `h` takes, as `(click, motion)`.
fn mouse_halves(model: &Model, h: crate::widget::FrameHandle) -> (bool, bool) {
    if !model.arena.is_mouse_enabled(h) {
        return (false, false);
    }
    match model.mouse_halves.get(&h) {
        None => (true, true),
        Some(MouseHalf::Click) => (true, false),
        Some(MouseHalf::Motion) => (false, true),
    }
}

/// Write `(click, motion)` back: the arena's bit is on while either half is, and the map holds
/// the frame only while exactly one is.
fn set_mouse_halves(model: &mut Model, h: crate::widget::FrameHandle, click: bool, motion: bool) {
    model.arena.set_mouse_enabled(h, click || motion);
    match (click, motion) {
        (true, false) => {
            model.mouse_halves.insert(h, MouseHalf::Click);
        }
        (false, true) => {
            model.mouse_halves.insert(h, MouseHalf::Motion);
        }
        _ => {
            model.mouse_halves.remove(&h);
        }
    }
}

fn install_frame(lua: &Lua) -> mlua::Result<()> {
    let m: Table = lua.named_registry_value(REG_FRAME_METHODS)?;

    // IsDragging(): whether this frame is the one a StartMoving or StartSizing holds.
    m.set(
        "IsDragging",
        lua.create_function(|lua, this: Table| {
            let h = frame_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(crate::script::object::movable::is_dragging(&model, h))
        })?,
    )?;

    // The mouse in halves. A frame with clicks off is passed over by a press, which lands on
    // what is under it; a frame with motion off gets no OnEnter, OnLeave or tooltip hover.
    // EnableMouse writes both, and IsMouseEnabled answers only for a frame that takes both.
    m.set(
        "SetMouseClickEnabled",
        lua.create_function(|lua, args: MultiValue| {
            let all: Vec<Value> = args.into_iter().collect();
            let Some(Value::Table(this)) = all.first() else {
                return Err(mlua::Error::runtime("SetMouseClickEnabled: not a frame"));
            };
            // No argument is on, as the modern setter's default.
            let on = all.len() < 2 || truthy(all.get(1));
            let h = frame_handle_of(lua, this)?;
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let (_, motion) = mouse_halves(&model, h);
            set_mouse_halves(&mut model, h, on, motion);
            Ok(())
        })?,
    )?;
    m.set(
        "SetMouseMotionEnabled",
        lua.create_function(|lua, args: MultiValue| {
            let all: Vec<Value> = args.into_iter().collect();
            let Some(Value::Table(this)) = all.first() else {
                return Err(mlua::Error::runtime("SetMouseMotionEnabled: not a frame"));
            };
            let on = all.len() < 2 || truthy(all.get(1));
            let h = frame_handle_of(lua, this)?;
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let (click, _) = mouse_halves(&model, h);
            set_mouse_halves(&mut model, h, click, on);
            Ok(())
        })?,
    )?;
    m.set(
        "IsMouseClickEnabled",
        lua.create_function(|lua, this: Table| {
            let h = frame_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(mouse_halves(&model, h).0)
        })?,
    )?;
    m.set(
        "IsMouseMotionEnabled",
        lua.create_function(|lua, this: Table| {
            let h = frame_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(mouse_halves(&model, h).1)
        })?,
    )?;
    Ok(())
}

/// Run `f` over an EditBox's state; any other frame is an error.
fn with_box<T>(
    lua: &Lua,
    this: &Table,
    f: impl FnOnce(&mut crate::widget::EditBoxState) -> T,
) -> mlua::Result<T> {
    let h = frame_handle_of(lua, this)?;
    let mut model = lua.app_data_mut::<Model>().expect("model app_data");
    match model.arena.frame_mut(h).map(|fr| &mut fr.kind_state) {
        Some(KindState::EditBox(eb)) => Ok(f(eb)),
        _ => Err(mlua::Error::runtime("not an EditBox")),
    }
}

fn install_editbox(lua: &Lua) -> mlua::Result<()> {
    let m: Table = lua.named_registry_value(crate::script::editbox::REG_EDITBOX_METHODS)?;

    // GetCursorPosition(): the caret as a byte offset, the unit SetCursorPosition takes.
    m.set(
        "GetCursorPosition",
        lua.create_function(|lua, this: Table| with_box(lua, &this, |eb| eb.cursor as i64))?,
    )?;
    // GetUTF8CursorPosition(): the same caret counted in characters.
    m.set(
        "GetUTF8CursorPosition",
        lua.create_function(|lua, this: Table| {
            with_box(lua, &this, |eb| {
                let at = eb.cursor.min(eb.text.len());
                eb.text.char_indices().take_while(|(i, _)| *i < at).count() as i64
            })
        })?,
    )?;
    // ClearHighlightText(): the selection closes onto the caret; the text stays.
    m.set(
        "ClearHighlightText",
        lua.create_function(|lua, this: Table| {
            with_box(lua, &this, crate::widget::EditBoxState::collapse)
        })?,
    )?;
    // SetHighlightColor(r, g, b [, a]) / GetHighlightColor(): the colour the selection is drawn
    // in. Alpha is 1 when not given.
    m.set(
        "SetHighlightColor",
        lua.create_function(|lua, args: MultiValue| {
            let all: Vec<Value> = args.into_iter().collect();
            let Some(Value::Table(this)) = all.first() else {
                return Err(mlua::Error::runtime("SetHighlightColor: not an EditBox"));
            };
            let (Some(r), Some(g), Some(b)) =
                (number(all.get(1)), number(all.get(2)), number(all.get(3)))
            else {
                return Err(usage(this, "SetHighlightColor(r, g, b [, a])"));
            };
            let a = number(all.get(4)).unwrap_or(1.0);
            let unit = |x: f64| x.clamp(0.0, 1.0) as f32;
            with_box(lua, this, |eb| {
                eb.highlight_color = [unit(r), unit(g), unit(b), unit(a)];
            })
        })?,
    )?;
    m.set(
        "GetHighlightColor",
        lua.create_function(|lua, this: Table| {
            let c = with_box(lua, &this, |eb| eb.highlight_color)?;
            Ok((c[0], c[1], c[2], c[3]))
        })?,
    )?;
    Ok(())
}

fn install_regions(lua: &Lua) -> mlua::Result<()> {
    let tex: Table = lua.named_registry_value(REG_TEXTURE_METHODS)?;

    // GetNumMaskTextures() / GetMaskTexture([index]): the masks AddMaskTexture attached, in the
    // order they were attached. The chunk above these narrows both to leave out a SetMask mask.
    tex.set(
        "GetNumMaskTextures",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model.region_data.get(&rh).map_or(0, |d| d.masks.len()) as i64)
        })?,
    )?;
    tex.set(
        "GetMaskTexture",
        lua.create_function(|lua, (this, index): (Table, Option<f64>)| {
            let rh = region_handle_of(lua, &this)?;
            let index = index.unwrap_or(1.0);
            if index.is_nan() || index < 1.0 {
                return Ok(Value::Nil);
            }
            let id = {
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                let mask = model
                    .region_data
                    .get(&rh)
                    .and_then(|d| d.masks.get(index as usize - 1).copied());
                mask.map(|mh| model.region_id(mh))
            };
            match id {
                Some(id) => Ok(Value::Table(region_wrapper(lua, id)?)),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    // GetWrappedWidth(): the width of the text as it is laid out, wrapped in the string's own
    // width where it has one; GetStringWidth is the one-line width. 0 for no text.
    let fs: Table = lua.named_registry_value(REG_FONTSTRING_METHODS)?;
    fs.set(
        "GetWrappedWidth",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            Ok(crate::script::measure::current_measure(lua, rh).map_or(0.0, |m| m.w))
        })?,
    )?;
    Ok(())
}

fn install_tooltip(lua: &Lua) -> mlua::Result<()> {
    let m: Table = lua.named_registry_value(crate::script::tooltip::REG_TOOLTIP_METHODS)?;

    // SetAnchorType(anchorType [, xOffset [, yOffset]]): SetOwner's placement against the owner
    // the tooltip has. A tooltip with no owner keeps the type it had.
    m.set(
        "SetAnchorType",
        lua.create_function(|lua, args: MultiValue| {
            let all: Vec<Value> = args.into_iter().collect();
            let Some(Value::Table(this)) = all.first() else {
                return Err(mlua::Error::runtime("SetAnchorType: not a GameTooltip"));
            };
            let Some(Value::String(anchor)) = all.get(1) else {
                return Err(usage(
                    this,
                    "SetAnchorType(\"anchorType\" [, xOffset [, yOffset]])",
                ));
            };
            let anchor = anchor.to_string_lossy().to_string();
            let h = frame_handle_of(lua, this)?;
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let owner = match model.arena.frame(h).map(|f| &f.kind_state) {
                Some(KindState::Tooltip(t)) => t.owner,
                _ => return Err(mlua::Error::runtime("not a GameTooltip")),
            };
            let Some(owner) = owner else {
                return Ok(());
            };
            crate::script::tooltip::apply_anchor(
                lua,
                &mut model,
                h,
                owner,
                Some(anchor),
                number(all.get(2)).map(|x| x as f32),
                number(all.get(3)).map(|y| y as f32),
            )
        })?,
    )?;

    // GetMinimumWidth(): what SetMinimumWidth set, and a second value that is always nil.
    m.set(
        "GetMinimumWidth",
        lua.create_function(|lua, this: Table| {
            let h = frame_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            match model.arena.frame(h).map(|f| &f.kind_state) {
                Some(KindState::Tooltip(t)) => Ok((t.min_width, Value::Nil)),
                _ => Err(mlua::Error::runtime("not a GameTooltip")),
            }
        })?,
    )?;
    // GetPadding(): the padding in the layout's own unit, where SetPadding takes pixels: the
    // 1.12 layout measures a 768-pixel-high screen as 0.6, so a pixel is 1/1280 of a unit.
    m.set(
        "GetPadding",
        lua.create_function(|lua, this: Table| {
            let h = frame_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            match model.arena.frame(h).map(|f| &f.kind_state) {
                Some(KindState::Tooltip(t)) => Ok(f64::from(t.padding) * 0.6 / 768.0),
                _ => Err(mlua::Error::runtime("not a GameTooltip")),
            }
        })?,
    )?;
    Ok(())
}

/// Registry key of `HookScript`'s three-argument form: `hook(frame, scriptType, fn, bindingType)`
/// for the two intrinsic binding types, written in `lua/widgets_intrinsic.lua`.
pub(in crate::script) const REG_INTRINSIC_HOOK: &str = "__benilla_intrinsic_hook";

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    install_frame(lua)?;
    install_editbox(lua)?;
    install_regions(lua)?;
    install_tooltip(lua)?;

    let w = lua.create_table()?;
    for (class, key) in CLASSES {
        w.set(*class, lua.named_registry_value::<Table>(key)?)?;
    }
    // fire(widget, "OnScript", ...): the widget's script with `this` set, a raise recorded as a
    // failing handler's is. Nothing happens for a widget with no such script.
    w.set(
        "fire",
        lua.create_function(|lua, args: MultiValue| {
            let mut it = args.into_iter();
            let (Some(Value::Table(this)), Some(Value::String(script))) = (it.next(), it.next())
            else {
                return Ok(());
            };
            let id = decode_id(&this)?;
            let script = script.to_string_lossy().to_string();
            if let Err(e) =
                crate::script::event::fire_widget_handler(lua, id, &script, it.collect())
            {
                if let Some(mut model) = lua.app_data_mut::<Model>() {
                    model.record_script_error(e.to_string());
                }
            }
            Ok(())
        })?,
    )?;
    // report(err): a raise caught inside a script part, recorded as a failing handler's is.
    w.set(
        "report",
        lua.create_function(|lua, err: Value| {
            let text = match &err {
                Value::String(s) => s.to_string_lossy().to_string(),
                other => format!("{other:?}"),
            };
            if let Some(mut model) = lua.app_data_mut::<Model>() {
                model.record_script_error(text);
            }
            Ok(())
        })?,
    )?;
    w.set(
        "types",
        lua.named_registry_value::<Table>(crate::script::object::REG_COMPOSED_TYPES)?,
    )?;
    w.set(
        "templates",
        lua.named_registry_value::<Table>(crate::script::object::REG_LUA_TEMPLATES)?,
    )?;
    for (name, source) in CHUNKS {
        let install: mlua::Function = lua.load(*source).set_name(*name).call(())?;
        install.call::<()>(w.clone())?;
    }
    lua.set_named_registry_value(
        REG_INTRINSIC_HOOK,
        w.get::<mlua::Function>("intrinsicHook")?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::raised;
    use crate::script::UiScript;

    fn screen() -> UiScript {
        let mut s = UiScript::new().unwrap();
        s.set_screen_size(800.0, 600.0);
        s
    }

    #[test]
    fn the_rect_readers_answer_in_own_units_and_in_screen_units() {
        let mut s = screen();
        s.run(
            r#"F = CreateFrame("Frame", "RectProbe")
               F:SetScale(2)
               F:SetPoint("BOTTOMLEFT", 20, 40) F:SetWidth(100) F:SetHeight(50)
               T = F:CreateTexture(nil, "ARTWORK") T:SetAllPoints(F)
               Loose = CreateFrame("Frame") Loose:SetWidth(30) Loose:SetHeight(10)"#,
        )
        .unwrap();
        s.resolve();
        assert_eq!(
            s.eval::<(f64, f64)>("return F:GetUnscaledSize()").unwrap(),
            (100.0, 50.0)
        );
        assert_eq!(
            s.eval::<(f64, f64, f64, f64)>("return F:GetScaledRect()")
                .unwrap(),
            (40.0, 80.0, 200.0, 100.0)
        );
        // A leaf has no scale of its own and answers its owner's.
        assert_eq!(
            s.eval::<(f64, f64, f64, bool)>(
                "return T:GetScale(), T:GetEffectiveScale(), T:GetUnscaledWidth(), T:IsDragging()"
            )
            .unwrap(),
            (1.0, 2.0, 100.0, false)
        );
        // An unplaced region has no rect: nothing from the rect reader, the given size otherwise.
        assert!(s
            .eval::<bool>(
                "return F:IsRectValid() and not Loose:IsRectValid() \
                 and select('#', Loose:GetScaledRect()) == 0 \
                 and Loose:GetUnscaledWidth() == 30 and Loose:GetUnscaledHeight(true) == 10"
            )
            .unwrap());
    }

    #[test]
    fn the_anchor_edits_keep_the_order_and_the_targets_of_what_they_leave() {
        let s = screen();
        s.run(
            r#"P = CreateFrame("Frame", "AnchorParent") P:SetPoint("CENTER") P:SetWidth(200) P:SetHeight(200)
               F = CreateFrame("Frame", "AnchorProbe", P)
               F:SetPoint("TOPLEFT", P, "TOPLEFT", 4, -6)
               F:SetPoint("BOTTOMRIGHT", P, "CENTER", 10, 20)"#,
        )
        .unwrap();
        assert!(s
            .eval::<bool>(
                r#"local p, to, rp, x, y = F:GetPointByName("bottomright")
                   return p == "BOTTOMRIGHT" and to == P and rp == "CENTER" and x == 10 and y == 20
                      and select('#', F:GetPointByName("LEFT")) == 0"#
            )
            .unwrap());
        s.run("F:AdjustPointsOffset(1, -1)").unwrap();
        assert!(s
            .eval::<bool>(
                r#"local p, _, _, x, y = F:GetPoint(1)
                   local q, _, _, u, v = F:GetPoint(2)
                   return p == "TOPLEFT" and x == 5 and y == -7
                      and q == "BOTTOMRIGHT" and u == 11 and v == 19"#
            )
            .unwrap());
        s.run("F:ClearPointsOffset()").unwrap();
        assert!(s
            .eval::<bool>(
                r#"local _, to, rp, x, y = F:GetPoint(2)
                   return to == P and rp == "CENTER" and x == 0 and y == 0"#
            )
            .unwrap());
        s.run(r#"F:ClearPoint("TOPLEFT") F:ClearPoint("LEFT")"#)
            .unwrap();
        assert!(s
            .eval::<bool>(r#"return F:GetNumPoints() == 1 and F:GetPoint(1) == "BOTTOMRIGHT""#)
            .unwrap());
        assert_eq!(
            raised(&s, "F:ClearPoint(1)"),
            "Usage: AnchorProbe:ClearPoint(\"point\")"
        );
        assert_eq!(
            raised(&s, "F:GetPointByName()"),
            "Usage: AnchorProbe:GetPointByName(\"point\")"
        );
    }

    #[test]
    fn nothing_is_protected_and_every_attribute_may_change() {
        let s = screen();
        s.run(r#"F = CreateFrame("Frame") T = F:CreateTexture()"#)
            .unwrap();
        assert!(s
            .eval::<bool>(
                "local a, b = F:IsProtected() \
                 return a == nil and b == nil and select('#', F:IsProtected()) == 2 \
                 and F:CanChangeProtectedState() == 1 and T:CanChangeProtectedState() == 1 \
                 and F:CanChangeAttribute() == 1 and select('#', F:AllowAttributeChanges()) == 0"
            )
            .unwrap());
    }

    #[test]
    fn the_bounds_take_in_shown_children_and_the_hierarchy_greys_its_textures() {
        let mut s = screen();
        s.run(
            r#"F = CreateFrame("Frame", "BoundsProbe")
               F:SetPoint("BOTTOMLEFT", 100, 100) F:SetWidth(50) F:SetHeight(50)
               Art = F:CreateTexture(nil, "ARTWORK") Art:SetAllPoints(F)
               Kid = CreateFrame("Frame", nil, F)
               Kid:SetPoint("BOTTOMLEFT", F, "TOPRIGHT", 0, 0) Kid:SetWidth(30) Kid:SetHeight(20)
               KidArt = Kid:CreateTexture(nil, "ARTWORK") KidArt:SetAllPoints(Kid)
               Gone = CreateFrame("Frame", nil, F)
               Gone:SetPoint("BOTTOMLEFT", F, "TOPRIGHT", 500, 0) Gone:SetWidth(30) Gone:SetHeight(20)
               Gone:Hide()"#,
        )
        .unwrap();
        s.resolve();
        assert_eq!(
            s.eval::<(f64, f64, f64, f64)>("return F:GetBoundsRect()")
                .unwrap(),
            (100.0, 100.0, 80.0, 70.0)
        );
        s.run("F:DesaturateHierarchy(0.5, true)").unwrap();
        assert_eq!(
            s.eval::<(f64, f64)>("return Art:GetDesaturation(), KidArt:GetDesaturation()")
                .unwrap(),
            (0.0, 0.5)
        );
        s.run("F:DesaturateHierarchy(1)").unwrap();
        assert_eq!(s.eval::<f64>("return Art:GetDesaturation()").unwrap(), 1.0);
        assert_eq!(
            raised(&s, "F:DesaturateHierarchy()"),
            "Usage: BoundsProbe:DesaturateHierarchy(desaturation [, excludeRoot])"
        );
    }

    #[test]
    fn the_stored_flags_read_back_what_they_were_given() {
        let s = screen();
        s.run(
            r#"F = CreateFrame("Frame", "FlagProbe")
               B = CreateFrame("Button", nil, F)
               E = CreateFrame("EditBox", nil, F)
               Bar = CreateFrame("StatusBar", "FlagBar", F)
               T = F:CreateTexture()
               S = F:CreateFontString()
               D = CreateFrame("DressUpModel", nil, F)"#,
        )
        .unwrap();
        assert!(s
            .eval::<bool>(
                "return F:CanPropagateMouseClicks() == false and F:CanPropagateMouseMotion() == false \
                 and F:IsUsingParentLevel() == false and F:GetDontSavePosition() == nil \
                 and F:HasAlphaGradient() == false and B:GetMotionScriptsWhileDisabled() == false \
                 and E:IsCountInvisibleLetters() == false and S:GetMaxLines() == 0 \
                 and Bar:GetReverseFill() == false and Bar:GetRotatesTexture() == false \
                 and Bar:GetFillStyle() == 0 and D:GetAutoDress() == true \
                 and D:GetSheathed() == false and D:GetDoBlend() == false \
                 and D:GetKeepModelOnHide() == false"
            )
            .unwrap());
        s.run(
            r#"F:SetPropagateMouseClicks(true) F:SetPropagateMouseMotion(1) F:SetUsingParentLevel(true)
               F:SetDontSavePosition(true) F:SetAlphaGradient(0, { x = 1, y = 2 })
               F:SetClampRectInsets(1, -2, 3, -4)
               B:SetMotionScriptsWhileDisabled(true) E:SetCountInvisibleLetters(true)
               S:SetMaxLines(3) Bar:SetReverseFill(true) Bar:SetRotatesTexture(true)
               Bar:SetFillStyle("center") D:SetAutoDress(false) D:SetSheathed(true)
               D:SetDoBlend(true) D:SetKeepModelOnHide(true)
               T:SetVertexOffset(UPPER_RIGHT_VERTEX, 2, -3)"#,
        )
        .unwrap();
        assert!(s
            .eval::<bool>(
                "local l, r, t, b = F:GetClampRectInsets() \
                 local x, y = T:GetVertexOffset(3) \
                 local zx, zy = T:GetVertexOffset(LOWER_LEFT_VERTEX) \
                 return F:CanPropagateMouseClicks() == true and F:CanPropagateMouseMotion() == true \
                 and F:IsUsingParentLevel() == true and F:GetDontSavePosition() == 1 \
                 and F:HasAlphaGradient() == true and l == 1 and r == -2 and t == 3 and b == -4 \
                 and B:GetMotionScriptsWhileDisabled() == true and E:IsCountInvisibleLetters() == true \
                 and S:GetMaxLines() == 3 and Bar:GetReverseFill() == true \
                 and Bar:GetRotatesTexture() == true \
                 and Bar:GetFillStyle() == Enum.StatusBarFillStyle.Center \
                 and D:GetAutoDress() == false and D:GetSheathed() == true and D:GetDoBlend() == true \
                 and D:GetKeepModelOnHide() == true and x == 2 and y == -3 and zx == 0 and zy == 0"
            )
            .unwrap());
        s.run("F:ClearAlphaGradient() F:SetDontSavePosition(false) S:SetMaxLines(0)")
            .unwrap();
        assert!(s
            .eval::<bool>(
                "return F:HasAlphaGradient() == false and F:GetDontSavePosition() == nil \
                 and S:GetMaxLines() == 0"
            )
            .unwrap());
        assert_eq!(
            raised(&s, r#"Bar:SetFillStyle("sideways")"#),
            "Usage: FlagBar:SetFillStyle(fillStyle)"
        );
        assert_eq!(
            raised(&s, "F:SetAlphaGradient(2, {})"),
            "Usage: FlagProbe:SetAlphaGradient(index, gradient)"
        );
        assert_eq!(
            raised(&s, "F:SetClampRectInsets(1)"),
            "Usage: FlagProbe:SetClampRectInsets(left, right, top, bottom)"
        );
    }

    #[test]
    fn a_frame_with_clicks_off_lets_the_press_through_and_keeps_its_hover() {
        let mut s = screen();
        s.run(
            r#"log = {}
               Under = CreateFrame("Button", "Under")
               Under:SetPoint("BOTTOMLEFT", 0, 0) Under:SetWidth(800) Under:SetHeight(600)
               Under:SetScript("OnClick", function() table.insert(log, "click Under") end)
               Under:SetScript("OnEnter", function() table.insert(log, "enter Under") end)
               Over = CreateFrame("Frame", "Over")
               Over:SetFrameStrata("DIALOG")
               Over:SetPoint("BOTTOMLEFT", 0, 0) Over:SetWidth(800) Over:SetHeight(600)
               Over:EnableMouse(true)
               Over:SetScript("OnEnter", function() table.insert(log, "enter Over") end)
               Over:SetScript("OnMouseDown", function() table.insert(log, "down Over") end)
               Over:SetMouseClickEnabled(false)"#,
        )
        .unwrap();
        s.resolve();
        assert!(s
            .eval::<bool>(
                "return Over:IsMouseClickEnabled() == false and Over:IsMouseMotionEnabled() == true \
                 and Over:IsMouseEnabled() == nil and Under:IsMouseClickEnabled() == true"
            )
            .unwrap());
        s.mouse_move(400.0, 300.0);
        s.mouse_button(400.0, 300.0, "LeftButton", true);
        s.mouse_button(400.0, 300.0, "LeftButton", false);
        assert_eq!(
            s.eval::<String>("return table.concat(log, ', ')").unwrap(),
            "enter Over, click Under"
        );

        // The other half: motion off, clicks on.
        s.mouse_move(-10.0, -10.0);
        s.run("log = {} Over:SetMouseClickEnabled(true) Over:SetMouseMotionEnabled(false)")
            .unwrap();
        s.mouse_move(400.0, 300.0);
        s.mouse_button(400.0, 300.0, "LeftButton", true);
        s.mouse_button(400.0, 300.0, "LeftButton", false);
        assert_eq!(
            s.eval::<String>("return table.concat(log, ', ')").unwrap(),
            "enter Under, down Over"
        );

        // Both halves off is a frame with the mouse off, and EnableMouse ends a split.
        s.run("Over:SetMouseClickEnabled(false)").unwrap();
        assert!(s
            .eval::<bool>(
                "return Over:IsMouseEnabled() == nil and Over:IsMouseClickEnabled() == false \
                 and Over:IsMouseMotionEnabled() == false"
            )
            .unwrap());
        s.run("Over:SetMouseMotionEnabled(true) Over:EnableMouse(true)")
            .unwrap();
        assert!(s
            .eval::<bool>(
                "return Over:IsMouseEnabled() == 1 and Over:IsMouseClickEnabled() == true \
                 and Over:IsMouseMotionEnabled() == true"
            )
            .unwrap());
    }

    #[test]
    fn the_edit_box_answers_its_caret_its_selection_colour_and_its_enabled_flag() {
        let s = screen();
        s.run(
            r#"E = CreateFrame("EditBox", "BoxProbe")
               E:SetWidth(200) E:SetHeight(20)
               log = {}
               E:SetScript("OnEnable", function() table.insert(log, "on") end)
               E:SetScript("OnDisable", function() table.insert(log, "off") end)
               E:SetText("héllo") E:SetCursorPosition(3)"#,
        )
        .unwrap();
        assert!(s
            .eval::<bool>(
                "return E:GetCursorPosition() == 3 and E:GetUTF8CursorPosition() == 2 \
                 and E:HasText() == true and E:IsInIMECompositionMode() == false"
            )
            .unwrap());
        // The default selection colour, then a set one with its alpha defaulted.
        assert!(s
            .eval::<bool>(
                "local r, g, b, a = E:GetHighlightColor() \
                 return math.abs(r - 96 / 255) < 1e-6 and r == g and g == b and a == 1"
            )
            .unwrap());
        s.run("E:SetHighlightColor(1, 0.5, 0)").unwrap();
        assert_eq!(
            s.eval::<(f64, f64, f64, f64)>("return E:GetHighlightColor()")
                .unwrap(),
            (1.0, 0.5, 0.0, 1.0)
        );
        assert_eq!(
            raised(&s, "E:SetHighlightColor(1, 2)"),
            "Usage: BoxProbe:SetHighlightColor(r, g, b [, a])"
        );

        s.run("E:Disable() E:Disable()").unwrap();
        assert!(s.eval::<bool>("return E:IsEnabled() == false").unwrap());
        s.run("E:Enable()").unwrap();
        assert!(s.eval::<bool>("return E:IsEnabled() == true").unwrap());
        assert_eq!(
            s.eval::<String>("return table.concat(log, ' ')").unwrap(),
            "off off on"
        );
        s.run("E:SetEnabled(false)").unwrap();
        assert!(s.eval::<bool>("return E:IsEnabled() == false").unwrap());

        s.run(r#"E:SetText("") E:AddHistoryLine("one") E:ClearHistory()"#)
            .unwrap();
        assert!(s.eval::<bool>("return E:HasText() == false").unwrap());
    }

    #[test]
    fn a_selection_closes_onto_the_caret_and_the_text_stays() {
        let s = screen();
        s.run(
            r#"E = CreateFrame("EditBox") E:SetWidth(200) E:SetHeight(20)
               E:SetText("hello") E:HighlightText(0, 3) E:ClearHighlightText() E:Insert("X")"#,
        )
        .unwrap();
        // Nothing was selected when the insert ran, so nothing was replaced.
        assert_eq!(s.eval::<i64>("return string.len(E:GetText())").unwrap(), 6);
    }

    #[test]
    fn the_button_and_bar_and_texture_additions() {
        let s = screen();
        s.run(
            r#"F = CreateFrame("Frame", "KindProbe")
               B = CreateFrame("Button", "KindButton", F)
               B:SetFormattedText("%d of %s", 3, "five")
               Bar = CreateFrame("StatusBar", "KindBar", F)
               T = F:CreateTexture(nil, "ARTWORK")
               T:SetSpriteSheetCell(6, 2, 4)"#,
        )
        .unwrap();
        assert_eq!(s.eval::<String>("return B:GetText()").unwrap(), "3 of five");
        assert_eq!(
            raised(&s, "B:SetFormattedText({})"),
            "Usage: KindButton:SetFormattedText(\"format\"[, ...])"
        );
        // Cell 6 of a 2 by 4 grid is the second column of the second row.
        assert_eq!(
            s.eval::<(f64, f64, f64, f64)>(
                "local a, b, c, d, e, f, g, h = T:GetTexCoord() return a, b, g, h"
            )
            .unwrap(),
            (0.25, 0.5, 0.5, 1.0)
        );
        s.run("T:SetSpriteSheetCell(9, 2, 4) T:SetSpriteSheetCell(0, 2, 4)")
            .unwrap();
        assert_eq!(
            s.eval::<(f64, f64)>("local a, b = T:GetTexCoord() return a, b")
                .unwrap(),
            (0.25, 0.5)
        );

        // A bar with no bar texture ignores the desaturation pair and answers its zero.
        s.run("Bar:SetStatusBarDesaturated(true) Bar:SetStatusBarDesaturation(0.5)")
            .unwrap();
        assert!(s
            .eval::<bool>(
                "return Bar:IsStatusBarDesaturated() == false and Bar:GetStatusBarDesaturation() == 0 \
                 and Bar:GetStatusBarTexture() == nil"
            )
            .unwrap());
        s.run("Bar:SetColorFill(0, 0.8, 0)").unwrap();
        assert!(s
            .eval::<bool>(
                r#"local fill = Bar:GetStatusBarTexture()
                   return fill ~= nil and fill:GetDrawLayer() == "ARTWORK""#
            )
            .unwrap());
        s.run("Bar:SetStatusBarDesaturation(0.5)").unwrap();
        assert!(s
            .eval::<bool>(
                "return Bar:GetStatusBarDesaturation() == 0.5 and Bar:IsStatusBarDesaturated() == true"
            )
            .unwrap());
        s.run("Bar:SetStatusBarDesaturated(false)").unwrap();
        assert!(s
            .eval::<bool>("return Bar:IsStatusBarDesaturated() == false")
            .unwrap());
        assert_eq!(
            raised(&s, "Bar:SetColorFill(1)"),
            "Usage: KindBar:SetColorFill(r, g, b [, a])"
        );
    }

    #[test]
    fn the_mask_list_is_add_mask_textures_and_a_file_mask_is_apart_from_it() {
        let s = screen();
        s.run(
            r#"F = CreateFrame("Frame")
               T = F:CreateTexture(nil, "ARTWORK")
               M1 = F:CreateMaskTexture() M2 = F:CreateMaskTexture()
               T:AddMaskTexture(M1) T:AddMaskTexture(M2)"#,
        )
        .unwrap();
        assert!(s
            .eval::<bool>(
                "return T:GetNumMaskTextures() == 2 and T:GetMaskTexture() == M1 \
                 and T:GetMaskTexture(2) == M2 and T:GetMaskTexture(3) == nil"
            )
            .unwrap());
        s.run(r#"T:SetMask("Interface\\Masks\\Circle")"#).unwrap();
        assert!(s
            .eval::<bool>(
                "return T:GetNumMaskTextures() == 2 and T:GetMaskTexture(2) == M2 \
                 and T:GetMaskTexture(3) == nil"
            )
            .unwrap());
        s.run(r#"T:SetMask("") T:RemoveMaskTexture(M1)"#).unwrap();
        assert!(s
            .eval::<bool>("return T:GetNumMaskTextures() == 1 and T:GetMaskTexture(1) == M2")
            .unwrap());
    }

    #[test]
    fn the_font_height_pair_and_the_string_measures() {
        let s = screen();
        s.run(
            r#"F = CreateFrame("Frame", "TextProbe")
               S = F:CreateFontString("TextProbeString", "ARTWORK")
               Bare = F:CreateFontString("BareString", "ARTWORK")
               S:SetFont("Fonts\\FRIZQT__.TTF", 12)"#,
        )
        .unwrap();
        assert!(s
            .eval::<bool>(
                "return S:GetFontHeight() == 12 and S:GetLineHeight() == 12 \
                 and S:GetNumLines() == 0 and S:GetFieldSize() > 1e300 \
                 and S:GetWrappedWidth() == 0"
            )
            .unwrap());
        s.run("S:SetFontHeight(20) S:SetFontHeight(0) S:SetFontHeight(-3)")
            .unwrap();
        assert!(s
            .eval::<bool>(
                r#"local file, height = S:GetFont()
                   return height == 20 and file == "Fonts\\FRIZQT__.TTF""#
            )
            .unwrap());
        assert_eq!(
            raised(&s, "Bare:SetFontHeight(12)"),
            "BareString:SetFontHeight(): Font not set"
        );
        s.run(r#"S:SetText("one\ntwo\nthree")"#).unwrap();
        assert_eq!(s.eval::<i64>("return S:GetNumLines()").unwrap(), 3);
        assert!(s
            .eval::<bool>("return S:GetUnboundedStringWidth() == S:GetStringWidth()")
            .unwrap());
    }

    #[test]
    fn the_tooltip_moves_to_a_new_anchor_only_while_it_has_an_owner() {
        let mut s = screen();
        s.run(
            r#"Owner = CreateFrame("Frame", "TipOwner")
               Owner:SetPoint("CENTER") Owner:SetWidth(40) Owner:SetHeight(40)
               Tip = CreateFrame("GameTooltip", "TipProbe")
               Tip:SetAnchorType("ANCHOR_RIGHT")"#,
        )
        .unwrap();
        // No owner: the type it had stays.
        assert_eq!(
            s.eval::<String>("return Tip:GetAnchorType()").unwrap(),
            "ANCHOR_NONE"
        );
        s.run(r#"Tip:SetOwner(Owner, "ANCHOR_LEFT") Tip:SetAnchorType("ANCHOR_RIGHT", 10, 0)"#)
            .unwrap();
        s.resolve();
        assert!(s
            .eval::<bool>(
                r#"return Tip:GetAnchorType() == "ANCHOR_RIGHT" and Tip:GetOwner() == Owner"#
            )
            .unwrap());
        s.run(r#"Tip:SetAnchorType("ANCHOR_SIDEWAYS")"#).unwrap();
        assert_eq!(
            s.eval::<String>("return Tip:GetAnchorType()").unwrap(),
            "ANCHOR_LEFT"
        );
        assert_eq!(
            raised(&s, "Tip:SetAnchorType()"),
            "Usage: TipProbe:SetAnchorType(\"anchorType\" [, xOffset [, yOffset]])"
        );

        s.run("Tip:SetMinimumWidth(120) Tip:SetPadding(16)")
            .unwrap();
        assert!(s
            .eval::<bool>(
                "local w, second = Tip:GetMinimumWidth() \
                 return w == 120 and second == nil and select('#', Tip:GetMinimumWidth()) == 2 \
                 and math.abs(Tip:GetPadding() - 16 / 1280) < 1e-9"
            )
            .unwrap());
    }

    #[test]
    fn a_cooldown_counts_down_runs_its_script_once_and_hides_after_the_flash() {
        let mut s = screen();
        s.run(
            r#"Host = CreateFrame("Frame", "CdHost")
               Host:SetPoint("BOTTOMLEFT", 0, 0) Host:SetWidth(40) Host:SetHeight(40)
               CD = CreateFrame("Cooldown", "CdProbe", Host, "CooldownFrameTemplate")
               done = 0
               CD:SetScript("OnCooldownDone", function() done = done + 1 end)"#,
        )
        .unwrap();
        s.resolve();
        assert!(s
            .eval::<bool>(
                r#"return CD:GetObjectType() == "Cooldown" and CD:IsObjectType("Cooldown") == 1
                      and CD:IsObjectType("Frame") == 1 and CD:IsObjectType("Button") == nil
                      and CdProbe == CD and CD:IsShown() == nil and CD:GetParent() == Host
                      and CD:GetReverse() == false and CD:GetDrawEdge() == false
                      and CD:GetDrawSwipe() == true and CD:GetDrawBling() == true
                      and CD:GetHideCountdownNumbers() == false and CD:GetRotation() == 0
                      and CD:GetCountdownAbbrevThreshold() == 120
                      and CD:GetCountdownMillisecondsThreshold() == 0
                      and CD:GetMinimumCountdownDuration() == 2000
                      and CD:IsPaused() == false and CD:GetCountdownFormatter() == nil"#
            )
            .unwrap());
        s.run("t0 = GetTime() CD:SetCooldown(t0, 10, 2)").unwrap();
        assert!(s
            .eval::<bool>(
                "local start, duration = CD:GetCooldownTimes() \
                 return CD:IsShown() == 1 and start == t0 * 1000 and duration == 10000 \
                 and CD:GetCooldownDuration() == 10000 and CD:GetCooldownDisplayDuration() == 5000"
            )
            .unwrap());
        s.tick(4.0);
        assert!(s
            .eval::<bool>("return done == 0 and CD:IsShown() == 1")
            .unwrap());
        // The sweep ends: the script runs once and the values become the flash's.
        s.tick(6.5);
        s.tick(0.1);
        assert!(s
            .eval::<bool>(
                "local start, duration = CD:GetCooldownTimes() \
                 return done == 1 and CD:IsShown() == 1 and duration == 2000 \
                 and math.abs(start - (t0 + 10) * 1000) < 0.001"
            )
            .unwrap());
        // The flash lasts `modRate` seconds, then the frame hides itself.
        s.tick(2.0);
        s.tick(0.1);
        assert!(s
            .eval::<bool>("return done == 1 and CD:IsShown() == nil")
            .unwrap());
        assert!(s.take_errors().is_empty());
    }

    #[test]
    fn a_cleared_or_empty_cooldown_runs_no_script_and_a_paused_one_stands_still() {
        let mut s = screen();
        s.run(
            r#"CD = CreateFrame("Cooldown", "CdProbe")
               CD:SetPoint("BOTTOMLEFT", 0, 0) CD:SetWidth(40) CD:SetHeight(40)
               done = 0
               CD:HookScript("OnCooldownDone", function() done = done + 1 end)
               CD:SetCooldownDuration(5) CD:Clear()"#,
        )
        .unwrap();
        s.resolve();
        s.tick(6.0);
        assert!(s
            .eval::<bool>(
                "local start, duration = CD:GetCooldownTimes() \
                 return done == 0 and CD:IsShown() == nil and start == 0 and duration == 0"
            )
            .unwrap());
        s.run("CD:SetCooldown(GetTime(), 0)").unwrap();
        s.tick(1.0);
        assert!(s
            .eval::<bool>("return done == 0 and CD:IsShown() == nil")
            .unwrap());

        // Paused for longer than the cooldown: it has not ended, and it ends that much later.
        s.run("CD:SetCooldownFromExpirationTime(GetTime() + 4, 4) CD:Pause()")
            .unwrap();
        s.tick(10.0);
        s.tick(0.1);
        assert!(s
            .eval::<bool>(
                "local _, duration = CD:GetCooldownTimes() \
                 return done == 0 and CD:IsPaused() == true and CD:IsShown() == 1 and duration == 4000"
            )
            .unwrap());
        s.run("CD:Resume()").unwrap();
        s.tick(3.0);
        assert!(s.eval::<bool>("return done == 0").unwrap());
        s.tick(1.5);
        s.tick(0.1);
        assert!(s.eval::<bool>("return done == 1").unwrap());

        assert_eq!(
            raised(&s, "CD:SetCooldown(1)"),
            "Usage: CdProbe:SetCooldown(start, duration[, modRate])"
        );
        assert_eq!(
            raised(&s, "CD:SetSwipeColor(1, 1)"),
            "Usage: CdProbe:SetSwipeColor(r, g, b [, a])"
        );
        // Only a cooldown has the methods.
        assert!(s
            .eval::<bool>(r#"return CreateFrame("Frame").SetCooldown == nil"#)
            .unwrap());
        assert!(s.take_errors().is_empty());
    }

    #[test]
    fn the_cooldown_numbers_follow_the_cvar_and_the_thresholds() {
        let mut s = screen();
        s.run(
            r#"CD = CreateFrame("Cooldown")
               CD:SetPoint("BOTTOMLEFT", 0, 0) CD:SetWidth(40) CD:SetHeight(40)
               CD:SetCooldown(GetTime(), 200)
               Text = CD:GetCountdownFontString()"#,
        )
        .unwrap();
        s.resolve();
        s.tick(0.5);
        // Off until the CVar says otherwise.
        assert!(s
            .eval::<bool>(r#"return (Text:GetText() or "") == """#)
            .unwrap());
        s.run(r#"SetCVar("countdownForCooldowns", "1")"#).unwrap();
        s.tick(1.5);
        s.tick(0.1);
        // 200 s less about two: above the 120 s threshold, whole minutes, rounded up.
        assert_eq!(s.eval::<String>("return Text:GetText()").unwrap(), "4m");
        s.tick(100.0);
        s.tick(0.1);
        let text = s.eval::<String>("return Text:GetText()").unwrap();
        assert!(text == "1:38" || text == "1:39", "{text}");
        s.run("CD:SetCooldown(GetTime(), 30) CD:SetCountdownMillisecondsThreshold(100)")
            .unwrap();
        s.tick(0.25);
        let text = s.eval::<String>("return Text:GetText()").unwrap();
        assert!(text.starts_with("29.") && text.len() == 4, "{text}");
        // A cooldown no longer than the minimum shows none, and neither does a hidden count.
        s.run("CD:SetCooldown(GetTime(), 2)").unwrap();
        s.tick(0.25);
        assert_eq!(s.eval::<String>("return Text:GetText() or ''").unwrap(), "");
        s.run("CD:SetCooldown(GetTime(), 30) CD:SetHideCountdownNumbers(true)")
            .unwrap();
        s.tick(0.25);
        assert_eq!(s.eval::<String>("return Text:GetText() or ''").unwrap(), "");
        assert!(s.take_errors().is_empty());
    }

    #[test]
    fn an_intrinsic_part_runs_around_whatever_the_handler_becomes() {
        let mut s = screen();
        s.run(
            r#"log = {}
               F = CreateFrame("Frame", "PartProbe")
               F:SetScript("OnShow", function() table.insert(log, "handler") end)
               F:HookScript("OnShow", function() table.insert(log, "post") end,
                   LE_SCRIPT_BINDING_TYPE_INTRINSIC_POSTCALL)
               F:HookScript("OnShow", function() table.insert(log, "pre") end,
                   LE_SCRIPT_BINDING_TYPE_INTRINSIC_PRECALL)
               F:HookScript("OnShow", function() table.insert(log, "hook") end)
               F:Hide() F:Show()"#,
        )
        .unwrap();
        assert_eq!(
            s.eval::<String>("return table.concat(log, ' ')").unwrap(),
            "pre handler hook post"
        );
        // Without a handler the two parts still run, and `GetScript` answers each part.
        s.run(r#"log = {} F:SetScript("OnShow", nil) F:Hide() F:Show()"#)
            .unwrap();
        assert_eq!(
            s.eval::<String>("return table.concat(log, ' ')").unwrap(),
            "pre post"
        );
        assert!(s
            .eval::<bool>(
                r#"return F:GetScript("OnShow") == nil and F:GetScript("OnShow", 1) == nil
                      and type(F:GetScript("OnShow", 0)) == "function"
                      and type(F:GetScript("onshow", 2)) == "function"
                      and F:GetScript("OnHide", 0) == nil"#
            )
            .unwrap());
        // A raise in one part is reported and the others run.
        s.run(
            r#"log = {} F:SetScript("OnShow", function() error("handler broke") end)
               F:Hide() F:Show()"#,
        )
        .unwrap();
        assert_eq!(
            s.eval::<String>("return table.concat(log, ' ')").unwrap(),
            "pre post"
        );
        let errors = s.take_errors();
        assert!(
            errors.len() == 1 && errors[0].contains("handler broke"),
            "{errors:?}"
        );
        // A frame that was given no intrinsic part answers nothing for one.
        s.run(r#"G = CreateFrame("Frame") G:SetScript("OnShow", function() end)"#)
            .unwrap();
        assert!(s
            .eval::<bool>(
                r#"return G:GetScript("OnShow", 0) == nil and G:GetScript("OnShow", 2) == nil
                      and G:GetScript("OnShow", 1) == G:GetScript("OnShow")
                      and G:GetScript("OnShow") ~= nil"#
            )
            .unwrap());
    }

    #[test]
    fn the_event_types_send_their_scripts_as_callbacks() {
        let mut s = screen();
        s.run(
            r#"log = {}
               F = CreateFrame("EventFrame", "EvFrame")
               F:RegisterCallback("OnShow", function() table.insert(log, "cb show") end, F)
               F:RegisterCallback("OnHide", function() table.insert(log, "cb hide") end, F)
               F:SetScript("OnShow", function() table.insert(log, "handler show") end)
               F:Hide() F:Show()
               F:SetScript("OnShow", nil)
               F:Hide() F:Show()
               B = CreateFrame("EventButton", "EvButton", F)
               B:RegisterCallback("OnClick", function(owner, button)
                   table.insert(log, "cb click " .. button)
               end, B)
               B:Click()
               B:Disable() B:Click()"#,
        )
        .unwrap();
        assert_eq!(
            s.eval::<String>("return table.concat(log, ', ')").unwrap(),
            "cb hide, handler show, cb show, cb hide, cb show, cb click LeftButton"
        );
        assert!(s
            .eval::<bool>(
                r#"return F:GetObjectType() == "Frame" and B:GetObjectType() == "Button"
                      and EvFrame == F and B:GetParent() == F and F:IsMouseEnabled() == 1
                      and EventFrameMixin.Event.OnSizeChanged == "OnSizeChanged"
                      and CreateFrame("EventScrollFrame"):GetObjectType() == "ScrollFrame"
                      and CreateFrame("EventEditBox"):GetObjectType() == "EditBox"
                      and type(F:GetScript("OnShow", LE_SCRIPT_BINDING_TYPE_INTRINSIC_POSTCALL)) == "function""#
            )
            .unwrap());
        assert_eq!(
            raised(&s, r#"CreateFrame("NoSuchType")"#),
            "CreateFrame: unknown frame type 'NoSuchType'"
        );
        assert!(s.take_errors().is_empty());
    }

    /// `MinimalScrollBar` (one of the three names of the one bar) holds its position, sends
    /// `OnScroll` for a move the player makes and nothing for a position set from code, and its
    /// steppers stop at either end.
    #[test]
    fn the_minimal_scroll_bar_scrolls_and_reports_player_moves_alone() {
        let mut s = screen();
        s.run(
            r#"
            bar = CreateFrame("EventFrame", "CABar", UIParent, "MinimalScrollBar")
            bar:SetPoint("TOPLEFT", 100, -100)
            bar:SetHeight(200)
            heard = {}
            bar:RegisterCallback("OnScroll", function(_, p) table.insert(heard, p) end, bar)
            bar:SetVisibleExtentPercentage(0.5)
            bar:SetPanExtentPercentage(0.25)
            bar:SetScrollPercentage(0.5)
        "#,
        )
        .unwrap();
        s.resolve();
        assert_eq!(s.eval::<i64>("return table.getn(heard)").unwrap(), 0);
        s.run("bar:ScrollStepInDirection(1)").unwrap();
        assert_eq!(
            s.eval::<f64>("return heard[1]").unwrap(),
            0.75,
            "a step is the pan extent, and it is sent"
        );
        s.run("bar:ScrollStepInDirection(1) bar:ScrollStepInDirection(1)")
            .unwrap();
        assert_eq!(
            s.eval::<f64>("return bar:GetScrollPercentage()").unwrap(),
            1.0
        );
        assert_eq!(
            s.eval::<i64>("return table.getn(heard)").unwrap(),
            2,
            "a step that cannot move sends nothing"
        );
        assert!(s
            .eval::<bool>(
                "return bar:GetForwardStepper():IsEnabled() == 0 or not bar:GetForwardStepper():IsEnabled()"
            )
            .unwrap());
        // The thumb sits at the bottom of the track at 100 %.
        s.resolve();
        assert!(s
            .eval::<bool>(
                "local t, th = bar:GetTrack(), bar:GetThumb() return math.abs(th:GetBottom() - t:GetBottom()) < 0.5"
            )
            .unwrap());
        // The wheel steps it back; a scroll bar showing everything does not move at all.
        s.run(r#"bar:GetScript("OnMouseWheel")(bar, 1)"#).unwrap();
        assert_eq!(
            s.eval::<f64>("return bar:GetScrollPercentage()").unwrap(),
            0.75
        );
        s.run("bar:SetVisibleExtentPercentage(1) bar:ScrollStepInDirection(-1)")
            .unwrap();
        assert_eq!(
            s.eval::<f64>("return bar:GetScrollPercentage()").unwrap(),
            0.75
        );
        assert!(!s.eval::<bool>("return bar:HasScrollableExtent()").unwrap());
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    /// The Lua-built templates answer `CreateFrame` on any frame type, `C_XMLUtil` lists them,
    /// and a name nothing builds still raises.
    #[test]
    fn the_lua_built_templates_answer_create_frame_and_the_template_registry() {
        let s = screen();
        s.run(
            r#"
            inset = CreateFrame("Frame", "CAInset", UIParent, "InsetFrameTemplate")
            classic = CreateFrame("Frame", nil, UIParent, "WowClassicScrollBar")
        "#,
        )
        .unwrap();
        assert!(s
            .eval::<bool>(
                "return inset.Bg ~= nil and CAInsetBg == inset.Bg and inset.Bg:GetDrawLayer() == 'BACKGROUND'"
            )
            .unwrap());
        assert!(
            s.eval::<bool>("return classic.RegisterCallback ~= nil and classic.Track.Thumb ~= nil")
                .unwrap(),
            "a plain frame given the bar gets the callback registry it sends through"
        );
        assert!(s
            .eval::<bool>(
                "return C_XMLUtil.DoesTemplateExist('MinimalScrollBar') \
                 and C_XMLUtil.GetTemplateInfo('minimalscrollbar').type == 'EventFrame'"
            )
            .unwrap());
        assert!(s
            .run(r#"CreateFrame("Frame", nil, UIParent, "NoSuchTemplateAnywhere")"#)
            .is_err());
    }
}

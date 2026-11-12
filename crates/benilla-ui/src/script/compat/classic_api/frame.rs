//! ClassicAPI's `Frame` namespace: widget **methods**, not globals, so nothing here goes in a
//! `C_*` table. Each one is written straight into the class method table it belongs on
//! (`__benilla_frame_methods` and the two region leaves) — the per-kind metatables link those
//! tables rather than copying them (`script/object.rs`'s `frame_meta_for`: "a later write to a
//! table shows through"), so installing from `compat/` after the stock registrars have run lands
//! on every widget already made and every one made later.
//!
//! Two shapes, picked per method by what it needs:
//! - **delegating**, as a Lua chunk over the stock methods ([`DELEGATES`]): `GetSize` is
//!   `GetWidth, GetHeight` and nothing else, so composing the stock verbs reuses their own
//!   resolution exactly instead of duplicating it in Rust, where it could drift.
//! - **state-backed**, in Rust, where the answer is engine state no stock verb exposes.
//!
//! Not built, each for a stated reason rather than a guess (`docs/ADDON_COMPAT.md` carries the
//! same list):
//! - **Masks and atlases as render features**: a quad carries one texture and a UV rect
//!   (`ui_pass.rs`'s `UiQuad`/`UvRect`), with no mask slot. The mask verbs keep and answer the
//!   list (`lua/widgets_kinds.lua`) and draw nothing; `SetAtlas` resolves a name to a file and a
//!   UV rect through the stock verbs (`texture.rs`), so it needs no registry in the paint pass.
//! - The **secure-template** family (`RegisterStateDriver`, `UnregisterStateDriver`,
//!   `RegisterAttributeDriver`, `UnregisterAttributeDriver`, `RegisterUnitWatch`,
//!   `UnregisterUnitWatch`, `UnitWatchRegistered`, `SecureButton_GetAttribute`,
//!   `SecureButton_GetUnit`): modern WoW's restricted-execution subsystem, which 1.12 has no
//!   equivalent of at all. `SetAttribute`/`GetAttribute` below ARE built, because stripped of
//!   secure semantics they are a per-frame key/value store and that much is honest; the drivers
//!   that *watch* attributes and re-evaluate macro conditionals are the actual subsystem and are
//!   not. The conditional parser itself (`SecureCmdOptionParse`) and `GetClickFrame` are built,
//!   in `macro_run.rs` and `script/button.rs`.
//! - **`IsTruncated`** and the font string `SetRotation`/`GetRotation`: the first needs a
//!   per-line layout fact the host measurer is not asked for (`script/measure.rs` answers a
//!   whole-string width and height through one `TextMeasure` hook), the second a turn the text
//!   pass does not have. The other line getters are answered from the whole-string measure in
//!   `lua/widgets_kinds.lua`.

use mlua::{Lua, MultiValue, ObjectLike, Table, Value};

use crate::script::object::frame_handle_of;
use crate::script::{
    Model, ScriptValue, REG_FONTSTRING_METHODS, REG_FRAME_METHODS, REG_TEXTURE_METHODS,
};

/// The methods that are a pure composition of stock verbs, as one Lua chunk per table family. The
/// chunk is called with the method table, so it writes the same table the stock registrars did.
///
/// `GetRect` answers `left, bottom, width, height`, the modern order, from the four stock getters.
/// `SetSize`/`GetSize` are the width/height pair. A region (Texture, FontString) gets the geometry
/// four; `SetShown` is Frame-only (a region has no `Show`/`Hide` of its own on the shared table),
/// and `SetFormattedText` FontString-only.
const GEOMETRY_DELEGATES: &str = r#"
return function(m)
function m.GetSize(self) return self:GetWidth(), self:GetHeight() end
function m.SetSize(self, w, h) self:SetWidth(w) self:SetHeight(h) end
function m.GetRect(self)
    return self:GetLeft(), self:GetBottom(), self:GetWidth(), self:GetHeight()
end
end
"#;

/// `IsMouseOver([top, bottom, left, right])`: whether the cursor is inside this widget's rect,
/// with optional per-edge slack.
///
/// 1.12 has the *computation* and not the method: FrameXML's own `MouseIsOver(region, …)`
/// (`UIParent.lua`) is exactly this body, and 2.0 moved it onto the widget. So this is a method
/// spelling of a function the player's own chain already defines, written out here rather than
/// forwarded to it because the argument *order* differs — `MouseIsOver` takes the region first and
/// this does not — and because a frame may be asked before `UIParent.lua` has run.
///
/// Goes on all three tables: 2.0 put it on Region, so a Texture answers it too, and the body reads
/// nothing a region lacks.
///
/// Returns false rather than nil for an unresolved widget, because every caller treats it as a
/// boolean and the reference's own answer for a region with no rect is the same "no".
const MOUSE_OVER_DELEGATES: &str = r#"
return function(m)
function m.IsMouseOver(self, top, bottom, left, right)
    local l, r, t, b = self:GetLeft(), self:GetRight(), self:GetTop(), self:GetBottom()
    if not l or not r or not t or not b then return false end
    local scale = self:GetEffectiveScale()
    if not scale or scale == 0 then return false end
    local x, y = GetCursorPosition()
    x, y = x / scale, y / scale
    l = l + (left or 0)
    r = r + (right or 0)
    t = t + (top or 0)
    b = b + (bottom or 0)
    return y > b and y < t and x > l and x < r
end
end
"#;

/// `SetShown` over the stock `Show`/`Hide` pair. `script/object/frame_state.rs` notes the reference
/// registers no `SetShown` at all, which is exactly why ClassicAPI backports it.
///
/// Goes on **all three** method tables, not just Frame's. A region has `Show`/`Hide` of its own to
/// compose from: `script::REGION_LEAF_SHARED` registers the visibility four onto each leaf
/// separately (Texture `0x79b580`, FontString `0x79cb70`) rather than hoisting them to the Region
/// map, exactly as the reference does. pfUI depends on the region arm — `f.group:SetShown(...)` on
/// a FontString (`api/unitframes.lua:582`), its raid-group label.
const SHOWN_DELEGATES: &str = r#"
return function(m)
function m.SetShown(self, shown)
    if shown then self:Show() else self:Hide() end
end
end
"#;

/// Goes on all three tables: `GetDebugName([preferParentKey])` is the era's "what is this frame
/// called" for logs and error messages, and it answers for an **unnamed** frame too, which
/// `GetName` cannot. An addon that keeps a list of frames and reports on them reaches for it
/// precisely because some of them have no name — `Cinematic/Frames.lua:3734` is
/// `entry.name or entry.frame:GetDebugName()`.
///
/// A named widget answers its name. An unnamed one answers its parent's debug name, a dot, and
/// the key the parent's table holds it under — frames here are plain tables, so a
/// `parent.icon = tex` is visible — or, with no such key, the widget's own identity in hex, which
/// is this client's stand-in for the address the era prints there. An unnamed widget with no
/// parent answers the empty string. With `preferParentKey` the keyed form is tried before the
/// global name at every level.
const DEBUG_NAME_DELEGATES: &str = r#"
return function(m)
local function identity(self)
    local _, _, hex = string.find(tostring(rawget(self, 0)), "0x0*(%x+)")
    return string.lower(hex or "0")
end
function m.GetDebugName(self, preferParentKey)
    local name = self:GetName()
    if name and not preferParentKey then return name end
    local parent = self.GetParent and self:GetParent()
    if not parent then return name or "" end
    local key
    for k, value in pairs(parent) do
        if value == self and type(k) == "string" then key = k break end
    end
    if not key then
        if name then return name end
        key = identity(self)
    end
    local base = parent.GetDebugName and parent:GetDebugName(preferParentKey) or parent:GetName() or ""
    return base .. "." .. key
end
end
"#;

/// Texture-only: `SetColorTexture(r, g, b[, a])` is the modern name for `SetTexture`'s colour arm,
/// which 1.12 already has (`0x770360` makes the 8x8 solid surface, and our `region/paint.rs` arm
/// defaults the alpha to 1 exactly as it does). Retail split the two spellings when `SetTexture`
/// stopped taking a colour; every Era-era addon writes the new one, and both of the addons being
/// ported here are blocked on it — `Cinematic/Options.lua:701` paints its list border with it, and
/// OpenMapClassic its map chrome.
const TEXTURE_DELEGATES: &str = r#"
return function(m)
function m.SetColorTexture(self, r, g, b, a)
    self:SetTexture(r, g, b, a)
end
end
"#;

/// Button-only: `SetEnabled(enabled)` over 1.12's own `Enable`/`Disable` pair (`0x780160`,
/// `0x7801b0`), which retail replaced with the one setter. Every later-era addon writes the
/// setter, and writes it **unguarded** on its own controls even where it guards on someone
/// else's: `Cinematic/Options.lua:4176` is a tick's own `Refresh`, greying it when a rule owns
/// the row. The raise there unwound `RefreshOptions` → `SettingsChanged` → `SetProfile` →
/// `Welcome.lua:43`, so picking a profile from the addon's welcome window applied the profile and
/// then abandoned the panel refresh, with the traceback in chat.
///
/// Button's table only. A CheckButton reaches it down the same chain the stock pair travels
/// (`object.rs`: CheckButton → Button), and a Slider answers none of the trio on purpose
/// (`tests/slider.rs`) — addons duck-type on it to tell a control from a bar, so a Slider must
/// not start answering this either.
const ENABLED_DELEGATES: &str = r#"
return function(m)
function m.SetEnabled(self, enabled)
    if enabled then self:Enable() else self:Disable() end
end
end
"#;

/// EditBox-only: the same setter for a box, which 1.12 gives no enabled state at all — there is
/// no `Enable`/`Disable` pair on `REG_EDITBOX_METHODS` to compose, because the reference has
/// none. What a disabled box *is* for a caller is a box that takes no input, so that is what this
/// writes: the mouse and keyboard the frame already owns, plus dropping focus on the way down so
/// a box disabled while being typed into does not keep the caret.
///
/// Deviation, stated rather than faked: retail also greys the text through the box's disabled
/// font, and 1.12's EditBox has no such slot, so a disabled box here reads as live and simply
/// refuses input. `Cinematic/Options.lua:1629` is the call that needs it — the ignore-list page's
/// entry box, greyed with its Add button when the feature above it is off.
const EDITBOX_ENABLED_DELEGATES: &str = r#"
return function(m)
function m.SetEnabled(self, enabled)
    self:EnableMouse(enabled and true or false)
    self:EnableKeyboard(enabled and true or false)
    if not enabled then self:ClearFocus() end
end
end
"#;

/// FontString-only: `SetFormattedText` is `SetText(format(...))`. 1.12's `string.format` is the
/// `format` global here, as `lua50.rs` leaves it.
const FONTSTRING_DELEGATES: &str = r#"
return function(m)
function m.SetFormattedText(self, fmt, ...)
    self:SetText(format(fmt, unpack(arg)))
end
end
"#;

/// An attribute value as the click dispatch's mirror keeps it ([`Model::frame_attributes`]): the
/// four scalar kinds, and a **widget** table as its arena id — `SecureActionButtonTemplate`'s
/// `clickbutton` is routinely a frame rather than a name (`Cinematic/MenuWheel.lua` sets it that
/// way). Anything else is `Nil` here and lives only in the Lua-side row, which is the store
/// `GetAttribute` reads.
fn attribute_value(lua: &Lua, v: &Value) -> ScriptValue {
    match v {
        Value::Boolean(b) => ScriptValue::Bool(*b),
        Value::Integer(i) => ScriptValue::Int(*i),
        Value::Number(n) => ScriptValue::Number(*n),
        Value::String(s) => s
            .to_str()
            .map(|s| ScriptValue::Str(s.to_string()))
            .unwrap_or(ScriptValue::Nil),
        Value::Table(t) => crate::script::object::frame_handle_of(lua, t)
            .ok()
            .map(|h| {
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                ScriptValue::Frame(model.frame_id(h))
            })
            .unwrap_or(ScriptValue::Nil),
        _ => ScriptValue::Nil,
    }
}

/// Registry table of the attribute rows: frame id → `{ lowercased name = value }`. The Lua side
/// is the store, because an attribute may be any Lua value; [`Model::frame_attributes`] mirrors
/// the scalar ones for the click dispatch, which reads them with no VM call.
const REG_ATTRIBUTES: &str = "__benilla_frame_attributes";

/// The `self` of a method written over a raw argument list.
fn widget_arg(v: Option<Value>) -> mlua::Result<Table> {
    match v {
        Some(Value::Table(t)) => Ok(t),
        _ => Err(mlua::Error::RuntimeError(
            "Attempt to find 'this' in non-table object (used '.' instead of ':' ?)".into(),
        )),
    }
}

/// `Usage: <name>:<signature>`, the frame named the way its own `GetName` answers.
fn usage(this: &Table, signature: &str) -> mlua::Error {
    let name = this
        .call_method::<Option<String>>("GetName", ())
        .ok()
        .flatten()
        .unwrap_or_else(|| "<unnamed>".to_string());
    mlua::Error::RuntimeError(format!("Usage: {name}:{signature}"))
}

/// An attribute name as the store keys it: a string or number, lowercased.
fn attribute_name(lua: &Lua, v: &Value) -> Option<String> {
    match v {
        Value::String(_) | Value::Integer(_) | Value::Number(_) => lua
            .coerce_string(v.clone())
            .ok()
            .flatten()
            .and_then(|s| s.to_str().ok().map(|s| s.to_lowercase())),
        _ => None,
    }
}

/// One frame's attribute row, made on demand when `create` is set.
fn attribute_row(
    lua: &Lua,
    h: crate::widget::FrameHandle,
    create: bool,
) -> mlua::Result<Option<Table>> {
    let id = lua
        .app_data_mut::<Model>()
        .expect("model app_data")
        .frame_id(h);
    let rows: Table = lua.named_registry_value(REG_ATTRIBUTES)?;
    match rows.raw_get::<Value>(id)? {
        Value::Table(row) => Ok(Some(row)),
        _ if create => {
            let row = lua.create_table()?;
            rows.raw_set(id, row.clone())?;
            Ok(Some(row))
        }
        _ => Ok(None),
    }
}

/// `SetAttribute` and `SetAttributeNoHandler`: write the value, mirror it for the click dispatch,
/// and with `fire` run the frame's `OnAttributeChanged(self, name, value)` afterwards. A value
/// left out altogether is a usage error, where an explicit nil clears the attribute.
///
/// A string `unit` also mouse-enables the frame: the attribute is what makes a bare frame a unit
/// frame, and one that cannot be hovered or clicked is not one.
fn set_attribute(lua: &Lua, args: MultiValue, fire: bool) -> mlua::Result<()> {
    let verb = if fire {
        "SetAttribute(\"name\", value)"
    } else {
        "SetAttributeNoHandler(\"name\", value)"
    };
    let mut it = args.into_iter();
    let this = widget_arg(it.next())?;
    let h = frame_handle_of(lua, &this)?;
    let (Some(name), Some(value)) = (it.next().and_then(|v| attribute_name(lua, &v)), it.next())
    else {
        return Err(usage(&this, verb));
    };
    let Some(row) = attribute_row(lua, h, true)? else {
        return Ok(());
    };
    row.raw_set(name.as_str(), value.clone())?;
    let mirrored = attribute_value(lua, &value);
    let id = {
        let mut model = lua.app_data_mut::<Model>().expect("model app_data");
        let attrs = model.frame_attributes.entry(h).or_default();
        if matches!(mirrored, ScriptValue::Nil) {
            attrs.remove(&name);
        } else {
            attrs.insert(name.clone(), mirrored);
        }
        model.frame_id(h)
    };
    if name == "unit" && matches!(value, Value::String(_)) {
        this.call_method::<()>("EnableMouse", true)?;
    }
    if fire {
        let name = Value::String(lua.create_string(&name)?);
        if let Err(e) = crate::script::event::fire_widget_handler(
            lua,
            id,
            "OnAttributeChanged",
            vec![name, value],
        ) {
            lua.app_data_mut::<Model>()
                .expect("model app_data")
                .record_script_error(e.to_string());
        }
    }
    Ok(())
}

/// Run one delegate chunk against one method table. The chunk returns a function rather than
/// reading `...`: this VM is the 1.12 client's Lua 5.0 (`script/lua50.rs`), where `...` is a
/// parameter-list token and never an expression.
pub(super) fn delegate(lua: &Lua, key: &str, chunk: &str) -> mlua::Result<()> {
    let m: Table = lua.named_registry_value(key)?;
    let install: mlua::Function = lua.load(chunk).call(())?;
    install.call::<()>(m)
}

/// `HookScript(scriptType, handler)`: the widget-script sibling of `hooksecurefunc`. Chains over
/// whatever `GetScript` answers, through the widget's own `SetScript`, so the stock script plumbing
/// (`object/events_regions.rs`) stays the single owner of what a script *is* — this only composes
/// two handlers into one. With no handler set, it is a plain `SetScript`.
///
/// A hook that errors does not stop the one it wrapped: the error is recorded the way a failing
/// handler's is. Chaining twice runs both, in install order.
///
/// Bad arguments raise `Usage: <name>:HookScript("type", function)`, and a script name the widget
/// does not have raises `<name> doesn't have a "<type>" script`. A third argument of
/// `LE_SCRIPT_BINDING_TYPE_INTRINSIC_PRECALL` or `…_POSTCALL` adds the function to that intrinsic
/// part instead (`lua/widgets_intrinsic.lua`), where it runs whatever the handler becomes.
fn hook_script(lua: &Lua, args: MultiValue) -> mlua::Result<()> {
    let mut it = args.into_iter();
    let this = widget_arg(it.next())?;
    let (name, hook) = match (it.next(), it.next()) {
        (Some(Value::String(name)), Some(Value::Function(hook))) => {
            (name.to_string_lossy().to_string(), hook)
        }
        _ => return Err(usage(&this, "HookScript(\"type\", function)")),
    };
    let binding = match it.next() {
        Some(Value::Integer(n)) => Some(n),
        Some(Value::Number(n)) => Some(n as i64),
        _ => None,
    };
    if !crate::script::SCRIPT_KINDS
        .iter()
        .any(|k| k.eq_ignore_ascii_case(&name))
    {
        let who = this
            .call_method::<Option<String>>("GetName", ())
            .ok()
            .flatten()
            .unwrap_or_else(|| "<unnamed>".to_string());
        return Err(mlua::Error::RuntimeError(format!(
            "{who} doesn't have a \"{name}\" script"
        )));
    }
    // An intrinsic part: the precall (0) or the postcall (2). The handler part (1) is the
    // two-argument form.
    if let Some(binding @ (0 | 2)) = binding {
        let bind: mlua::Function = lua.named_registry_value(super::widgets::REG_INTRINSIC_HOOK)?;
        return bind.call((this, name, hook, binding));
    }
    let get: mlua::Function = this.get("GetScript")?;
    let set: mlua::Function = this.get("SetScript")?;
    let existing: Value = get.call((this.clone(), name.clone()))?;
    let combined = match existing {
        Value::Function(old) => {
            let old = lua.create_registry_value(old)?;
            let hook = lua.create_registry_value(hook)?;
            lua.create_function(move |lua, args: MultiValue| {
                let old: mlua::Function = lua.registry_value(&old)?;
                let hook: mlua::Function = lua.registry_value(&hook)?;
                // The handler that was already there keeps its own error behaviour.
                old.call::<()>(args.clone())?;
                if let Err(e) = hook.call::<()>(args) {
                    lua.app_data_mut::<Model>()
                        .expect("model app_data")
                        .record_script_error(e.to_string());
                }
                Ok(())
            })?
        }
        // Nothing to chain over.
        _ => hook,
    };
    set.call((this, name, combined))
}

/// Install everything onto the three method tables.
pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    for key in [
        REG_FRAME_METHODS,
        REG_TEXTURE_METHODS,
        REG_FONTSTRING_METHODS,
    ] {
        delegate(lua, key, GEOMETRY_DELEGATES)?;
        delegate(lua, key, SHOWN_DELEGATES)?;
        delegate(lua, key, MOUSE_OVER_DELEGATES)?;
        delegate(lua, key, DEBUG_NAME_DELEGATES)?;
    }
    delegate(lua, REG_TEXTURE_METHODS, TEXTURE_DELEGATES)?;
    delegate(lua, REG_FONTSTRING_METHODS, FONTSTRING_DELEGATES)?;
    delegate(
        lua,
        crate::script::button::REG_BUTTON_METHODS,
        ENABLED_DELEGATES,
    )?;
    delegate(
        lua,
        crate::script::editbox::REG_EDITBOX_METHODS,
        EDITBOX_ENABLED_DELEGATES,
    )?;

    // `GetStringHeight()`: the laid-out height of the current text — wrapped to the declared
    // width, so a three-line paragraph answers three lines tall, where the font's own height
    // would answer one. Measured inline exactly as the stock `GetStringWidth` is
    // (`script/measure::current_measure`, which both read), and 0 before the host has answered
    // for this text, never the previous string's height.
    //
    // 1.12 registers no such method at all (`script/button.rs`: `0x782390` reads the label's
    // height instead), and that absence is load-bearing for AceGUI-3.0, which calls it
    // **unguarded**: `AceGUIWidget-Label.lua:54` is `height = label:GetStringHeight()` and
    // `AceGUIWidget-CheckBox.lua:90,210` is `self:SetHeight(28 + self.desc:GetStringHeight())`.
    // Without it every Ace options panel on this install draws its labels and checkbox
    // descriptions at the library's own "avoid zero-height labels" fallback of **1 pixel** — the
    // whole of an options panel's prose, invisible. AI_VoiceOver's is the one that was reported.
    {
        let fs: Table = lua.named_registry_value(REG_FONTSTRING_METHODS)?;
        fs.set(
            "GetStringHeight",
            lua.create_function(|lua, this: Table| {
                let rh = crate::script::region::region_handle_of(lua, &this)?;
                Ok(crate::script::measure::current_measure(lua, rh)
                    .map(|m| m.h)
                    .unwrap_or(0.0))
            })?,
        )?;

        // `SetWordWrap(on)` / `CanWordWrap()`: 3.x's switch for whether a FontString wraps at all.
        // 1.12's own `SetNonSpaceWrap` is a different question (where a wrap may fall, not whether
        // one happens), so there is nothing to spell this as.
        //
        // **Stored, not applied**, on the same footing as `SetSpacing` and for the same stated
        // reason: this client's text layout wraps to the declared width unconditionally and has no
        // one-line-and-clip mode for the flag to drive, so honouring it would be inventing a
        // layout mode, while answering nothing costs an addon its whole build —
        // `Cinematic/Options.lua:4130` calls it on a label and aborted the options panel there.
        // The pair round-trips, so a caller that reads back what it wrote gets its own answer.
        fs.set(
            "SetWordWrap",
            lua.create_function(|lua, args: MultiValue| {
                let mut it = args.into_iter();
                let this = widget_arg(it.next())?;
                let on = it.next();
                let rh = crate::script::region::region_handle_of(lua, &this)?;
                // Left out, the argument means "wrap"; an explicit nil or false turns it off.
                let on = !matches!(on, Some(Value::Nil) | Some(Value::Boolean(false)));
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                model.region_data.entry(rh).or_default().word_wrap = Some(on);
                Ok(())
            })?,
        )?;
        fs.set(
            "CanWordWrap",
            lua.create_function(|lua, this: Table| {
                let rh = crate::script::region::region_handle_of(lua, &this)?;
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                let on = model
                    .region_data
                    .get(&rh)
                    .and_then(|d| d.word_wrap)
                    .unwrap_or(true);
                Ok(crate::script::binding_abi::flag(on))
            })?,
        )?;
    }

    let m: Table = lua.named_registry_value(REG_FRAME_METHODS)?;

    m.set("HookScript", lua.create_function(hook_script)?)?;

    // `CreateMaskTexture(name, layer, template, subLayer)`: a Texture that shapes other regions
    // through `Texture:AddMaskTexture` and never draws itself (`region/paint.rs` has the pair, and
    // `RegionData::is_mask` the skip).
    //
    // 1.12 has no masking and therefore no mask region. It is built because a seamless map is
    // nothing but masking — a zone's rectangular parchment cut to the zone's coastline — and
    // because the method is called **unguarded** where it is used (`Map/Close.lua:159` builds the
    // continent land mask before any texture can ask for it).
    //
    // Built over the stock `CreateTexture` on this same table rather than beside it, so a mask is
    // an ordinary Texture in every other respect: the callers set its art, size and anchors with
    // the ordinary methods, and its *rect* is what the mask covers. `subLayer` is accepted and
    // ignored for the same reason the draw layer is read at all — a mask is never drawn, so
    // neither places it.
    m.set(
        "CreateMaskTexture",
        lua.create_function(
            |lua, (this, name, layer, template, _sub): (Table, Value, Value, Value, Value)| {
                let create: mlua::Function = this.get("CreateTexture")?;
                let wrapper: Table = create.call((this, name, layer, template))?;
                let rh = crate::script::region::region_handle_of(lua, &wrapper)?;
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                model.region_data.entry(rh).or_default().is_mask = true;
                Ok(wrapper)
            },
        )?,
    )?;

    // `EditBox:HasFocus()` and `EditBox:SetCursorPosition(n)`, both **beyond 1.12**: its EditBox
    // table has `SetFocus`/`ClearFocus` and no getter, and no cursor setter at all
    // (`script/editbox/methods.rs` says so where the getter would be), so an addon of that era
    // keeps its own flag and never moves the caret from Lua.
    //
    // Both are built because both are called unguarded on this install's own libraries' widgets:
    // `HasFocus` decides whether a dropped autocomplete list closes (`Map/Nav.lua:374`, inside an
    // `OnEditFocusLost` callback, so a nil method raises every time a search box loses focus), and
    // `SetCursorPosition(0)` scrolls a long read-only link box back to its start after
    // `HighlightText` (`Map/News.lua:282`).
    //
    // `HasFocus` is the one focus owner (`Model::focused_editbox`), which is the fact 1.12 already
    // tracks — it just never published it. `SetCursorPosition` lands through the same clamp and
    // UTF-8 snap `HighlightText` uses, with the selection collapsed to the caret, which is what
    // the later-era method does.
    {
        let e: Table = lua.named_registry_value(crate::script::editbox::REG_EDITBOX_METHODS)?;
        e.set(
            "HasFocus",
            lua.create_function(|lua, this: Table| {
                let h = frame_handle_of(lua, &this)?;
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                Ok(crate::script::binding_abi::flag(
                    model.focused_editbox == Some(h),
                ))
            })?,
        )?;
        e.set(
            "SetCursorPosition",
            lua.create_function(|lua, (this, pos): (Table, Option<i64>)| {
                let h = frame_handle_of(lua, &this)?;
                let pos = pos.unwrap_or(0);
                crate::script::editbox::set_cursor_position(lua, h, pos);
                Ok(())
            })?,
        )?;
    }

    // `CreateLine(name, layer, template, subLayer)`: a `Line` region — two endpoints and a
    // thickness, drawn as the quad between them (`region/paint.rs` has the four methods,
    // `RegionData::line` the geometry).
    //
    // 1.12 has no line primitive and nothing stands in for one: a line between two *moving*
    // points is a rotated quad whose angle and length both change every frame, which no
    // rect-anchored texture expresses. The map needs it for flight routes and for the drawing
    // tool, and it is called unguarded at both sites (`Map/Stitch.lua:717`, `Map/Sketch.lua:377`).
    //
    // Built over the stock `CreateTexture` on this same table, so a line is an ordinary Texture in
    // every respect but its geometry — which is what the callers rely on, painting it with
    // `SetColorTexture` and `SetVertexColor` like any texture.
    m.set(
        "CreateLine",
        lua.create_function(
            |lua, (this, name, layer, template, _sub): (Table, Value, Value, Value, Value)| {
                let create: mlua::Function = this.get("CreateTexture")?;
                let wrapper: Table = create.call((this, name, layer, template))?;
                let rh = crate::script::region::region_handle_of(lua, &wrapper)?;
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                model.region_data.entry(rh).or_default().line =
                    Some(crate::script::LineGeometry::default());
                Ok(wrapper)
            },
        )?,
    )?;

    // `SetPropagateKeyboardInput(on)` / `GetPropagateKeyboardInput()`: 4.x's switch for whether a
    // frame with an `OnKeyDown` handler lets the key reach the next frame and the keybinding
    // system, or swallows it.
    //
    // **Stored, not applied**, and the reason is that 1.12's answer is "always propagate": its
    // key routing hands a `WorldFrame` key to the binding system regardless of what any frame's
    // handler did, so there is no swallow mode here for `false` to select. Honouring it would mean
    // building that mode, and refusing it costs a caller its whole key path — the one here arms an
    // invisible catcher frame and flips the flag inside its own handler
    // (`Map/Sketch.lua:579-585`), so a nil method raises in a key handler, once per keypress.
    // The pair round-trips as a boolean, so a caller reading back what it wrote gets its own
    // answer. An unwritten frame answers `true`, which is what this client does with its keys,
    // where the later clients' default is `false`.
    m.set(
        "SetPropagateKeyboardInput",
        lua.create_function(|lua, (this, on): (Table, Option<Value>)| {
            let h = frame_handle_of(lua, &this)?;
            let on = !matches!(on, None | Some(Value::Nil) | Some(Value::Boolean(false)));
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            model.propagate_keyboard.insert(h, on);
            Ok(())
        })?,
    )?;
    m.set(
        "GetPropagateKeyboardInput",
        lua.create_function(|lua, this: Table| {
            let h = frame_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model.propagate_keyboard.get(&h).copied().unwrap_or(true))
        })?,
    )?;

    // `IsEventRegistered(event)`: `true` or `false`, and for a `RegisterUnitEvent` registration
    // the unit tokens after the `true`, in the order they were given. A frame in all-events mode
    // (`RegisterAllEvents`) answers `true` for anything, since that is what it will receive.
    m.set(
        "IsEventRegistered",
        lua.create_function(|lua, (this, event): (Table, String)| {
            let h = frame_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let on = model.all_event_frames.contains(&h)
                || model
                    .frame_events
                    .get(&h)
                    .is_some_and(|set| set.contains(&event));
            let mut out = vec![Value::Boolean(on)];
            if on {
                if let Some(units) = model.frame_unit_events.get(&h).and_then(|m| m.get(&event)) {
                    for u in units {
                        out.push(Value::String(lua.create_string(u)?));
                    }
                }
            }
            Ok(MultiValue::from_vec(out))
        })?,
    )?;

    // `SetNormalFontObject` is the later-era spelling of 1.12's `SetTextFontObject` (`0x780400`),
    // whose two siblings already carry the modern names — `SetHighlightFontObject` (`0x780700`)
    // and `SetDisabledFontObject` (`0x780580`) are 1.12's own. So this is a rename of the one the
    // family left behind, and it hands out the **same function value** so the two spellings cannot
    // drift. Ace3 calls it unguarded on every button it builds
    // (`AceConfigDialog-3.0.lua:586`), which is where OpenMapClassic stopped.
    {
        let b: Table = lua.named_registry_value(crate::script::button::REG_BUTTON_METHODS)?;
        let existing: Value = b.get("SetTextFontObject")?;
        b.set("SetNormalFontObject", existing)?;
    }

    // `GetNormalFontObject`, the getter the rename above left without a partner. 1.12's own
    // spelling is `GetTextFontObject` (`0x7803b0`), so this is the same aliasing trick and the
    // same reason: one function value, two names, no drift. Ace3's button widget reads it back
    // after setting it (`AceGUIWidget-Button.lua`), which is a nil-method raise in the middle of
    // building a frame.
    {
        let b: Table = lua.named_registry_value(crate::script::button::REG_BUTTON_METHODS)?;
        let existing: Value = b.get("GetTextFontObject")?;
        b.set("GetNormalFontObject", existing)?;
    }

    // `SetResizeBounds(minWidth, minHeight [, maxWidth, maxHeight])`: 10.0's single verb for the
    // pair 1.12 already has. Written over `SetMinResize`/`SetMaxResize` rather than reaching into
    // the arena, so the clamp a resize actually obeys is the one this client has always obeyed,
    // and the usage errors stay theirs.
    //
    // Omitting the maximum means **no** maximum, which is upstream's own reading — so it clears
    // the pair rather than leaving a stale one behind. AceGUI's resizable containers are the
    // consumers, and both call it behind `if frame.SetResizeBounds then` (the 10.0 feature test),
    // so this is the branch they prefer when it is there.
    m.set(
        "SetResizeBounds",
        lua.create_function(
            |_, (this, min_w, min_h, max_w, max_h): (Table, Value, Value, Value, Value)| {
                this.call_method::<()>("SetMinResize", (min_w, min_h))?;
                let (max_w, max_h) = match (&max_w, &max_h) {
                    (Value::Nil, _) | (_, Value::Nil) => (Value::Integer(0), Value::Integer(0)),
                    _ => (max_w, max_h),
                };
                this.call_method::<()>("SetMaxResize", (max_w, max_h))
            },
        )?,
    )?;

    // `RegisterUnitEvent(event, ...units)`: the stock registration, narrowed to the units whose
    // fire the frame wants, and answering whether the frame is registered. Everything about the
    // dispatch stays the reference's — the frame goes into the same `event_to_frames` list in the
    // same registration order — and the filter is read in `tick.rs`'s walk, which skips a frame
    // whose row for this event does not name `arg1`.
    //
    // A registration keeps its kind until it is unregistered: on a frame already registered
    // plainly this changes nothing, on a filtered one it replaces the units, and with no string
    // among the units it is a plain `RegisterEvent`. Any number of units is taken; the arguments
    // that are not strings are skipped.
    m.set(
        "RegisterUnitEvent",
        lua.create_function(|lua, args: MultiValue| {
            let mut it = args.into_iter();
            let this = widget_arg(it.next())?;
            let h = frame_handle_of(lua, &this)?;
            let Some(Value::String(event)) = it.next() else {
                return Err(usage(
                    &this,
                    "RegisterUnitEvent(\"event\", \"unit1\"[, ...])",
                ));
            };
            let event = event.to_string_lossy().to_string();
            let units: Vec<String> = it
                .filter_map(|v| match v {
                    Value::String(s) => Some(s.to_string_lossy().to_string()),
                    _ => None,
                })
                .collect();
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let registered = model
                .frame_events
                .get(&h)
                .is_some_and(|set| set.contains(&event));
            let filtered = model
                .frame_unit_events
                .get(&h)
                .is_some_and(|m| m.contains_key(&event));
            if !registered {
                model
                    .event_to_frames
                    .entry(event.clone())
                    .or_default()
                    .push(h);
                model
                    .frame_events
                    .entry(h)
                    .or_default()
                    .insert(event.clone());
            }
            if !units.is_empty() && (!registered || filtered) {
                model
                    .frame_unit_events
                    .entry(h)
                    .or_default()
                    .insert(event, units);
            }
            Ok(true)
        })?,
    )?;

    // `SetFixedFrameStrata(on)` / `SetFixedFrameLevel(on)`: 9.0 added these so a frame could tell
    // the *frame manager* to stop re-deciding its strata and level when a parent moved. This
    // client has no such manager — strata and level are whatever `SetFrameStrata`/`SetFrameLevel`
    // last wrote, and nothing else ever rewrites them — so the guarantee the caller is asking for
    // already holds, and a no-op is the honest answer rather than a stub standing in for absent
    // behaviour. Ace3 calls both unguarded right after building its dialog
    // (`AceConfigDialog-3.0.lua:575-576`), which is where OpenMapClassic stopped once the border
    // template existed.
    for name in ["SetFixedFrameStrata", "SetFixedFrameLevel"] {
        m.set(
            name,
            lua.create_function(|_, (_this, _on): (Table, Option<Value>)| Ok(()))?,
        )?;
    }

    // `GetEffectiveAlpha()`: the propagated alpha the arena already resolves, where the stock
    // `GetAlpha` answers only this frame's own factor.
    m.set(
        "GetEffectiveAlpha",
        lua.create_function(|lua, this: Table| {
            let h = frame_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model
                .arena
                .frame(h)
                .map_or(1.0, |f| f64::from(f.effective_alpha)))
        })?,
    )?;

    // The attribute store: `SetAttribute(name, value)`, `SetAttributeNoHandler(name, value)`,
    // `GetAttribute(name)` / `GetAttribute(prefix, name, suffix)` and `ClearAttribute(name)`.
    // Names compare without regard to case, any Lua value round-trips, and only `SetAttribute`
    // runs `OnAttributeChanged`. See this module's header on what "secure" is and is not being
    // claimed.
    lua.set_named_registry_value(REG_ATTRIBUTES, lua.create_table()?)?;
    m.set(
        "SetAttribute",
        lua.create_function(|lua, args: MultiValue| set_attribute(lua, args, true))?,
    )?;
    m.set(
        "SetAttributeNoHandler",
        lua.create_function(|lua, args: MultiValue| set_attribute(lua, args, false))?,
    )?;
    m.set(
        "GetAttribute",
        lua.create_function(|lua, args: MultiValue| {
            let mut it = args.into_iter();
            let this = widget_arg(it.next())?;
            let rest: Vec<Value> = it.collect();
            let h = frame_handle_of(lua, &this)?;
            if rest.len() != 3 && rest.first().and_then(|v| attribute_name(lua, v)).is_none() {
                return Err(usage(&this, "GetAttribute(\"name\")"));
            }
            let Some(row) = attribute_row(lua, h, false)? else {
                return Ok(Value::Nil);
            };
            // The modifier form is exactly three arguments; a nil prefix or suffix is empty.
            if rest.len() == 3 {
                let part = |v: &Value| attribute_name(lua, v).unwrap_or_default();
                let (prefix, name, suffix) = (part(&rest[0]), part(&rest[1]), part(&rest[2]));
                for key in [
                    format!("{prefix}{name}{suffix}"),
                    format!("*{name}{suffix}"),
                    format!("{prefix}{name}*"),
                    format!("*{name}*"),
                    name.clone(),
                ] {
                    let v: Value = row.raw_get(key)?;
                    if !v.is_nil() {
                        return Ok(v);
                    }
                }
                return Ok(Value::Nil);
            }
            match rest.first().and_then(|v| attribute_name(lua, v)) {
                Some(name) => row.raw_get(name),
                None => Ok(Value::Nil),
            }
        })?,
    )?;
    m.set(
        "ClearAttribute",
        lua.create_function(|lua, (this, name): (Table, Value)| {
            let h = frame_handle_of(lua, &this)?;
            let Some(name) = attribute_name(lua, &name) else {
                return Err(usage(&this, "ClearAttribute(\"name\")"));
            };
            let Some(row) = attribute_row(lua, h, false)? else {
                return Ok(false);
            };
            let was_set = !row.raw_get::<Value>(name.as_str())?.is_nil();
            row.raw_set(name.as_str(), Value::Nil)?;
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            if let Some(a) = model.frame_attributes.get_mut(&h) {
                a.remove(&name);
            }
            Ok(was_set)
        })?,
    )?;

    Ok(())
}

/// Act on a click through the frame's **secure attributes**, the dispatch that makes
/// `SetAttribute("type1", "target")` mean anything.
///
/// This module's header is right that modern WoW's restricted-execution subsystem is not built
/// here and should not be claimed — but it drew the line in the wrong place. `SetAttribute` as a
/// bare key/value store is not "honest about what is built": it is a frame that silently does
/// nothing when clicked. pfUI drives **every one of its unit frames** this way the moment Clique
/// is absent (`api/unitframes.lua:1320-1326`, `type1`/`type2` plus `EnableClickCast`), so with no
/// dispatch the player frame cannot be clicked to target, right-clicked for its menu, or used for
/// click-casting at all.
///
/// What is dispatched is the *action*, not the security model: no taint, no protected call, no
/// combat lockdown — none of which 1.12 has to begin with.
///
/// Returns whether a click was consumed, so the caller can tell a handled attribute click from a
/// frame that merely has attributes.
pub(in crate::script) fn dispatch_attribute_click(
    lua: &Lua,
    h: crate::widget::FrameHandle,
    button: &str,
) -> bool {
    // `LeftButton` -> 1 … `Button5` -> 5, the ids `EnableClickCast` writes.
    let bid = match button {
        "LeftButton" => 1,
        "RightButton" => 2,
        "MiddleButton" => 3,
        "Button4" => 4,
        "Button5" => 5,
        _ => return false,
    };
    // The modifier prefixes pfUI writes, most specific first: a `shift-type1` must beat `type1`.
    let modifier = {
        let g = lua.globals();
        let down = |n: &str| {
            g.get::<mlua::Function>(n)
                .and_then(|f| f.call::<Value>(()))
                .map(|v| !matches!(v, Value::Nil | Value::Boolean(false)))
                .unwrap_or(false)
        };
        if down("IsShiftKeyDown") {
            "shift-"
        } else if down("IsControlKeyDown") {
            "ctrl-"
        } else if down("IsAltKeyDown") {
            "alt-"
        } else {
            ""
        }
    };
    let attr = |key: &str| -> Option<String> {
        let model = lua.app_data_ref::<Model>().expect("model app_data");
        match model.frame_attributes.get(&h)?.get(key)? {
            ScriptValue::Str(s) => Some(s.clone()),
            ScriptValue::Number(n) => Some(n.to_string()),
            ScriptValue::Int(i) => Some(i.to_string()),
            _ => None,
        }
    };
    // A modified click with no modified binding falls back to the plain one, as the reference's
    // attribute lookup does.
    let Some(kind) = attr(&format!("{modifier}type{bid}"))
        .or_else(|| attr(&format!("type{bid}")))
        // `type` with no id is the catch-all form; pfUI does not write it, other addons do.
        .or_else(|| attr("type"))
    else {
        return false;
    };
    let suffix = |base: &str| -> Option<String> {
        attr(&format!("{modifier}{base}{bid}"))
            .or_else(|| attr(&format!("{base}{bid}")))
            .or_else(|| attr(base))
    };
    let unit = attr("unit");
    let call = |name: &str, arg: Option<String>| {
        let g = lua.globals();
        if let Ok(f) = g.get::<mlua::Function>(name) {
            let _ = match arg {
                Some(a) => f.call::<()>(a),
                None => f.call::<()>(()),
            };
        }
    };
    match kind.as_str() {
        "target" => {
            let Some(unit) = unit else { return false };
            call("TargetUnit", Some(unit));
        }
        // The unit dropdown. `ClassicAPI_ToggleUnitMenu` is the name pfUI's own Lua path calls
        // (`api/unitframes.lua:1301`), so the two routes open the same menu.
        "menu" => {
            let Some(unit) = unit else { return false };
            call("ClassicAPI_ToggleUnitMenu", Some(unit));
        }
        "focus" => {
            let Some(unit) = unit else { return false };
            call("FocusUnit", Some(unit));
        }
        "spell" => {
            let Some(spell) = suffix("spell") else {
                return false;
            };
            // Cast on the frame's unit when it names one, which is what click-casting is for.
            let g = lua.globals();
            match (unit, g.get::<mlua::Function>("CastSpellByName")) {
                (Some(u), Ok(f)) => {
                    let _ = f.call::<()>((spell, u));
                }
                (None, Ok(f)) => {
                    let _ = f.call::<()>(spell);
                }
                _ => return false,
            }
        }
        // `macrotext` is a literal body, `macro` names a saved macro. Both run through the
        // slash-command path, which is what a macro is.
        "macro" => {
            let Some(body) = suffix("macrotext").or_else(|| suffix("macro")) else {
                return false;
            };
            call("RunMacroText", Some(body));
        }
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::super::raised;
    use crate::script::{ScriptValue, UiScript};
    use mlua::Value;

    fn frame(s: &UiScript) {
        s.run(r#"f = CreateFrame("Frame", "CAFrame")"#).unwrap();
    }

    #[test]
    fn set_shown_drives_the_stock_show_and_hide() {
        let s = UiScript::new().unwrap();
        frame(&s);
        s.run("f:SetShown(false)").unwrap();
        assert_eq!(s.eval::<Option<i64>>("return f:IsShown()").unwrap(), None);
        s.run("f:SetShown(true)").unwrap();
        assert_eq!(s.eval::<i64>("return f:IsShown()").unwrap(), 1);
    }

    #[test]
    fn set_enabled_drives_the_stock_enable_and_disable_pair() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"
            b = CreateFrame("Button", "CAEnableBtn")
            chk = CreateFrame("CheckButton", "CAEnableChk")
            box = CreateFrame("EditBox", "CAEnableBox")
            "#,
        )
        .unwrap();

        // The stock predicate is the NUMBER 1 / the NUMBER 0, and stays so.
        s.run("b:SetEnabled(false)").unwrap();
        assert_eq!(s.eval::<i64>("return b:IsEnabled()").unwrap(), 0);
        s.run("b:SetEnabled(true)").unwrap();
        assert_eq!(s.eval::<i64>("return b:IsEnabled()").unwrap(), 1);

        // A CheckButton reaches it down Button's chain, which is the one Cinematic calls it on
        // (`Options.lua:4176`, a tick's own Refresh).
        s.run("chk:SetEnabled(false)").unwrap();
        assert_eq!(s.eval::<i64>("return chk:IsEnabled()").unwrap(), 0);

        // An EditBox has no pair to compose: it answers the setter by refusing input.
        s.run("box:SetEnabled(false)").unwrap();
        assert_eq!(
            s.eval::<Option<i64>>("return box:IsMouseEnabled()")
                .unwrap(),
            None,
            "a disabled box takes no mouse"
        );
        s.run("box:SetEnabled(true)").unwrap();
        assert_eq!(s.eval::<i64>("return box:IsMouseEnabled()").unwrap(), 1);

        // A Slider answers this one, and nothing else of the enabled family. It used to answer
        // none of it, held back because addons duck-type to tell a control from a bar -- but the
        // trio is what they duck-type on, and the trio is still absent. An UNGUARDED call is what
        // changed it: OpenMapClassic drives `SetEnabled` on every options row that has a
        // condition (`Map/Panel.lua:1084`), and the nil method took its whole Look tab down.
        s.run(r#"sl = CreateFrame("Slider", "CAEnableSlider")"#)
            .unwrap();
        for name in ["Enable", "Disable", "IsEnabled"] {
            assert_eq!(
                s.eval::<String>(&format!("return type(sl.{name})"))
                    .unwrap(),
                "nil",
                "a Slider is still not a Button: {name} must stay absent"
            );
        }
        // What it does is refuse the mouse, which is what disabled means for a slider; the caller
        // dims the art itself, as OpenMapClassic does on the line below its call.
        s.run("sl:EnableMouse(true) sl:SetEnabled(false)").unwrap();
        assert_eq!(
            s.eval::<Option<i64>>("return sl:IsMouseEnabled()").unwrap(),
            None,
            "a disabled slider takes no mouse"
        );
        s.run("sl:SetEnabled(true)").unwrap();
        assert_eq!(s.eval::<i64>("return sl:IsMouseEnabled()").unwrap(), 1);
        // `GetBoolOrDefault`, not Lua truthiness: a caller that writes `ok and 1 or 0` means 0 to
        // be off, and 0 is truthy in Lua.
        s.run("sl:SetEnabled(0)").unwrap();
        assert_eq!(
            s.eval::<Option<i64>>("return sl:IsMouseEnabled()").unwrap(),
            None,
            "0 is off, however truthy Lua finds it"
        );
    }

    #[test]
    fn the_geometry_four_compose_the_stock_getters_on_a_frame_and_a_region() {
        let s = UiScript::new().unwrap();
        frame(&s);
        s.run(
            r#"
            f:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 10, 20)
            f:SetSize(120, 40)
            tex = f:CreateTexture("CATex")
            tex:SetSize(120, 40)
            "#,
        )
        .unwrap();

        assert_eq!(
            s.eval::<(f64, f64)>("return f:GetSize()").unwrap(),
            (120.0, 40.0),
            "SetSize then GetSize round-trips through the stock width/height pair"
        );
        let (l, b, w, h) = s
            .eval::<(f64, f64, f64, f64)>("return f:GetRect()")
            .unwrap();
        assert_eq!((l, b, w, h), (10.0, 20.0, 120.0, 40.0));
        // The same pair on a Texture, which has its own leaf method table — so the delegates
        // really did land on all three tables, not just the frame's.
        assert_eq!(
            s.eval::<(f64, f64)>("return tex:GetSize()").unwrap(),
            (120.0, 40.0),
            "the region leaf answers them too, through its own SetWidth/SetHeight"
        );
    }

    #[test]
    fn set_formatted_text_formats_through_the_stock_set_text() {
        let s = UiScript::new().unwrap();
        frame(&s);
        s.run(
            r#"
            fs = f:CreateFontString("CAFS")
            fs:SetFormattedText("%s has %d", "bag", 7)
            "#,
        )
        .unwrap();
        assert_eq!(
            s.eval::<String>("return fs:GetText()").unwrap(),
            "bag has 7"
        );
    }

    #[test]
    fn hook_script_chains_over_an_existing_handler_and_survives_a_hook_error() {
        let s = UiScript::new().unwrap();
        frame(&s);
        s.run(
            r#"
            log = ""
            f:SetScript("OnShow", function() log = log .. "orig" end)
            f:HookScript("OnShow", function() log = log .. "+hook" end)
            f:HookScript("OnShow", function() error("bad hook") end)
            f:Hide()
            f:Show()
            "#,
        )
        .unwrap();

        assert_eq!(
            s.eval::<String>("return log").unwrap(),
            "orig+hook",
            "the original ran first, then the chained hook; the erroring third did not stop them"
        );
        assert!(
            s.errors().iter().any(|e| e.contains("bad hook")),
            "the hook's own error is recorded: {:?}",
            s.errors()
        );
    }

    #[test]
    fn hook_script_with_no_existing_handler_is_a_plain_set_script() {
        let s = UiScript::new().unwrap();
        frame(&s);
        s.run(
            r#"
            ran = nil
            f:HookScript("OnShow", function() ran = 1 end)
            f:Hide()
            f:Show()
            "#,
        )
        .unwrap();
        assert_eq!(s.eval::<i64>("return ran").unwrap(), 1);
        assert_eq!(
            s.eval::<String>(r#"return type(f:GetScript("OnShow"))"#)
                .unwrap(),
            "function",
            "it lands as the frame's own OnShow, reachable through the stock getter"
        );
    }

    #[test]
    fn is_event_registered_tracks_register_and_unregister_and_all_events_mode() {
        let s = UiScript::new().unwrap();
        frame(&s);
        let registered = |event: &str| {
            s.eval::<Value>(&format!(r#"return f:IsEventRegistered("{event}")"#))
                .unwrap()
        };
        assert_eq!(
            registered("UNIT_AURA"),
            Value::Boolean(false),
            "false, not nil"
        );
        s.run(r#"f:RegisterEvent("UNIT_AURA")"#).unwrap();
        assert_eq!(registered("UNIT_AURA"), Value::Boolean(true));
        assert_eq!(
            registered("UNIT_HEALTH"),
            Value::Boolean(false),
            "only the one it registered"
        );
        s.run(r#"f:UnregisterEvent("UNIT_AURA")"#).unwrap();
        assert_eq!(registered("UNIT_AURA"), Value::Boolean(false));
        // All-events mode answers for anything, since that is what it will receive.
        s.run("f:RegisterAllEvents()").unwrap();
        assert_eq!(registered("ANYTHING_AT_ALL"), Value::Boolean(true));
    }

    /// pfUI's own setup, transcribed: with Clique absent it sets `type1`/`type2` and a `unit`
    /// attribute and installs **no `OnClick` script at all**
    /// (`api/unitframes.lua:1320-1326`). So the click has to be dispatched through the
    /// attributes or the frame is inert — which is what it was: no targeting, no right-click
    /// menu, no click-casting on any pfUI unit frame.
    #[test]
    fn a_click_is_dispatched_through_the_frames_type_attributes() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"
            targeted, menued, focused, cast, macroed = nil, nil, nil, nil, nil
            function TargetUnit(u) targeted = u end
            function ClassicAPI_ToggleUnitMenu(u) menued = u end
            function FocusUnit(u) focused = u end
            function CastSpellByName(n, u) cast = n .. "@" .. tostring(u) end
            function RunMacroText(t) macroed = t end
            function IsShiftKeyDown() return nil end
            function IsControlKeyDown() return nil end
            function IsAltKeyDown() return nil end

            f = CreateFrame("Button", "AttrFrame")
            f:SetAttribute("unit", "player")
            f:SetAttribute("type1", "target")
            f:SetAttribute("type2", "menu")
        "#,
        )
        .unwrap();

        s.run(r#"f:Click("LeftButton")"#).unwrap();
        assert_eq!(
            s.eval::<String>("return targeted").unwrap(),
            "player",
            "left-click targets the frame's unit — this is the player frame being clickable"
        );
        s.run(r#"f:Click("RightButton")"#).unwrap();
        assert_eq!(
            s.eval::<String>("return menued").unwrap(),
            "player",
            "right-click opens the unit menu"
        );

        // The click-cast forms `EnableClickCast` writes.
        s.run(
            r#"
            f:SetAttribute("type3", "focus")
            f:SetAttribute("type4", "spell")
            f:SetAttribute("spell4", "Flash Heal")
            f:SetAttribute("type5", "macro")
            f:SetAttribute("macrotext5", "/say hi")
        "#,
        )
        .unwrap();
        s.run(r#"f:Click("MiddleButton")"#).unwrap();
        assert_eq!(s.eval::<String>("return focused").unwrap(), "player");
        s.run(r#"f:Click("Button4")"#).unwrap();
        assert_eq!(
            s.eval::<String>("return cast").unwrap(),
            "Flash Heal@player",
            "a click-cast spell goes on the frame's unit, which is the whole point"
        );
        s.run(r#"f:Click("Button5")"#).unwrap();
        assert_eq!(s.eval::<String>("return macroed").unwrap(), "/say hi");

        // A modified binding wins, and falls back to the plain one when absent.
        s.run(
            r#"
            function IsShiftKeyDown() return 1 end
            f:SetAttribute("shift-type1", "focus")
            focused, targeted = nil, nil
        "#,
        )
        .unwrap();
        s.run(r#"f:Click("LeftButton")"#).unwrap();
        assert_eq!(s.eval::<String>("return focused").unwrap(), "player");
        assert!(
            s.eval::<Option<String>>("return targeted")
                .unwrap()
                .is_none(),
            "the modified binding replaces the plain one, not adds to it"
        );
        s.run(r#"f:Click("RightButton")"#).unwrap();
        assert_eq!(
            s.eval::<String>("return menued").unwrap(),
            "player",
            "a modified click with no modified binding falls back to the plain one"
        );

        // A frame with no attributes is untouched.
        s.run(
            r#"
            targeted = nil
            plain = CreateFrame("Button", "PlainFrame")
            plain:Click("LeftButton")
        "#,
        )
        .unwrap();
        assert!(s
            .eval::<Option<String>>("return targeted")
            .unwrap()
            .is_none());
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    #[test]
    fn attributes_round_trip_and_clear_per_frame() {
        let s = UiScript::new().unwrap();
        frame(&s);
        s.run(
            r#"
            g = CreateFrame("Frame", "CAFrame2")
            f:SetAttribute("unit", "player")
            f:SetAttribute("n", 3)
            g:SetAttributeNoHandler("unit", "target")
            "#,
        )
        .unwrap();

        assert_eq!(
            s.eval::<String>(r#"return f:GetAttribute("unit")"#)
                .unwrap(),
            "player"
        );
        assert_eq!(s.eval::<i64>(r#"return f:GetAttribute("n")"#).unwrap(), 3);
        assert_eq!(
            s.eval::<String>(r#"return g:GetAttribute("unit")"#)
                .unwrap(),
            "target",
            "each frame keeps its own store, and NoHandler writes the same one"
        );
        assert_eq!(
            s.eval::<Option<String>>(r#"return f:GetAttribute("missing")"#)
                .unwrap(),
            None
        );
        assert_eq!(
            s.eval::<(bool, bool)>(
                r#"return f:ClearAttribute("unit") == true, f:ClearAttribute("unit") == false"#
            )
            .unwrap(),
            (true, true),
            "it answers whether the attribute was set"
        );
        assert_eq!(
            s.eval::<Option<String>>(r#"return f:GetAttribute("unit")"#)
                .unwrap(),
            None
        );
    }

    /// An attribute holds any Lua value under a name that compares without regard to case, and
    /// the stored value is the caller's own, not a copy.
    #[test]
    fn an_attribute_holds_any_value_under_a_caseless_name() {
        let s = UiScript::new().unwrap();
        frame(&s);
        s.run(
            r#"
            T, F = {}, function() return 9 end
            f:SetAttribute("Payload", T)
            f:SetAttribute("handler", F)
            f:SetAttribute("flag", false)
            f:SetAttribute(7, "seven")
            "#,
        )
        .unwrap();
        assert!(s
            .eval::<bool>(
                r#"return f:GetAttribute("payload") == T and f:GetAttribute("PAYLOAD") == T"#
            )
            .unwrap());
        assert_eq!(
            s.eval::<i64>(r#"return f:GetAttribute("Handler")()"#)
                .unwrap(),
            9
        );
        assert!(s
            .eval::<bool>(r#"return f:GetAttribute("flag") == false"#)
            .unwrap());
        assert_eq!(
            s.eval::<String>(r#"return f:GetAttribute("7")"#).unwrap(),
            "seven",
            "a number names the attribute its text does"
        );
        s.run(r#"f:SetAttribute("payload", nil)"#).unwrap();
        assert!(s
            .eval::<bool>(r#"return f:GetAttribute("Payload") == nil"#)
            .unwrap());
    }

    /// The three-argument getter is the modifier lookup: the full name first, then each wildcard
    /// form, then the bare name.
    #[test]
    fn the_three_argument_get_attribute_falls_back_through_the_wildcard_forms() {
        let s = UiScript::new().unwrap();
        frame(&s);
        let get = |call: &str| s.eval::<Option<String>>(&format!("return {call}")).unwrap();
        s.run(r#"f:SetAttribute("type", "bare")"#).unwrap();
        assert_eq!(
            get(r#"f:GetAttribute("shift-", "type", "1")"#).as_deref(),
            Some("bare")
        );
        s.run(r#"f:SetAttribute("*type*", "any")"#).unwrap();
        assert_eq!(
            get(r#"f:GetAttribute("shift-", "type", "1")"#).as_deref(),
            Some("any")
        );
        s.run(r#"f:SetAttribute("shift-type*", "anybutton")"#)
            .unwrap();
        assert_eq!(
            get(r#"f:GetAttribute("shift-", "type", "1")"#).as_deref(),
            Some("anybutton")
        );
        s.run(r#"f:SetAttribute("*type1", "anymod")"#).unwrap();
        assert_eq!(
            get(r#"f:GetAttribute("shift-", "type", "1")"#).as_deref(),
            Some("anymod")
        );
        s.run(r#"f:SetAttribute("shift-type1", "exact")"#).unwrap();
        assert_eq!(
            get(r#"f:GetAttribute("shift-", "type", "1")"#).as_deref(),
            Some("exact")
        );
        assert_eq!(
            get(r#"f:GetAttribute(nil, "type", nil)"#).as_deref(),
            Some("bare"),
            "a nil prefix or suffix is the empty string"
        );
        assert_eq!(
            get(r#"f:GetAttribute("type")"#).as_deref(),
            Some("bare"),
            "the one-argument form reads the name alone"
        );
    }

    /// `SetAttribute` runs `OnAttributeChanged(self, name, value)` with the name lowercased;
    /// `SetAttributeNoHandler` and `ClearAttribute` do not. A string `unit` turns the mouse on.
    #[test]
    fn set_attribute_runs_on_attribute_changed_and_a_unit_enables_the_mouse() {
        let s = UiScript::new().unwrap();
        frame(&s);
        s.run(
            r#"
            log = ""
            f:SetScript("OnAttributeChanged", function(self, name, value)
                log = log .. tostring(self == f) .. ":" .. name .. "=" .. tostring(value) .. ";"
            end)
            f:SetAttribute("Unit", "party1")
            f:SetAttributeNoHandler("quiet", 1)
            f:ClearAttribute("unit")
            f:SetAttribute("gone", nil)
            "#,
        )
        .unwrap();
        assert_eq!(
            s.eval::<String>("return log").unwrap(),
            "true:unit=party1;true:gone=nil;"
        );
        assert!(
            s.eval::<bool>("return f:IsMouseEnabled() and true or false")
                .unwrap(),
            "a unit attribute makes the frame clickable"
        );
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    #[test]
    fn the_attribute_verbs_raise_a_usage_error_on_a_missing_argument() {
        let s = UiScript::new().unwrap();
        frame(&s);
        assert_eq!(
            raised(&s, r#"f:SetAttribute("name")"#),
            r#"Usage: CAFrame:SetAttribute("name", value)"#
        );
        assert_eq!(
            raised(&s, "f:SetAttributeNoHandler()"),
            r#"Usage: CAFrame:SetAttributeNoHandler("name", value)"#
        );
        assert_eq!(
            raised(&s, "f:GetAttribute()"),
            r#"Usage: CAFrame:GetAttribute("name")"#
        );
        assert_eq!(
            raised(&s, "f:ClearAttribute()"),
            r#"Usage: CAFrame:ClearAttribute("name")"#
        );
    }

    #[test]
    fn hook_script_names_a_bad_call_and_an_unknown_script() {
        let s = UiScript::new().unwrap();
        frame(&s);
        assert_eq!(
            raised(&s, r#"f:HookScript("OnShow")"#),
            r#"Usage: CAFrame:HookScript("type", function)"#
        );
        assert_eq!(
            raised(&s, r#"f:HookScript("OnNoSuchThing", function() end)"#),
            r#"CAFrame doesn't have a "OnNoSuchThing" script"#
        );
        s.run(r#"f:HookScript("onshow", function() hooked = 1 end) f:Hide() f:Show()"#)
            .unwrap();
        assert_eq!(
            s.eval::<i64>("return hooked").unwrap(),
            1,
            "the script name compares without regard to case"
        );
    }

    #[test]
    fn get_debug_name_is_the_name_or_the_path_of_parent_keys() {
        let s = UiScript::new().unwrap();
        frame(&s);
        s.run(
            r#"
            orphan = CreateFrame("Frame")
            kid = CreateFrame("Frame", nil, f)
            f.Kid = kid
            deep = CreateFrame("Frame", nil, kid)
            tex = f:CreateTexture()
            "#,
        )
        .unwrap();
        let name = |w: &str| {
            s.eval::<String>(&format!("return {w}:GetDebugName()"))
                .unwrap()
        };
        assert_eq!(name("f"), "CAFrame");
        assert_eq!(
            name("orphan"),
            "",
            "no name and no parent is the empty string"
        );
        assert_eq!(name("kid"), "CAFrame.Kid");
        let anonymous = name("deep");
        assert!(
            anonymous.starts_with("CAFrame.Kid.") && anonymous.len() > "CAFrame.Kid.".len(),
            "an unkeyed child is named by its identity under its parent: {anonymous}"
        );
        assert!(name("tex").starts_with("CAFrame."));
    }

    #[test]
    fn the_stored_flags_answer_in_the_shapes_the_spec_gives() {
        let s = UiScript::new().unwrap();
        frame(&s);
        s.run(r#"fs = f:CreateFontString(nil, "OVERLAY")"#).unwrap();
        assert_eq!(
            s.eval::<Value>("return f:GetPropagateKeyboardInput()")
                .unwrap(),
            Value::Boolean(true)
        );
        s.run("f:SetPropagateKeyboardInput(false)").unwrap();
        assert_eq!(
            s.eval::<Value>("return f:GetPropagateKeyboardInput()")
                .unwrap(),
            Value::Boolean(false)
        );
        // No argument turns wrapping on; an explicit nil turns it off.
        s.run("fs:SetWordWrap(false) fs:SetWordWrap()").unwrap();
        assert!(s
            .eval::<bool>("return fs:CanWordWrap() and true or false")
            .unwrap());
        s.run("fs:SetWordWrap(nil)").unwrap();
        assert!(!s
            .eval::<bool>("return fs:CanWordWrap() and true or false")
            .unwrap());
    }

    /// `GetEffectiveAlpha` reads the arena's own `effective_alpha`, which is what the propagation
    /// pass writes. That pass does not run in a bare VM (no tick, no layout), so this pins the
    /// binding — it reads the field and tracks `SetAlpha` — rather than asserting a propagated
    /// product the harness never computes. The parent-multiplied value is `widget/propagation.rs`'s
    /// to produce and is covered by its own tests.
    #[test]
    fn get_effective_alpha_reads_the_arenas_own_effective_alpha_field() {
        let s = UiScript::new().unwrap();
        frame(&s);
        assert!(
            (s.eval::<f64>("return f:GetEffectiveAlpha()").unwrap() - 1.0).abs() < 1e-6,
            "a fresh frame is fully opaque"
        );
        s.run("f:SetAlpha(0.25)").unwrap();
        assert!((s.eval::<f64>("return f:GetEffectiveAlpha()").unwrap() - 0.25).abs() < 1e-6);
    }

    /// pfUI's own call, the one that made this necessary: `f.group:SetShown(...)` on a FontString
    /// (`api/unitframes.lua:582`). A region cannot get `SetShown` from the Frame chunk's
    /// `Show`/`Hide` composition, because the reference's region maps carry neither.
    #[test]
    fn set_shown_works_on_both_region_leaves_and_drives_is_shown() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"f = CreateFrame("Frame", "SetShownHost", UIParent)
               fs = f:CreateFontString(nil, "OVERLAY")
               tx = f:CreateTexture(nil, "ARTWORK")"#,
        )
        .unwrap();

        for region in ["fs", "tx"] {
            s.run(&format!("{region}:SetShown(false)")).unwrap();
            assert_eq!(
                s.eval::<Option<i64>>(&format!("return {region}:IsShown()"))
                    .unwrap(),
                None,
                "{region}:SetShown(false) must hide it"
            );
            s.run(&format!("{region}:SetShown(true)")).unwrap();
            assert_eq!(
                s.eval::<Option<i64>>(&format!("return {region}:IsShown()"))
                    .unwrap(),
                Some(1),
                "{region}:SetShown(true) must show it again"
            );
            // Lua truthiness, as the Frame chunk's `if shown then` has: 0 is truthy in Lua, so a
            // caller passing a 1.12-style numeric flag gets "shown", not "hidden".
            s.run(&format!("{region}:SetShown(0)")).unwrap();
            assert_eq!(
                s.eval::<Option<i64>>(&format!("return {region}:IsShown()"))
                    .unwrap(),
                Some(1),
                "0 is truthy in Lua"
            );
            s.run(&format!("{region}:SetShown(nil)")).unwrap();
            assert_eq!(
                s.eval::<Option<i64>>(&format!("return {region}:IsShown()"))
                    .unwrap(),
                None,
                "nil hides"
            );
        }
    }

    /// `RegisterUnitEvent` narrows the fire to the units it names and changes nothing else: the
    /// frame sits in the same list in registration order and a fire for another unit is simply not
    /// delivered. A registration keeps its kind until it is unregistered — the shape
    /// `Cinematic/Frames.lua:2611` registers `UNIT_AURA` for `"player"` with.
    #[test]
    fn register_unit_event_hears_only_its_units_and_keeps_its_kind() {
        let mut s = UiScript::new().unwrap();
        s.run(
            r#"
            seen = ""
            local f = CreateFrame("Frame", "UnitFiltered")
            first = f:RegisterUnitEvent("UNIT_AURA", "Player", "pet")
            f:SetScript("OnEvent", function() seen = seen .. tostring(arg1) .. "," end)
            "#,
        )
        .unwrap();
        assert!(
            s.eval::<bool>("return first == true").unwrap(),
            "it answers whether the frame is registered"
        );
        assert_eq!(
            s.eval::<String>(
                r#"local a, b, c = UnitFiltered:IsEventRegistered("UNIT_AURA")
                   return tostring(a) .. "," .. tostring(b) .. "," .. tostring(c)"#
            )
            .unwrap(),
            "true,Player,pet",
            "the units follow the flag, in the order and spelling given"
        );
        for unit in ["target", "player", "party1", "PET"] {
            s.fire_event("UNIT_AURA", vec![ScriptValue::Str(unit.into())]);
        }
        assert_eq!(
            s.eval::<String>("return seen").unwrap(),
            "player,PET,",
            "only the two named units were delivered, compared without regard to case"
        );

        // A first argument that is not a string is not a unit, so the filter stands aside.
        s.run(r#"seen = """#).unwrap();
        s.fire_event("UNIT_AURA", vec![ScriptValue::Int(7)]);
        s.fire_event("UNIT_AURA", vec![]);
        assert_eq!(s.eval::<String>("return seen").unwrap(), "7,nil,");

        // A plain register on a filtered registration keeps the filter; a second filtered one
        // replaces the units.
        s.run(r#"UnitFiltered:RegisterEvent("UNIT_AURA") seen = """#)
            .unwrap();
        s.fire_event("UNIT_AURA", vec![ScriptValue::Str("target".into())]);
        assert_eq!(s.eval::<String>("return seen").unwrap(), "");
        s.run(r#"UnitFiltered:RegisterUnitEvent("UNIT_AURA", "target")"#)
            .unwrap();
        for unit in ["target", "player"] {
            s.fire_event("UNIT_AURA", vec![ScriptValue::Str(unit.into())]);
        }
        assert_eq!(s.eval::<String>("return seen").unwrap(), "target,");

        // Unregistering drops the filter with the registration, and a plain registration stays
        // plain under a later `RegisterUnitEvent`.
        s.run(
            r#"UnitFiltered:UnregisterEvent("UNIT_AURA")
               UnitFiltered:RegisterEvent("UNIT_AURA")
               UnitFiltered:RegisterUnitEvent("UNIT_AURA", "player")
               seen = """#,
        )
        .unwrap();
        s.fire_event("UNIT_AURA", vec![ScriptValue::Str("target".into())]);
        assert_eq!(s.eval::<String>("return seen").unwrap(), "target,");
        assert_eq!(
            s.eval::<i64>(r##"return select("#", UnitFiltered:IsEventRegistered("UNIT_AURA"))"##)
                .unwrap(),
            1,
            "a plain registration lists no units"
        );
        assert_eq!(
            raised(&s, "UnitFiltered:RegisterUnitEvent()"),
            r#"Usage: UnitFiltered:RegisterUnitEvent("event", "unit1"[, ...])"#
        );
    }

    /// `SetShown` on a region is a composition, so it is only correct while the pair it composes
    /// still reaches the leaf tables. `REGION_LEAF_SHARED` registers them per-leaf rather than on
    /// the Region map, which is the kind of arrangement a tidying pass moves — pinned here so that
    /// move breaks this test rather than silently breaking pfUI's group label.
    #[test]
    fn the_region_pair_set_shown_composes_from_is_actually_on_the_leaf() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"f = CreateFrame("Frame", "NarrowHost", UIParent)
               fs = f:CreateFontString(nil, "OVERLAY")
               tx = f:CreateTexture(nil, "ARTWORK")"#,
        )
        .unwrap();
        for region in ["fs", "tx"] {
            for name in ["Show", "Hide", "IsShown", "SetShown"] {
                assert_eq!(
                    s.eval::<String>(&format!("return type({region}.{name})"))
                        .unwrap(),
                    "function",
                    "{region}.{name}"
                );
            }
        }
    }
}

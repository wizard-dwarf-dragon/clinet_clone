//! The region paint methods: what a Texture shows and how it is tinted, blended, cropped and
//! layered.

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::object::{as_f32, draw_layer_from_str, draw_layer_name};
use crate::script::{BlendMode, Model, TexCoords};

use super::region_handle_of;

/// Install the paint methods into `m`.
pub(super) fn install(lua: &Lua, m: &Table) -> mlua::Result<()> {
    // SetAlpha/GetAlpha: the region's own alpha, not the owner frame's; stock
    // `CastingBarFrame.lua:133` reads it back to ramp its flash. `RegionData::alpha` has the draw.
    m.set(
        "SetAlpha",
        lua.create_function(|lua, (this, alpha): (Table, f32)| {
            let rh = region_handle_of(lua, &this)?;
            let mut model = lua.app_data_mut::<Model>().expect("model");
            model.region_data.entry(rh).or_default().alpha = Some(alpha.clamp(0.0, 1.0));
            Ok(())
        })?,
    )?;

    m.set(
        "GetAlpha",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(model
                .region_data
                .get(&rh)
                .and_then(|d| d.alpha)
                .unwrap_or(1.0))
        })?,
    )?;

    // SetVertexColor (`0x79abd0`) reads r, g and b with a bare `lua_tonumber`, so nil or a table is
    // 0 and never raises; stock `QuestLogFrame.lua:337` can pass three nils. A missing alpha is 1
    // here; the reference keeps the region's current alpha (read back at `0x79ac81`, copied over
    // at `0x79adfe`/`0x79ae0a`), so there a three-argument call cannot restore opacity.
    m.set(
        "SetVertexColor",
        lua.create_function(
            |lua, (this, r, g, b, a): (Table, Value, Value, Value, Option<f32>)| {
                let (r, g, b) = (as_f32(lua, &r), as_f32(lua, &g), as_f32(lua, &b));
                let rh = region_handle_of(lua, &this)?;
                let mut model = lua.app_data_mut::<Model>().expect("model");
                let d = model.region_data.entry(rh).or_default();
                d.vertex_color = Some([r, g, b, a.unwrap_or(1.0)]);
                // The slot `SetTextColor` writes on a FontString, so it overrides the font object.
                d.font_explicit.color = true;
                Ok(())
            },
        )?,
    )?;

    // GetVertexColor (`0x79aa50`): white when never set.
    m.set(
        "GetVertexColor",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model");
            let c = model
                .region_data
                .get(&rh)
                .and_then(|d| d.vertex_color)
                .unwrap_or([1.0, 1.0, 1.0, 1.0]);
            Ok((c[0], c[1], c[2], c[3]))
        })?,
    )?;

    // SetGradientAlpha(orientation, r1, g1, b1, a1, r2, g2, b2, a2) and SetGradient without the
    // alphas: a two-stop gradient the client generates into the texture slot (`+0xcc`); here it is
    // stored whole and drawn as its midpoint. Any orientation but "VERTICAL", in any case, is
    // horizontal. Either name also takes retail's two colour objects in place of the loose
    // numbers — see the arm below for why that one is not optional here.
    for (name, with_alpha) in [("SetGradientAlpha", true), ("SetGradient", false)] {
        m.set(
            name,
            lua.create_function(move |lua, args: mlua::MultiValue| {
                let mut it = args.into_iter();
                let this: Table = match it.next() {
                    Some(Value::Table(t)) => t,
                    _ => return Err(mlua::Error::runtime("expected a region")),
                };
                let orientation = match it.next() {
                    Some(Value::String(s)) => s.to_str()?.to_string(),
                    // A missing or non-string orientation is horizontal.
                    _ => String::new(),
                };
                let stops: Vec<Value> = it.collect();
                let (start, end) = if let Some(Value::Table(_)) = stops.first() {
                    // Retail's `SetGradient(orientation, fromColor, toColor)`, the two
                    // `ColorMixin` form. 1.12 has only the loose numbers — but this client answers
                    // `CreateColor` (`compat/classic_api/color_mixin.rs`), and an addon that finds
                    // that global takes the object path and never tries the numbers. Cinematic's
                    // tint helper does exactly that, inside a `pcall` whose success *is* its
                    // feature test (`Tint.lua:546`): reading the object here is what makes that
                    // test honest. Without it each stop coerced to 0 through `as_f32`, the call
                    // still succeeded, and its fullscreen tint drew flat black.
                    //
                    // The object's alpha is used even under the `SetGradient` name, which is what
                    // retail does: the alpha-less pair is the *numeric* form's shape, not this
                    // one's. A missing second colour repeats the first, so a one-colour call is a
                    // flat tint rather than a fade to black.
                    let read = |v: Option<&Value>| -> mlua::Result<Option<[f32; 4]>> {
                        let Some(Value::Table(t)) = v else {
                            return Ok(None);
                        };
                        Ok(Some([
                            as_f32(lua, &t.get::<Value>("r")?),
                            as_f32(lua, &t.get::<Value>("g")?),
                            as_f32(lua, &t.get::<Value>("b")?),
                            match t.get::<Value>("a")? {
                                Value::Nil => 1.0,
                                a => as_f32(lua, &a),
                            },
                        ]))
                    };
                    let from = read(stops.first())?.unwrap_or([0.0, 0.0, 0.0, 1.0]);
                    (from, read(stops.get(1))?.unwrap_or(from))
                } else {
                    let n = if with_alpha { 8 } else { 6 };
                    let mut c = [0.0f32; 8];
                    for (i, slot) in c.iter_mut().take(n).enumerate() {
                        *slot = stops.get(i).map(|v| as_f32(lua, v)).unwrap_or(0.0);
                    }
                    if with_alpha {
                        ([c[0], c[1], c[2], c[3]], [c[4], c[5], c[6], c[7]])
                    } else {
                        // SetGradient has no alpha stops: both ends are opaque.
                        ([c[0], c[1], c[2], 1.0], [c[3], c[4], c[5], 1.0])
                    }
                };
                let rh = region_handle_of(lua, &this)?;
                let mut model = lua.app_data_mut::<Model>().expect("model");
                let d = model.region_data.entry(rh).or_default();
                d.gradient = Some(crate::script::Gradient {
                    vertical: orientation.eq_ignore_ascii_case("VERTICAL"),
                    start,
                    end,
                });
                Ok(())
            })?,
        )?;
    }

    m.set(
        "SetTexture",
        // The path form reads one argument (`0x770200`), the colour form (`0x770360`) up to four,
        // and extras such as `SetTexture(path, true)` are ignored. `SetTexture` (`0x79bb40`)
        // answers 1, or nil when the path form's file does not load, as the host's
        // `Model::texture_probe` judges; with no probe the path form answers nil.
        lua.create_function(
            |lua, (this, arg, g, b, a): (Table, Value, Value, Value, Value)| {
                let rh = region_handle_of(lua, &this)?;
                // Scoped so the model borrow ends before the layout touch; the path arm drops it
                // mid-way to call the host probe.
                let (loaded, derived) = {
                    let mut model = lua.app_data_mut::<Model>().expect("model");
                    // A file or a colour ends an atlas: the coordinates address the file again.
                    if !model.atlas_use.is_empty() {
                        model.atlas_use.remove(&rh);
                    }
                    // SetTexture drops any portrait mask and live-unit binding.
                    let data = model.region_data.entry(rh).or_default();
                    data.circular = false;
                    data.portrait_unit = None;
                    // SetTexture clears the desaturation: `0x770200` writes the shader slot
                    // (`+0x128`) from an argument the binding (`0x79bb40`) always passes NULL. The
                    // same path returns first (`0x770225`) and keeps it, nil or "" clear it, and
                    // the colour form (`0x770360`) never writes it.
                    let same_path = matches!((&arg, &data.texture),
                    (Value::String(s), Some(cur)) if s.to_str().is_ok_and(|s| *s == **cur));
                    // `lua_isnumber` is the reference's gate and it **coerces**, so a numeric
                    // *string* is the colour form there too — which is the form pfUI's config
                    // swatches use: `strsplit(",", "0.05,0.15,0.15,0.75")` hands `SetTexture`
                    // four strings (`modules/gui.lua:188`). Reading the first of those as a file
                    // path left every colour swatch in its options panel black until it was
                    // clicked, the click being the one path that passes real numbers.
                    //
                    // A numeric second argument is required as well, so a one-argument path that
                    // happens to look like a number stays a path.
                    let numeric = |v: &Value| {
                        crate::script::binding_abi::coerced_opt_number(lua, v).is_some()
                    };
                    let colour_form = numeric(&arg) && numeric(&g);
                    if !same_path && !colour_form {
                        data.desaturated = false;
                        data.desaturation = 0.0;
                    }
                    // An anchored region with an axis sized 0 takes that span from its art, so a
                    // new texture moves it; an anchorless region never resolves, so for it this
                    // is only a paint.
                    let derived = !data.anchors.is_empty()
                        && data.size.is_none_or(|(w, h)| w == 0.0 || h == 0.0);
                    // Both forms write the one texture slot (`+0xcc`), a file or an 8×8 solid, so
                    // each clears the other; neither touches the vertex colour (`+0xb8`), so a
                    // tint outlives its art.
                    let loaded = match &arg {
                        // The colour form, the only one to read the trailing three; a non-number
                        // there takes the default a missing one does. `lua_isnumber` is the gate
                        // and it *coerces*, so a numeric string is a value here, not a default —
                        // one `lua_tonumber` answers both halves, since the shapes differ only in
                        // what a failed conversion falls back to.
                        _ if colour_form => {
                            let chan = |v: &Value, dflt: f32| {
                                crate::script::binding_abi::coerced_opt_number(lua, v)
                                    .map_or(dflt, |n| n as f32)
                            };
                            data.fill = Some([
                                as_f32(lua, &arg),
                                chan(&g, 0.0),
                                chan(&b, 0.0),
                                chan(&a, 1.0),
                            ]);
                            data.texture = None;
                            true
                        }
                        // "" clears, as nil does (stock `QuestLogFrame.lua:166`), and answers nil
                        // like a failed load; the reference's answer for "" is untraced.
                        Value::String(s) if s.to_str()?.is_empty() => {
                            data.texture = None;
                            data.fill = None;
                            false
                        }
                        // Ask the probe before writing: on a failed load the reference returns 0
                        // and keeps the texture it had (`0x770288`, `0x77028e`-`0x7702b2`). With
                        // no probe the path is stored, though the answer is nil.
                        Value::String(s) => {
                            let path = s.to_str()?.to_string();
                            drop(model);
                            let resolvable = {
                                let model = lua.app_data_ref::<Model>().expect("model");
                                model
                                    .texture_probe
                                    .as_ref()
                                    .is_none_or(|probe| probe(&path))
                            };
                            let mut model = lua.app_data_mut::<Model>().expect("model");
                            let had_probe = model.texture_probe.is_some();
                            if resolvable {
                                let data = model.region_data.entry(rh).or_default();
                                data.texture = Some(path);
                                data.fill = None;
                            }
                            resolvable && had_probe
                        }
                        // A lone number of 2 or more is a later-era **file id**, not a colour: the
                        // colour form above needs two numbers, so this reached the `_` arm and did
                        // nothing at all. `script/file_ids.rs` carries the rule and the table.
                        Value::Number(_) | Value::Integer(_)
                            if crate::script::binding_abi::coerced_opt_number(lua, &arg)
                                .is_some_and(crate::script::file_ids::is_file_id) =>
                        {
                            let id = crate::script::binding_abi::coerced_opt_number(lua, &arg)
                                .unwrap_or(0.0) as u32;
                            match crate::script::file_ids::path_for_file_id(id) {
                                Some(path) => {
                                    data.texture = Some(path.to_string());
                                    data.fill = None;
                                    true
                                }
                                None => {
                                    // Nothing drawn and a word about it: a wrong texture is harder
                                    // to notice than a missing one, and the warning is what says
                                    // which id to add.
                                    data.texture = None;
                                    data.fill = None;
                                    model.record_warning(format!(
                                        "SetTexture: file id {id} is not one this client knows a \
                                         path for (script/file_ids.rs); nothing drawn"
                                    ));
                                    false
                                }
                            }
                        }
                        // nil clears, so the region draws nothing, and answers 1 (`0x79bb40`).
                        Value::Nil => {
                            data.texture = None;
                            data.fill = None;
                            true
                        }
                        _ => false,
                    };
                    (loaded, derived)
                };
                // Only the art-sized shape can move; touching the layout on every repaint would
                // reopen the resolve's change gate each frame.
                if derived {
                    lua.app_data_mut::<Model>()
                        .expect("model")
                        .touch_layout_region(rh);
                }
                Ok(if loaded {
                    Value::Number(1.0)
                } else {
                    Value::Nil
                })
            },
        )?,
    )?;

    // SetDesaturated(flag) (`0x79c1e0`), Texture only, answers shaderSupported, which stock
    // `ItemButtonTemplate.lua:69` reads to fall back to a grey tint; the renderer greys the texel,
    // so this answers 1. The flag is `GetBoolOrDefault` (`0x6f1c10`, default 1, jump table
    // `0x6f1ce8`): no argument is on, hence the `MultiValue`, nil is off, a number truncating to 0
    // is off (`0x6f3620`, `0x40a2b0`), and a table, function or userdata is on. Every string is on
    // here; the reference's string arm (`0x6f1c51`, against `0x871460` and `0x853758`) is not.
    m.set(
        "SetDesaturated",
        lua.create_function(|lua, args: MultiValue| {
            let mut args = args.into_iter();
            let this: Table = match args.next() {
                Some(Value::Table(t)) => t,
                _ => return Ok(Value::Nil),
            };
            let on = match args.next() {
                None => true,
                Some(Value::Nil) => false,
                Some(Value::Boolean(b)) => b,
                Some(Value::Integer(i)) => i != 0,
                Some(Value::Number(n)) => n.trunc() != 0.0,
                Some(_) => true,
            };
            let rh = region_handle_of(lua, &this)?;
            let mut model = lua.app_data_mut::<Model>().expect("model");
            // One setting with `SetDesaturation`: on reads back as 1, off as 0, so off also
            // clears a partial amount.
            let d = model.region_data.entry(rh).or_default();
            d.desaturated = on;
            d.desaturation = if on { 1.0 } else { 0.0 };
            // 1, not true: the reference pushes the number 1 (`0x6f3810`).
            Ok(Value::Number(1.0))
        })?,
    )?;

    // AddMaskTexture(mask) / RemoveMaskTexture(mask), Texture only, **beyond 1.12** (surface row
    // in `script/tests/widget_surface.rs`): the later-era way to shape a texture by another
    // region's alpha. 1.12 has no masking at all — its one masked thing is the minimap disc, cut
    // engine-side — and nothing can stand in for it, because the whole point is that a
    // *rectangular* texture draws as a non-rectangular shape.
    //
    // It is built rather than refused because a seamless world map is exactly that operation: a
    // zone's art is a rectangle of parchment and the map wants it clipped to the zone's coastline,
    // so without this every zone draws as an overlapping paper rectangle with its neighbours'
    // oceans and labels showing through. OpenMapClassic's own changelog names the symptom ("no
    // overlapping parchment rectangles / duplicated sea labels").
    //
    // The argument is the mask region itself, so the list stores handles and the resolved art and
    // rect are read at extract time — a mask that moves or changes art moves the cut with it,
    // which is what a panning map needs. A non-region argument is ignored rather than raised on:
    // every caller is `if mask then tex:AddMaskTexture(mask) end`, and the masks here come from
    // generated media that may simply not ship. `RemoveMaskTexture()` with no argument at all
    // removes every mask; an explicit nil is the ignored case above, so a caller passing a mask
    // variable that happens to be nil does not lose the others.
    for (name, add) in [("AddMaskTexture", true), ("RemoveMaskTexture", false)] {
        m.set(
            name,
            lua.create_function(move |lua, (this, mask): (Table, MultiValue)| {
                let rh = region_handle_of(lua, &this)?;
                let Some(mask) = mask.into_iter().next() else {
                    if !add {
                        let mut model = lua.app_data_mut::<Model>().expect("model");
                        if let Some(d) = model.region_data.get_mut(&rh) {
                            d.masks.clear();
                        }
                    }
                    return Ok(());
                };
                let Value::Table(t) = mask else {
                    return Ok(());
                };
                let Ok(mh) = region_handle_of(lua, &t) else {
                    return Ok(());
                };
                let mut model = lua.app_data_mut::<Model>().expect("model");
                let d = model.region_data.entry(rh).or_default();
                if add {
                    if !d.masks.contains(&mh) {
                        d.masks.push(mh);
                    }
                } else {
                    d.masks.retain(|&h| h != mh);
                }
                Ok(())
            })?,
        )?;
    }

    // SetRotation(radians) / GetRotation(), Texture only, **beyond 1.12**: 1.12 registers
    // `SetRotation` on PlayerModel alone (`0x84f1fc`), so a Texture there cannot turn. The
    // renderer has carried `RegionData::rotation` since the minimap arrow, which is drawn by the
    // host; this is the Lua setter for it, and the quad path already negates it for the pass's
    // clockwise convention. Counterclockwise-positive, as the later-era method is.
    m.set(
        "SetRotation",
        lua.create_function(|lua, (this, radians): (Table, Option<f32>)| {
            let rh = region_handle_of(lua, &this)?;
            let mut model = lua.app_data_mut::<Model>().expect("model");
            // A non-finite angle would rotate the quad's corners to NaN and drop it silently.
            let r = radians.filter(|r| r.is_finite()).unwrap_or(0.0);
            model.region_data.entry(rh).or_default().rotation = r;
            Ok(())
        })?,
    )?;
    m.set(
        "GetRotation",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(model.region_data.get(&rh).map_or(0.0, |d| d.rotation))
        })?,
    )?;

    // SetDesaturation(amount) / GetDesaturation(), Texture only, **beyond 1.12**: the later-era
    // *fractional* form of `SetDesaturated` above, 0 full colour and 1 fully grey.
    //
    // This renderer greys all-or-nothing (one material flag, not a blend weight), so a fraction is
    // taken as on past the midpoint. That is a real approximation and it is the honest one
    // available: the alternative is refusing the method, and a caller's only use of it is to dim
    // art it has already decided to dim — OpenMapClassic desaturates its minimap tiles by a fixed
    // 0.5 so the painted map reads over them. The getter answers back what was set, not the
    // rounded flag, so a caller reading its own value sees its own number.
    m.set(
        "SetDesaturation",
        lua.create_function(|lua, (this, amount): (Table, Option<f32>)| {
            let rh = region_handle_of(lua, &this)?;
            let mut model = lua.app_data_mut::<Model>().expect("model");
            let a = amount
                .filter(|a| a.is_finite())
                .unwrap_or(0.0)
                .clamp(0.0, 1.0);
            let d = model.region_data.entry(rh).or_default();
            d.desaturation = a;
            d.desaturated = a > 0.5;
            Ok(())
        })?,
    )?;
    m.set(
        "GetDesaturation",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(model.region_data.get(&rh).map_or(0.0, |d| d.desaturation))
        })?,
    )?;

    // SetHorizTile/SetVertTile and their getters, Texture only, **beyond 1.12**: repeat the art
    // across the region at its own texel size instead of stretching it to fit.
    //
    // 1.12 reaches the same end through `SetTexCoord(0, n, 0, 1)` — UVs past the texture, which is
    // the idiom this renderer already keys its wrap mode on (`extract::tiling_axes`) — but it has
    // no switch that says "however many times it takes", because that count depends on the art's
    // texel size and 1.12's Lua is never told it. So the flag is carried and the host computes the
    // count once the art has loaded. An explicit `SetTexCoord` wins, because it names the count.
    for (name, vertical) in [("SetHorizTile", false), ("SetVertTile", true)] {
        m.set(
            name,
            lua.create_function(move |lua, (this, on): (Table, Option<bool>)| {
                let rh = region_handle_of(lua, &this)?;
                let mut model = lua.app_data_mut::<Model>().expect("model");
                let d = model.region_data.entry(rh).or_default();
                let on = on.unwrap_or(false);
                if vertical {
                    d.tile.1 = on;
                } else {
                    d.tile.0 = on;
                }
                Ok(())
            })?,
        )?;
    }
    for (name, vertical) in [("GetHorizTile", false), ("GetVertTile", true)] {
        m.set(
            name,
            lua.create_function(move |lua, this: Table| {
                let rh = region_handle_of(lua, &this)?;
                let model = lua.app_data_ref::<Model>().expect("model");
                Ok(model.region_data.get(&rh).is_some_and(|d| {
                    if vertical {
                        d.tile.1
                    } else {
                        d.tile.0
                    }
                }))
            })?,
        )?;
    }

    // SetStartPoint / SetEndPoint / SetThickness / GetThickness, the `Line` region's own four,
    // **beyond 1.12** (surface rows in `script/tests/widget_surface.rs`): 1.12 has no line
    // primitive at all, and a texture cannot stand in for one — a line between two moving points
    // is a rotated quad whose angle and length both change, which no rect-anchored texture
    // expresses.
    //
    // They sit on the Texture table because a `Line` *is* a Texture here
    // (`RegionData::line`): callers paint one with `SetTexture`/`SetColorTexture`/
    // `SetVertexColor` exactly as they paint a texture, and the shared table is what makes that
    // work. A plain Texture therefore answers them too and the geometry is simply never read,
    // which is the same inert sharing the title region already has.
    //
    // `SetStartPoint(relativePoint, relativeTo, x, y)` is **not** `SetPoint`: the point names a
    // place on the *target*, and nothing on the line, because a line has ends rather than edges.
    // A missing target is the line's own owner frame, which is what a two-argument call means.
    for (name, is_start) in [("SetStartPoint", true), ("SetEndPoint", false)] {
        m.set(
            name,
            lua.create_function(
                move |lua, (this, point, rel, x, y): (Table, Value, Value, Value, Value)| {
                    let rh = region_handle_of(lua, &this)?;
                    let point = match &point {
                        Value::String(s) => {
                            crate::script::object::point_from_str(s.to_str()?.as_ref())
                        }
                        _ => None,
                    };
                    // An unknown point name is the reference's own fall-through to the first
                    // slot, which is what an addon's typo gets from `SetPoint` too.
                    let point = point.unwrap_or(crate::layout::Point::TopLeft);
                    let relative_to = match &rel {
                        Value::Table(t) => crate::script::object::decode_id(t).ok(),
                        // A name resolves through the same `_G` lookup `SetScrollChild`'s does;
                        // an unknown one leaves the end on the owner, which is where a nil target
                        // puts it. No caller in the corpus passes a name — every one passes the
                        // frame — so this exists for the shape rather than for a call site.
                        Value::String(s) => {
                            let name = s.to_str()?.to_string();
                            let prefetched = crate::script::object::prefetch_named_target(
                                lua,
                                name.as_str(),
                                None,
                            );
                            let model = lua.app_data_ref::<Model>().expect("model");
                            crate::script::object::resolve_named_target(&model, &prefetched)
                        }
                        _ => None,
                    };
                    let end = crate::script::LineEnd {
                        relative_point: point,
                        relative_to,
                        x: as_f32(lua, &x),
                        y: as_f32(lua, &y),
                    };
                    let mut model = lua.app_data_mut::<Model>().expect("model");
                    let d = model.region_data.entry(rh).or_default();
                    let mut line = d.line.unwrap_or_default();
                    if is_start {
                        line.start = Some(end);
                    } else {
                        line.end = Some(end);
                    }
                    d.line = Some(line);
                    Ok(())
                },
            )?,
        )?;
    }
    m.set(
        "SetThickness",
        lua.create_function(|lua, (this, thickness): (Table, Option<f32>)| {
            let rh = region_handle_of(lua, &this)?;
            let mut model = lua.app_data_mut::<Model>().expect("model");
            let d = model.region_data.entry(rh).or_default();
            let mut line = d.line.unwrap_or_default();
            // A non-finite or negative thickness would make the quad's corners meaningless; the
            // reference's own floor is a hairline, which is 1.
            line.thickness = thickness
                .filter(|t| t.is_finite() && *t > 0.0)
                .unwrap_or(1.0);
            d.line = Some(line);
            Ok(())
        })?,
    )?;
    m.set(
        "GetThickness",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(model
                .region_data
                .get(&rh)
                .and_then(|d| d.line)
                .map_or(1.0, |l| l.thickness))
        })?,
    )?;

    // GetTexture (`0x79ba70`), Texture only, answers one value: "Solid Texture" for the colour
    // form (`0x835708`), not nil, and a path cut at its last `.` (`0x79baf0`), even a dot in a
    // directory name, as the client cuts it.
    m.set(
        "GetTexture",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            let model = lua.app_data_mut::<Model>().expect("model");
            let Some(data) = model.region_data.get(&rh) else {
                // An untouched region: no art, no fill. See the solid-quad note below.
                return Ok(is_editbox_solid_quad(&model, rh).then(|| "Solid Texture".to_string()));
            };
            if data.fill.is_some() {
                return Ok(Some("Solid Texture".to_string()));
            }
            if let Some(t) = &data.texture {
                return Ok(Some(match t.rfind('.') {
                    Some(i) => t[..i].to_string(),
                    None => t.clone(),
                }));
            }
            // Neither art nor fill. The four quads a `CSimpleEditBox` ctor builds — the three
            // selection highlights (`0x779c41`) and the caret (`0x779c86`) — are *colour-set*
            // textures there, not empty ones, so the reference answers them `"Solid Texture"`
            // (the string is in `WoW.exe`). They paint host-side here and carry no fill, which
            // left them answering nil.
            //
            // That is not a cosmetic difference. `GetRegions` lists them first on an EditBox, and
            // the idiom for finding a frame's art is to walk the regions and filter on
            // `GetTexture()` — pfUI's `GetNoNameObject` (`api/api.lua:1719`) does exactly that,
            // and reads a **nil** texture as "no name to check, this one matches". So the first
            // thing it found inside a money-input box was our caret, which it then showed and
            // re-anchored as the gold coin; the silver and copper boxes anchor off that icon in
            // turn, so all three collapsed and grom's trade window had no money row at all.
            Ok(is_editbox_solid_quad(&model, rh).then(|| "Solid Texture".to_string()))
        })?,
    )?;

    // SetAlphaGradient(start, length), a FontString's write-on reveal: answers whether `start` is
    // still inside the text in chars, and stock `QuestFrame.lua:558` advances until it is not.
    m.set(
        "SetAlphaGradient",
        lua.create_function(|lua, (this, start, length): (Table, f32, f32)| {
            let rh = region_handle_of(lua, &this)?;
            let mut model = lua.app_data_mut::<Model>().expect("model");
            let data = model.region_data.entry(rh).or_default();
            data.alpha_gradient = Some((start, length));
            let chars = data.text.as_deref().map_or(0, |t| t.chars().count());
            Ok(start < chars as f32)
        })?,
    )?;

    // SetBlendMode (`0x79a950`, the alphaMode enum `0x811aa8`) stores the mode as given; an
    // unknown name leaves it alone, as the enum lookup does. Only ADD draws differently here, the
    // others as straight alpha.
    m.set(
        "SetBlendMode",
        lua.create_function(|lua, (this, mode): (Table, String)| {
            let rh = region_handle_of(lua, &this)?;
            let mut model = lua.app_data_mut::<Model>().expect("model");
            if let Some(blend) = BlendMode::parse(&mode) {
                model.region_data.entry(rh).or_default().blend = blend;
            }
            Ok(())
        })?,
    )?;
    // GetBlendMode (`0x79a890`, table `0x87c128`): one string, the enum's spelling, "BLEND" when
    // never set (the ctor's `[+0xd0] = 2`, `0x76fc64`). The reference's nil, for a mode outside
    // its table, cannot arise from the five modes here.
    m.set(
        "GetBlendMode",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(model
                .region_data
                .get(&rh)
                .map_or(BlendMode::default(), |d| d.blend)
                .name())
        })?,
    )?;

    // SetTexCoordModifiesRect/GetTexCoordModifiesRect (`0x79c080`/`0x79c120`, table `0x87c128`):
    // the setter is the only writer of `[texture+0x124]`, the getter answers 1 or nil. Stored, not
    // applied: there a set flag makes `SetTexCoord` re-derive the rect from the UV quad
    // (`0x770462`).
    m.set(
        "SetTexCoordModifiesRect",
        lua.create_function(|lua, (this, arg): (Table, Value)| {
            let rh = region_handle_of(lua, &this)?;
            // `GetBoolOrDefault` (`0x6f1c10`) with default 1 (`0x79c105`), but a missing argument
            // arrives here as nil and reads false, where the reference sets the flag.
            let on = crate::script::binding_abi::bool_or_default(Some(&arg), false);
            let mut model = lua.app_data_mut::<Model>().expect("model");
            model
                .region_data
                .entry(rh)
                .or_default()
                .tex_coord_modifies_rect = on;
            Ok(())
        })?,
    )?;
    m.set(
        "GetTexCoordModifiesRect",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(crate::script::binding_abi::flag(
                model
                    .region_data
                    .get(&rh)
                    .is_some_and(|d| d.tex_coord_modifies_rect),
            ))
        })?,
    )?;

    m.set(
        "SetDrawLayer",
        lua.create_function(|lua, (this, layer, sub): (Table, String, Option<i64>)| {
            let rh = region_handle_of(lua, &this)?;
            let dl = draw_layer_from_str(&layer)
                .ok_or_else(|| mlua::Error::runtime(format!("unknown draw layer '{layer}'")))?;
            let mut model = lua.app_data_mut::<Model>().expect("model");
            if let Some(region) = model.arena.region_mut(rh) {
                region.draw_layer = dl;
                if let Some(s) = sub {
                    region.sub_level = s.clamp(i64::from(i8::MIN), i64::from(i8::MAX)) as i8;
                }
            }
            Ok(())
        })?,
    )?;

    // GetDrawLayer (Texture `0x79a6c0`, FontString `0x79c660`): the layer name alone, since
    // 1.12's pair is layer-only; the sub-level `SetDrawLayer` accepts is not 1.12's.
    m.set(
        "GetDrawLayer",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model");
            let dl = model
                .arena
                .region(rh)
                .map_or(crate::order::DrawLayer::Artwork, |r| r.draw_layer);
            Ok(draw_layer_name(dl))
        })?,
    )?;

    // No Texture `SetRotation`: 1.12 registers it only on PlayerModel (`0x505f00`, table
    // `0x84f1fc`), in neither region map (`0x87c128`, `0xcf5400`).

    // SetTexCoord(left, right, top, bottom), XML `<TexCoords>`: a UV sub-rect in 0..1, origin top
    // left. SetTexCoord(ULx, ULy, LLx, LLy, URx, URy, LRx, LRy): any UV quad, as stock
    // `TaxiFrame.lua:223` draws route lines, stored per corner in screen winding.
    m.set(
        "SetTexCoord",
        // Each coordinate is a bare `lua_tonumber` (`0x79beb0`), so nil or a table is 0; only the
        // count is gated, 4 or 8 (`0x79bf5d`).
        lua.create_function(|lua, (this, args): (Table, mlua::Variadic<Value>)| {
            let rest: Vec<f32> = args.iter().map(|v| as_f32(lua, v)).collect();
            let rh = region_handle_of(lua, &this)?;
            let coords = match rest.len() {
                4 => Some(TexCoords::Rect([rest[0], rest[1], rest[2], rest[3]])),
                // The arguments come UL, LL, UR, LR; `TexCoords::Corners` stores TL, TR, BR, BL.
                8 => Some(TexCoords::Corners([
                    [rest[0], rest[1]], // UL → TL
                    [rest[4], rest[5]], // UR → TR
                    [rest[6], rest[7]], // LR → BR
                    [rest[2], rest[3]], // LL → BL
                ])),
                // No arguments resets to the full texture, which is not 1.12's: its gate takes 4
                // or 8.
                0 => None,
                n => {
                    return Err(mlua::Error::runtime(format!(
                        "SetTexCoord: expected 4 (edges) or 8 (corner pairs) args, got {n}"
                    )))
                }
            };
            let mut model = lua.app_data_mut::<Model>().expect("model");
            // Under an atlas the arguments address the art, so they are kept as asked and
            // stored as the part of the file they select.
            let coords = if model.atlas_use.is_empty() {
                coords
            } else {
                match model.atlas_use.get_mut(&rh) {
                    Some(atlas) => {
                        atlas.asked = coords;
                        Some(atlas.in_file(coords))
                    }
                    None => coords,
                }
            };
            model.region_data.entry(rh).or_default().tex_coords = coords;
            Ok(())
        })?,
    )?;

    // GetTexCoord: the four corners, the full texture when never set.
    m.set(
        "GetTexCoord",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model");
            // Eight values in the order of `SetTexCoord`'s usage string (`0x87c538`): ULx, ULy,
            // LLx, LLy, URx, URy, LRx, LRy. The four-edge form is setter-only.
            // Under an atlas, what the script asked for, not the part of the file it selects.
            let stored = match model.atlas_use.get(&rh) {
                Some(atlas) => atlas.asked,
                None => model.region_data.get(&rh).and_then(|d| d.tex_coords),
            };
            let corners = stored.map_or([[0.0, 0.0], [0.0, 1.0], [1.0, 0.0], [1.0, 1.0]], |tc| {
                match tc {
                    // Stored as TL, TR, BR, BL; Lua wants UL, LL, UR, LR.
                    crate::script::types::TexCoords::Corners(c) => [c[0], c[3], c[1], c[2]],
                    crate::script::types::TexCoords::Rect(_) => {
                        let [l, r, t, b] = tc.edges();
                        [[l, t], [l, b], [r, t], [r, b]]
                    }
                }
            });
            Ok((
                corners[0][0],
                corners[0][1],
                corners[1][0],
                corners[1][1],
                corners[2][0],
                corners[2][1],
                corners[3][0],
                corners[3][1],
            ))
        })?,
    )?;
    Ok(())
}

impl crate::script::UiScript {
    /// Install the host's texture-path check behind the path form of `SetTexture`'s 1-or-nil
    /// answer; without one every path answers nil.
    pub fn set_texture_probe(&mut self, probe: crate::script::TextureProbe) {
        self.model_mut().texture_probe = Some(probe);
    }

    /// Install the host's font-path check behind `SetFont`'s 1-or-nil answer; without one every
    /// non-empty path answers 1.
    pub fn set_font_probe(&mut self, probe: crate::script::FontProbe) {
        self.model_mut().font_probe = Some(probe);
    }

    /// Install the host's texel-size check, which lets an axis sized 0 take its span from the art
    /// as `CSimpleTexture::GetWidth` (`0x770720`) falls back to the texels; without one such a
    /// region stays where it was.
    pub fn set_texture_size_probe(&mut self, probe: crate::script::TextureSizeProbe) {
        let mut model = self.model_mut();
        model.texture_size_probe = Some(probe);
        // Every art-sized region's span just changed its answer, and neither the node hashes nor
        // the gate's fingerprint read the probe: forget both, so the next resolve derives in full
        // scope. The live client installs this before the interface loads; a harness that
        // installs it after (`tick_bench`) left 48 art-sized textures rectless, which
        // `WOW_LAYOUT_VERIFY` reported as a red at HEAD for three weeks.
        model.touch_layout();
        model.layout_fingerprint = None;
        model.layout_scope.invalidate();
    }
}

/// Whether `rh` is one of the four solid quads a `CSimpleEditBox` ctor gives every EditBox: the
/// three selection highlights (`E+0x350`/`0x354`/`0x358`) and the caret (`E+0x368`).
///
/// They paint host-side here and so carry no texture and no fill, but the reference builds them as
/// colour-set textures — see the comment at `GetTexture`'s use of this.
fn is_editbox_solid_quad(model: &Model, rh: crate::widget::RegionHandle) -> bool {
    let Some(owner) = model.arena.region(rh).map(|r| r.owner) else {
        return false;
    };
    let Some(frame) = model.arena.frame(owner) else {
        return false;
    };
    match &frame.kind_state {
        crate::script::KindState::EditBox(e) => {
            e.caret_region == Some(rh) || e.selection_regions.contains(&Some(rh))
        }
        _ => false,
    }
}

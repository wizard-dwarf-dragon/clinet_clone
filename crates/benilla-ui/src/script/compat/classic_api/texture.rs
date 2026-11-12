//! `C_Texture`: the atlas registry, and `IsDesaturateSupported`.
//!
//! An atlas is a name for a rectangle inside a texture file. The modern client publishes its
//! names from a table (`UiTextureAtlas`/`UiTextureAtlasMember`) that arrived in 4.x; 1.12 ships
//! no such table and no such sheets, so the registry starts **empty** and holds only what a
//! script adds with `C_Texture.RegisterAtlas`. Every getter answers out of that one list, so
//! `GetAtlasExists` and `GetAtlasInfo` cannot disagree.
//!
//! **Why an unknown name is nil and the namespace is present.** The presence of the getter is
//! what lets a caller's guard work. Measured, in the addon this was found with:
//!
//! ```text
//! if look.atlas and (not C_Texture or not C_Texture.GetAtlasInfo
//!                    or C_Texture.GetAtlasInfo(look.atlas)) then
//!     tex:SetAtlas(look.atlas)
//! else
//!     tex:SetTexture(look.texture or look.fallback or ...)
//! ```
//!
//! With the namespace absent the first two disjuncts are true, so it called `SetAtlas` on a
//! client that has no such method and raised inside the addon's own startup, which caught it
//! and left the whole addon disabled. With the getter answering nil the fallback texture is
//! drawn, which is what the author meant; every other atlas guard in the corpus has that shape.
//! The same guard is why no name is built in: a name this registry knew would send such a
//! caller down the `SetAtlas` branch for art this client does not ship.
//!
//! **`Texture:SetAtlas`** draws a registered atlas: the file, and the rectangle as the texture's
//! coordinates. While the atlas stands, `SetTexCoord` addresses the art rather than the file
//! ([`AtlasUse`]), and `SetTexture` ends it. An unknown name leaves the texture as it was, which
//! with an empty registry is every name a script did not register itself.
//!
//! Names compare without case. A registered atlas has negative ids — the sheet id numbers the
//! distinct files in the order they were first named, the element id numbers the registrations —
//! and registering a name again replaces its rectangle and keeps both.

use mlua::{Lua, ObjectLike, Table, Value};

use crate::script::model::Model;
use crate::script::region::region_handle_of;
use crate::script::types::TexCoords;
use crate::script::REG_TEXTURE_METHODS;

/// One registered atlas.
#[derive(Debug, Clone)]
pub(crate) struct Atlas {
    /// The name as the script last spelled it.
    name: String,
    file: String,
    width: f64,
    height: f64,
    /// Left, right, top, bottom, each 0..1 of the file.
    coords: [f64; 4],
    tiles: (bool, bool),
    sheet_id: i64,
    element_id: i64,
}

/// A texture showing an atlas: the name `GetAtlas` answers and the rectangle of the file the art
/// occupies, which is what the texture's coordinates are relative to while the atlas stands.
#[derive(Debug, Clone)]
pub(crate) struct AtlasUse {
    name: String,
    /// Left, right, top, bottom of the art, each 0..1 of the file.
    rect: [f32; 4],
    /// The coordinates the script last passed `SetTexCoord`, in art space; `None` is the whole
    /// art.
    pub(crate) asked: Option<TexCoords>,
}

impl AtlasUse {
    /// `coords`, which address the art, as the part of the file they select.
    pub(crate) fn in_file(&self, coords: Option<TexCoords>) -> TexCoords {
        let [l, r, t, b] = self.rect;
        let u = |x: f32| l + x * (r - l);
        let v = |y: f32| t + y * (b - t);
        match coords {
            None => TexCoords::Rect(self.rect),
            Some(TexCoords::Rect([cl, cr, ct, cb])) => {
                TexCoords::Rect([u(cl), u(cr), v(ct), v(cb)])
            }
            Some(TexCoords::Corners(c)) => TexCoords::Corners(c.map(|[x, y]| [u(x), v(y)])),
        }
    }
}

/// A number, or a string that reads as one, as the reference's argument check takes them.
fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Integer(i) => Some(*i as f64),
        Value::Number(n) if n.is_finite() => Some(*n),
        Value::String(s) => s.to_str().ok()?.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn text(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.to_str().ok()?.to_string()),
        _ => None,
    }
}

fn truthy(value: &Value) -> bool {
    !matches!(value, Value::Nil | Value::Boolean(false))
}

/// The registry row a name answers, compared without case.
fn find<'a>(model: &'a Model, name: &Value) -> Option<&'a Atlas> {
    let name = text(name)?;
    model
        .atlases
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(&name))
}

const REGISTER_USAGE: &str = "Usage: C_Texture.RegisterAtlas(name, file, width, height, left, \
                              right, top, bottom [, tilesHorizontally, tilesVertically])";

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    t.set(
        "GetAtlasInfo",
        lua.create_function(|lua, name: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(atlas) = find(&model, &name) else {
                return Ok(Value::Nil);
            };
            let out = lua.create_table()?;
            out.set("elementName", atlas.name.as_str())?;
            out.set("width", atlas.width)?;
            out.set("height", atlas.height)?;
            out.set("leftTexCoord", atlas.coords[0])?;
            out.set("rightTexCoord", atlas.coords[1])?;
            out.set("topTexCoord", atlas.coords[2])?;
            out.set("bottomTexCoord", atlas.coords[3])?;
            out.set("tilesHorizontally", atlas.tiles.0)?;
            out.set("tilesVertically", atlas.tiles.1)?;
            out.set("filename", atlas.file.as_str())?;
            Ok(Value::Table(out))
        })?,
    )?;

    t.set(
        "GetAtlasExists",
        lua.create_function(|lua, name: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(find(&model, &name).is_some())
        })?,
    )?;

    t.set(
        "GetAtlasID",
        lua.create_function(|lua, name: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(find(&model, &name).map(|a| a.sheet_id))
        })?,
    )?;

    t.set(
        "GetAtlasElementID",
        lua.create_function(|lua, name: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(find(&model, &name).map(|a| a.element_id))
        })?,
    )?;

    t.set(
        "GetAtlasElements",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let mut names: Vec<&str> = model.atlases.iter().map(|a| a.name.as_str()).collect();
            names.sort_by_key(|n| n.to_ascii_lowercase());
            lua.create_sequence_from(names)
        })?,
    )?;

    t.set(
        "RegisterAtlas",
        lua.create_function(|lua, args: mlua::Variadic<Value>| {
            let usage = || mlua::Error::runtime(REGISTER_USAGE);
            let arg = |i: usize| args.get(i).unwrap_or(&Value::Nil);
            let name = text(arg(0)).filter(|n| !n.is_empty()).ok_or_else(usage)?;
            let file = text(arg(1)).filter(|f| !f.is_empty()).ok_or_else(usage)?;
            let mut numbers = [0.0f64; 6];
            for (slot, i) in numbers.iter_mut().zip(2..8) {
                *slot = number(arg(i)).ok_or_else(usage)?;
            }
            let [width, height, left, right, top, bottom] = numbers;
            let tiles = (truthy(arg(8)), truthy(arg(9)));

            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            // Inline `|A` markup reads the same registration through the host's text layer.
            model.inline_atlases.set(
                &name,
                crate::markup::AtlasArt {
                    file: file.clone(),
                    width: width as f32,
                    height: height as f32,
                    coords: [left, right, top, bottom].map(|c| c as f32),
                },
            );
            model.forget_atlas_markup_measures();
            let sheet_id = model
                .atlases
                .iter()
                .find(|a| a.file.eq_ignore_ascii_case(&file))
                .map(|a| a.sheet_id);
            if let Some(known) = model
                .atlases
                .iter_mut()
                .find(|a| a.name.eq_ignore_ascii_case(&name))
            {
                known.name = name;
                known.file = file;
                known.width = width;
                known.height = height;
                known.coords = [left, right, top, bottom];
                known.tiles = tiles;
                return Ok(true);
            }
            let sheet_id = sheet_id
                .unwrap_or_else(|| model.atlases.iter().map(|a| a.sheet_id).min().unwrap_or(0) - 1);
            let element_id = -(model.atlases.len() as i64) - 1;
            model.atlases.push(Atlas {
                name,
                file,
                width,
                height,
                coords: [left, right, top, bottom],
                tiles,
                sheet_id,
                element_id,
            });
            Ok(true)
        })?,
    )?;

    Ok(t)
}

/// `IsDesaturateSupported()`: 1. The UI pass greys a texel in its own shader on every adapter
/// it runs on, which is the same fact `Texture:SetDesaturated` reports.
pub(super) fn install_globals(lua: &Lua) -> mlua::Result<()> {
    lua.globals()
        .set("IsDesaturateSupported", lua.create_function(|_, ()| Ok(1))?)
}

/// `Texture:SetAtlas(atlas [, useAtlasSize])`, `GetAtlas()` and `ResetTexCoord()`.
///
/// `SetAtlas` goes through the texture's own `SetTexture`, `SetWidth` and `SetHeight`, so the
/// file load, the desaturation reset and the layout touch stay those verbs'. Further arguments
/// are accepted and ignored, and a name the registry does not hold changes nothing.
pub(super) fn install_methods(lua: &Lua) -> mlua::Result<()> {
    let m: Table = lua.named_registry_value(REG_TEXTURE_METHODS)?;

    m.set(
        "SetAtlas",
        lua.create_function(|lua, (this, name, use_size): (Table, Value, Value)| {
            let rh = region_handle_of(lua, &this)?;
            let found = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                find(&model, &name).cloned()
            };
            let Some(atlas) = found else {
                return Ok(());
            };
            this.call_method::<Value>("SetTexture", atlas.file.as_str())?;
            let in_use = AtlasUse {
                name: atlas.name.clone(),
                rect: atlas.coords.map(|c| c as f32),
                asked: None,
            };
            {
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                model.region_data.entry(rh).or_default().tex_coords = Some(in_use.in_file(None));
                model.atlas_use.insert(rh, in_use);
            }
            if truthy(&use_size) {
                this.call_method::<()>("SetWidth", atlas.width)?;
                this.call_method::<()>("SetHeight", atlas.height)?;
            }
            Ok(())
        })?,
    )?;

    m.set(
        "GetAtlas",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model.atlas_use.get(&rh).map(|a| a.name.clone()))
        })?,
    )?;

    // The whole of what the texture points at: the art under an atlas, the file otherwise.
    m.set(
        "ResetTexCoord",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let whole = model.atlas_use.get_mut(&rh).map(|atlas| {
                atlas.asked = None;
                atlas.in_file(None)
            });
            model.region_data.entry(rh).or_default().tex_coords = whole;
            Ok(())
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    #[test]
    fn an_atlas_sets_the_file_and_makes_the_coordinates_address_the_art() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"C_Texture.RegisterAtlas("my-gem", "Interface\\AddOns\\Mine\\sheet", 32, 16,
                                       0.25, 0.75, 0.5, 1)
               T = CreateFrame("Frame"):CreateTexture()
               T:SetAtlas("MY-GEM", true)"#,
        )
        .unwrap();
        assert_eq!(s.eval::<String>("return T:GetAtlas()").unwrap(), "my-gem");
        assert!(s
            .eval::<bool>(r#"return T:GetTexture() == "Interface\\AddOns\\Mine\\sheet""#)
            .unwrap());
        assert_eq!(
            s.eval::<(f64, f64)>("return T:GetWidth(), T:GetHeight()")
                .unwrap(),
            (32.0, 16.0)
        );
        // Read back in art space: the whole art, then the quarter that was asked for.
        assert_eq!(
            s.eval::<(f64, f64, f64, f64)>(
                "local a,b,c,d,e,f,g,h = T:GetTexCoord() return a,b,g,h"
            )
            .unwrap(),
            (0.0, 0.0, 1.0, 1.0)
        );
        s.run("T:SetTexCoord(0, 0.5, 0, 0.5)").unwrap();
        assert_eq!(
            s.eval::<(f64, f64, f64, f64)>(
                "local a,b,c,d,e,f,g,h = T:GetTexCoord() return a,b,g,h"
            )
            .unwrap(),
            (0.0, 0.0, 0.5, 0.5)
        );
        s.run("T:ResetTexCoord()").unwrap();
        assert_eq!(
            s.eval::<(f64, f64)>("local a,b,c,d,e,f,g,h = T:GetTexCoord() return g,h")
                .unwrap(),
            (1.0, 1.0)
        );
        assert_eq!(s.eval::<String>("return T:GetAtlas()").unwrap(), "my-gem");
        // A file ends the atlas, and the coordinates address the file again.
        s.run(r#"T:SetTexture("Interface\\Icons\\Temp") T:SetTexCoord(0, 0.5, 0, 0.5)"#)
            .unwrap();
        assert!(s.eval::<bool>("return T:GetAtlas() == nil").unwrap());
        assert_eq!(
            s.eval::<(f64, f64)>("local a,b,c,d,e,f,g,h = T:GetTexCoord() return g,h")
                .unwrap(),
            (0.5, 0.5)
        );
    }

    #[test]
    fn an_unknown_atlas_leaves_the_texture_as_it_was() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"T = CreateFrame("Frame"):CreateTexture()
               T:SetTexture("Interface\\Icons\\Temp")
               T:SetAtlas("no-such-atlas", true)"#,
        )
        .unwrap();
        assert!(s.eval::<bool>("return T:GetAtlas() == nil").unwrap());
        assert!(s
            .eval::<bool>(r#"return T:GetTexture() == "Interface\\Icons\\Temp""#)
            .unwrap());
        // Without an atlas the reset is the whole file.
        s.run("T:SetTexCoord(0.1, 0.2, 0.3, 0.4) T:ResetTexCoord()")
            .unwrap();
        assert_eq!(
            s.eval::<(f64, f64, f64, f64)>(
                "local a,b,c,d,e,f,g,h = T:GetTexCoord() return a,b,g,h"
            )
            .unwrap(),
            (0.0, 0.0, 1.0, 1.0)
        );
    }

    #[test]
    fn an_unknown_atlas_is_nil_and_the_registry_starts_empty() {
        let s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>(
                "return C_Texture.GetAtlasInfo('Repair') == nil \
                    and C_Texture.GetAtlasInfo() == nil and C_Texture.GetAtlasInfo(5) == nil \
                    and C_Texture.GetAtlasExists('Repair') == false \
                    and C_Texture.GetAtlasID('Repair') == nil \
                    and C_Texture.GetAtlasElementID('Repair') == nil \
                    and table.getn(C_Texture.GetAtlasElements()) == 0 \
                    and IsDesaturateSupported() == 1"
            )
            .unwrap());
    }

    #[test]
    fn a_registered_atlas_answers_by_any_case_and_keeps_its_ids_when_replaced() {
        let s = UiScript::new().unwrap();
        s.run(
            "A = C_Texture.RegisterAtlas('my-Gem', 'Interface\\\\AddOns\\\\X\\\\sheet', \
                                         32, 32, 0, 0.25, 0, 0.25) \
             B = C_Texture.RegisterAtlas('my-bar', 'interface\\\\addons\\\\x\\\\SHEET', \
                                         64, 8, 0.5, 1, 0, 0.125, true) \
             C = C_Texture.RegisterAtlas('Other', 'Interface\\\\AddOns\\\\X\\\\two', \
                                         16, 16, 0, 1, 0, 1)",
        )
        .unwrap();
        assert!(s.eval::<bool>("return A == true and B == true").unwrap());
        assert_eq!(
            s.eval::<(String, f64, f64, f64, bool, bool, String)>(
                "local i = C_Texture.GetAtlasInfo('MY-GEM') \
                 return i.elementName, i.width, i.rightTexCoord, i.bottomTexCoord, \
                        i.tilesHorizontally, i.file == nil, i.filename"
            )
            .unwrap(),
            (
                "my-Gem".into(),
                32.0,
                0.25,
                0.25,
                false,
                true,
                "Interface\\AddOns\\X\\sheet".into()
            )
        );
        // Two names on one file share a sheet id; ids are negative and each element has its own.
        assert_eq!(
            s.eval::<(i64, i64, i64, i64, i64, String, bool)>(
                "return C_Texture.GetAtlasID('my-gem'), C_Texture.GetAtlasID('my-bar'), \
                        C_Texture.GetAtlasID('other'), C_Texture.GetAtlasElementID('my-gem'), \
                        C_Texture.GetAtlasElementID('other'), \
                        table.concat(C_Texture.GetAtlasElements(), ','), \
                        C_Texture.GetAtlasInfo('my-bar').tilesHorizontally"
            )
            .unwrap(),
            (-1, -1, -2, -1, -3, "my-bar,my-Gem,Other".into(), true)
        );
        s.run("C_Texture.RegisterAtlas('MY-GEM', 'Interface\\\\AddOns\\\\X\\\\two', 8, 8, 0, 1, 0, 1)")
            .unwrap();
        assert_eq!(
            s.eval::<(i64, i64, f64, i64)>(
                "return C_Texture.GetAtlasID('my-gem'), C_Texture.GetAtlasElementID('my-gem'), \
                        C_Texture.GetAtlasInfo('my-gem').width, \
                        table.getn(C_Texture.GetAtlasElements())"
            )
            .unwrap(),
            (-1, -1, 8.0, 3)
        );
        for call in [
            "C_Texture.RegisterAtlas()",
            "C_Texture.RegisterAtlas('a', 'f', 1, 1, 0, 1, 0)",
            "C_Texture.RegisterAtlas('', 'f', 1, 1, 0, 1, 0, 1)",
            "C_Texture.RegisterAtlas('a', 'f', 'x', 1, 0, 1, 0, 1)",
        ] {
            let err = s.run(call).unwrap_err().to_string();
            assert!(err.contains("Usage: C_Texture.RegisterAtlas"), "{err}");
        }
    }

    /// The host's `|A` markup reads the registry through [`UiScript::inline_atlases`], a handle
    /// taken before the registration: a later `RegisterAtlas`, or a second one of the same name,
    /// shows through it at once.
    #[test]
    fn inline_markup_sees_a_registration_through_a_handle_taken_earlier() {
        let s = UiScript::new().unwrap();
        let atlases = s.inline_atlases();
        assert!(atlases.get("my-gem").is_none());
        s.run(
            r#"C_Texture.RegisterAtlas("My-Gem", "Interface\\AddOns\\Mine\\sheet", 32, 16,
                                       0.25, 0.75, 0.5, 1)"#,
        )
        .unwrap();
        let art = atlases.get("MY-GEM").expect("registered");
        assert_eq!(art.file, "Interface\\AddOns\\Mine\\sheet");
        assert_eq!((art.width, art.height), (32.0, 16.0));
        assert_eq!(art.coords, [0.25, 0.75, 0.5, 1.0]);
        s.run(r#"C_Texture.RegisterAtlas("my-gem", "Other", 8, 8, 0, 1, 0, 1)"#)
            .unwrap();
        assert_eq!(atlases.get("my-gem").expect("replaced").file, "Other");
    }
}

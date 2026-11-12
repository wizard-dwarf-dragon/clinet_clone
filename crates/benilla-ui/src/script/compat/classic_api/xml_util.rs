//! `C_XMLUtil`: the virtual-template registry, read back.
//!
//! The store is the one `inherits=` resolves against (`Model::framexml_templates`), so it holds
//! every `virtual="true"` element of FrameXML and of each addon file loaded so far, and nothing
//! from the font namespace; the templates built in Lua (`object::REG_LUA_TEMPLATES`) answer after
//! it. An entry is the template's own XML node: `GetTemplateInfo` reports
//! what that node declares itself and nothing a template it inherits contributes.

use mlua::{Lua, Table, Value};

use crate::framexml::Element;
use crate::script::model::Model;

/// The registry's row for `name`, exact first and then case-folded, as the loader resolves it.
fn find<'a>(
    templates: &'a std::collections::HashMap<String, Element>,
    name: &str,
) -> Option<&'a Element> {
    templates.get(name).or_else(|| {
        templates
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, el)| el)
    })
}

fn child<'a>(el: &'a Element, tag: &str) -> Option<&'a Element> {
    el.children.iter().find(|c| c.tag.eq_ignore_ascii_case(tag))
}

/// The template's own `<Size>`: its `<AbsDimension>` child, else its own attributes; `0` for an
/// axis it does not declare.
fn own_size(el: &Element) -> (f64, f64) {
    let Some(size) = child(el, "Size") else {
        return (0.0, 0.0);
    };
    let src = child(size, "AbsDimension").unwrap_or(size);
    let axis = |k: &str| {
        src.attr(k)
            .and_then(|v| v.trim().parse::<f64>().ok())
            .unwrap_or(0.0)
    };
    (axis("x"), axis("y"))
}

/// The template's own `<KeyValues>` entries in file order, text as written.
fn key_values(lua: &Lua, el: &Element) -> mlua::Result<Table> {
    let out = lua.create_table()?;
    let entries = el
        .children
        .iter()
        .filter(|c| c.tag.eq_ignore_ascii_case("KeyValues"))
        .flat_map(|kv| kv.children.iter())
        .filter(|c| c.tag.eq_ignore_ascii_case("KeyValue"));
    for entry in entries {
        let row = lua.create_table()?;
        row.set("key", entry.attr("key").unwrap_or(""))?;
        row.set("keyType", entry.attr("keyType").unwrap_or("string"))?;
        row.set("type", entry.attr("type").unwrap_or("string"))?;
        row.set("value", entry.attr("value").unwrap_or(""))?;
        out.raw_push(row)?;
    }
    Ok(out)
}

/// A Lua-built template's row (`object::REG_LUA_TEMPLATES`), for a name FrameXML has none of.
fn lua_built(lua: &Lua, name: &str) -> mlua::Result<Option<Table>> {
    let templates: Table = lua.named_registry_value(crate::script::object::REG_LUA_TEMPLATES)?;
    match templates.raw_get::<Value>(name.to_ascii_lowercase())? {
        Value::Table(entry) => Ok(Some(entry)),
        _ => Ok(None),
    }
}

/// A template name argument: a string, or a number read as its text.
fn name_arg(value: &Value, usage: &'static str) -> mlua::Result<String> {
    match value {
        Value::String(s) => Ok(s.to_string_lossy().to_string()),
        Value::Integer(_) | Value::Number(_) => Ok(value.to_string()?),
        _ => Err(mlua::Error::runtime(usage)),
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let ns = lua.create_table()?;
    ns.set(
        "GetTemplates",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let templates = model.framexml_templates.borrow();
            let out = lua.create_table()?;
            for (name, el) in templates.iter() {
                let row = lua.create_table()?;
                row.set("name", name.as_str())?;
                row.set("type", el.tag.as_str())?;
                out.raw_push(row)?;
            }
            let built: Table =
                lua.named_registry_value(crate::script::object::REG_LUA_TEMPLATES)?;
            for pair in built.pairs::<String, Table>() {
                let (_, entry) = pair?;
                let name: String = entry.raw_get("name")?;
                if find(&templates, &name).is_some() {
                    continue;
                }
                let row = lua.create_table()?;
                row.set("name", name)?;
                row.set("type", entry.raw_get::<Value>("type")?)?;
                out.raw_push(row)?;
            }
            Ok(out)
        })?,
    )?;
    ns.set(
        "GetTemplateInfo",
        lua.create_function(|lua, name: Value| {
            let name = name_arg(&name, "Usage: C_XMLUtil.GetTemplateInfo(name)")?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let templates = model.framexml_templates.borrow();
            let Some(el) = find(&templates, &name) else {
                drop(templates);
                drop(model);
                // A Lua-built template declares its type and size and nothing else.
                let Some(entry) = lua_built(lua, &name)? else {
                    return Ok(Value::Nil);
                };
                let info = lua.create_table()?;
                info.set("type", entry.raw_get::<Value>("type")?)?;
                info.set(
                    "width",
                    entry.raw_get::<Option<f64>>("width")?.unwrap_or(0.0),
                )?;
                info.set(
                    "height",
                    entry.raw_get::<Option<f64>>("height")?.unwrap_or(0.0),
                )?;
                info.set("keyValues", lua.create_table()?)?;
                return Ok(Value::Table(info));
            };
            let (width, height) = own_size(el);
            let info = lua.create_table()?;
            info.set("type", el.tag.as_str())?;
            info.set("width", width)?;
            info.set("height", height)?;
            info.set("keyValues", key_values(lua, el)?)?;
            if let Some(inherits) = el.attr("inherits") {
                info.set("inherits", inherits)?;
            }
            Ok(Value::Table(info))
        })?,
    )?;
    ns.set(
        "DoesTemplateExist",
        lua.create_function(|lua, name: Value| {
            let name = name_arg(&name, "Usage: C_XMLUtil.DoesTemplateExist(name)")?;
            let found = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                let templates = model.framexml_templates.borrow();
                find(&templates, &name).is_some()
            };
            Ok(found || lua_built(lua, &name)?.is_some())
        })?,
    )?;
    lua.globals().set("C_XMLUtil", ns)
}

#[cfg(test)]
mod tests {
    use super::super::raised;
    use crate::script::UiScript;

    fn loaded() -> UiScript {
        let s = UiScript::new().unwrap();
        let doc = crate::framexml::parse(
            r#"<Ui>
                <Button name="RowTemplate" virtual="true" inherits="BaseTemplate, OtherTemplate">
                    <Size><AbsDimension x="104" y="13"/></Size>
                    <KeyValues>
                        <KeyValue key="kind" value="row"/>
                        <KeyValue key="depth" value="3" type="number"/>
                    </KeyValues>
                </Button>
                <Frame name="BaseTemplate" virtual="true"/>
                <Frame name="OtherTemplate" virtual="true"/>
                <Frame name="ChildTemplate" virtual="true" inherits="RowTemplate"/>
                <Frame name="NotATemplate"/>
            </Ui>"#,
        )
        .expect("valid FrameXML");
        crate::loader::load(&s, &doc, &|_| None);
        s
    }

    #[test]
    fn the_template_list_holds_each_virtual_and_no_instance() {
        let s = loaded();
        assert_eq!(
            s.eval::<String>(
                "local names = {}
                 for _, t in ipairs(C_XMLUtil.GetTemplates()) do
                   table.insert(names, t.name .. ':' .. t.type)
                 end
                 table.sort(names)
                 return table.concat(names, ' ')"
            )
            .unwrap(),
            // The file's four virtuals, no instance, and the templates built in Lua after them.
            "BaseTemplate:Frame ChildTemplate:Frame InsetFrameTemplate:Frame \
             MinimalScrollBar:EventFrame OtherTemplate:Frame RowTemplate:Button \
             WowClassicScrollBar:EventFrame WowTrimScrollBar:EventFrame"
        );
        assert_eq!(
            s.eval::<Vec<bool>>(
                "return { C_XMLUtil.DoesTemplateExist('rowtemplate'),
                          C_XMLUtil.DoesTemplateExist('NotATemplate'),
                          C_XMLUtil.DoesTemplateExist('') }"
            )
            .unwrap(),
            [true, false, false]
        );
        assert_eq!(
            raised(&s, "C_XMLUtil.DoesTemplateExist()"),
            "Usage: C_XMLUtil.DoesTemplateExist(name)"
        );
    }

    #[test]
    fn template_info_reports_the_nodes_own_declarations() {
        let s = loaded();
        assert_eq!(
            s.eval::<String>(
                "local i = C_XMLUtil.GetTemplateInfo('ROWTEMPLATE')
                 local k = i.keyValues
                 return table.concat({ i.type, i.width, i.height, i.inherits, table.getn(k),
                   k[1].key, k[1].keyType, k[1].type, k[1].value,
                   k[2].key, k[2].type, k[2].value }, '|')"
            )
            .unwrap(),
            "Button|104|13|BaseTemplate, OtherTemplate|2|kind|string|string|row|depth|number|3"
        );
        // A size and key-values that arrive by inheritance are the parent's, not this node's.
        assert_eq!(
            s.eval::<String>(
                "local i = C_XMLUtil.GetTemplateInfo('ChildTemplate')
                 local b = C_XMLUtil.GetTemplateInfo('BaseTemplate')
                 return table.concat({ i.width, i.height, table.getn(i.keyValues), i.inherits,
                   tostring(b.inherits), tostring(C_XMLUtil.GetTemplateInfo('Nope')),
                   select('#', C_XMLUtil.GetTemplateInfo('Nope')) }, '|')"
            )
            .unwrap(),
            "0|0|0|RowTemplate|nil|nil|1"
        );
    }
}
